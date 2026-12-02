import { Hono } from 'hono';
import type {
  SyncEnvelope,
  SyncItemType,
  SyncPullResponse,
  SyncPushAccepted,
  SyncPushConflict,
  SyncPushItem,
  SyncPushRequest,
  SyncPushResponse,
} from '@mynote/shared';
import type { AppEnv } from '../types';
import { requireAccessAuth } from '../lib/auth-middleware';
import { isValidBase64 } from '../lib/crypto';

const syncRoutes = new Hono<AppEnv>();
syncRoutes.use('*', requireAccessAuth);

const VALID_ITEM_TYPES = new Set<SyncItemType>([
  'note',
  'notebook',
  'tag',
  'attachment_meta',
]);

interface SyncItemRow {
  id: string;
  item_type: SyncItemType;
  version: number;
  server_seq: number;
  deleted: number;
  updated_at: string;
  nonce_b64: string;
  encrypted_payload_b64: string;
  key_version: number;
}

function rowToEnvelope(row: SyncItemRow): SyncEnvelope {
  return {
    id: row.id,
    itemType: row.item_type,
    version: row.version,
    serverSeq: row.server_seq,
    deleted: row.deleted !== 0,
    updatedAt: row.updated_at,
    nonceB64: row.nonce_b64,
    encryptedPayloadB64: row.encrypted_payload_b64,
    keyVersion: row.key_version,
  };
}

function validatePushItem(item: unknown): item is SyncPushItem {
  if (!item || typeof item !== 'object') return false;
  const p = item as Partial<SyncPushItem>;
  return (
    typeof p.id === 'string' &&
    p.id.length > 0 &&
    p.id.length <= 128 &&
    typeof p.itemType === 'string' &&
    VALID_ITEM_TYPES.has(p.itemType as SyncItemType) &&
    Number.isInteger(p.baseVersion) &&
    (p.baseVersion as number) >= 0 &&
    typeof p.deleted === 'boolean' &&
    typeof p.updatedAt === 'string' &&
    p.updatedAt.length > 0 &&
    typeof p.nonceB64 === 'string' &&
    isValidBase64(p.nonceB64) &&
    typeof p.encryptedPayloadB64 === 'string' &&
    isValidBase64(p.encryptedPayloadB64) &&
    Number.isInteger(p.keyVersion) &&
    (p.keyVersion as number) >= 1
  );
}

async function reserveServerSeqs(db: D1Database, count: number): Promise<number> {
  if (count <= 0) return getLatestServerSeq(db);
  const row = await db
    .prepare(
      'UPDATE sync_counter SET seq = seq + ? WHERE id = 1 RETURNING seq',
    )
    .bind(count)
    .first<{ seq: number }>();
  if (!row) {
    throw new Error('sync_counter row missing');
  }
  return row.seq - count + 1;
}

async function getLatestServerSeq(db: D1Database): Promise<number> {
  const row = await db
    .prepare('SELECT seq FROM sync_counter WHERE id = 1')
    .first<{ seq: number }>();
  return row?.seq ?? 0;
}

syncRoutes.post('/push', async (c) => {
  const body = await c.req.json<Partial<SyncPushRequest>>().catch(() => null);
  if (!body || !Array.isArray(body.items)) {
    return c.json({ error: 'items array is required' }, 400);
  }
  if (body.items.length > 200) {
    return c.json({ error: 'Maximum 200 items allowed per push batch' }, 400);
  }

  for (const rawItem of body.items) {
    if (!validatePushItem(rawItem)) {
      return c.json({ error: 'Invalid sync item payload' }, 400);
    }
  }

  const items = body.items as SyncPushItem[];
  if (items.length === 0) {
    const latestServerSeq = await getLatestServerSeq(c.env.DB);
    const emptyRes: SyncPushResponse = {
      accepted: [],
      conflicts: [],
      latestServerSeq,
    };
    return c.json(emptyRes);
  }

  const accepted: SyncPushAccepted[] = [];
  const conflicts: SyncPushConflict[] = [];

  // Batch-load existing item metadata (chunks of 80 stay safely under D1's parameter limit)
  const uniqueIds = Array.from(new Set(items.map((item) => item.id)));
  const existingById = new Map<string, SyncItemRow>();
  for (let i = 0; i < uniqueIds.length; i += 80) {
    const idChunk = uniqueIds.slice(i, i + 80);
    const placeholders = idChunk.map(() => '?').join(',');
    const res = await c.env.DB.prepare(
      `SELECT * FROM sync_items WHERE id IN (${placeholders})`,
    )
      .bind(...idChunk)
      .all<SyncItemRow>();
    for (const row of res.results ?? []) {
      existingById.set(row.id, row);
    }
  }

  interface QueuedWrite {
    kind: 'insert' | 'update';
    item: SyncPushItem;
    targetVersion: number;
  }

  const writeOps: QueuedWrite[] = [];
  for (const item of items) {
    const existing = existingById.get(item.id);
    if (!existing) {
      writeOps.push({ kind: 'insert', item, targetVersion: 1 });
      existingById.set(item.id, {
        id: item.id,
        item_type: item.itemType,
        version: 1,
        server_seq: 0,
        deleted: item.deleted ? 1 : 0,
        updated_at: item.updatedAt,
        nonce_b64: item.nonceB64,
        encrypted_payload_b64: item.encryptedPayloadB64,
        key_version: item.keyVersion,
      });
      continue;
    }

    if (existing.version !== item.baseVersion) {
      conflicts.push({
        id: item.id,
        itemType: existing.item_type,
        serverItem: rowToEnvelope(existing),
      });
      continue;
    }

    const nextVersion = existing.version + 1;
    writeOps.push({ kind: 'update', item, targetVersion: nextVersion });
    existingById.set(item.id, {
      ...existing,
      version: nextVersion,
    });
  }

  if (writeOps.length > 0) {
    const startSeq = await reserveServerSeqs(c.env.DB, writeOps.length);
    const statements = writeOps.map((op, idx) => {
      const seq = startSeq + idx;
      const { item } = op;
      if (op.kind === 'insert') {
        return c.env.DB.prepare(
          `INSERT INTO sync_items
            (id, item_type, version, server_seq, deleted, updated_at, nonce_b64, encrypted_payload_b64, key_version)
           VALUES (?, ?, 1, ?, ?, ?, ?, ?, ?)`,
        ).bind(
          item.id,
          item.itemType,
          seq,
          item.deleted ? 1 : 0,
          item.updatedAt,
          item.nonceB64,
          item.encryptedPayloadB64,
          item.keyVersion,
        );
      }
      return c.env.DB.prepare(
        `UPDATE sync_items
         SET item_type = ?, version = ?, server_seq = ?, deleted = ?, updated_at = ?,
             nonce_b64 = ?, encrypted_payload_b64 = ?, key_version = ?
         WHERE id = ? AND version = ?`,
      ).bind(
        item.itemType,
        op.targetVersion,
        seq,
        item.deleted ? 1 : 0,
        item.updatedAt,
        item.nonceB64,
        item.encryptedPayloadB64,
        item.keyVersion,
        item.id,
        item.baseVersion,
      );
    });

    const batchResults = await c.env.DB.batch(statements);
    for (let idx = 0; idx < writeOps.length; idx++) {
      const op = writeOps[idx];
      const seq = startSeq + idx;
      const res = batchResults[idx];
      if (op.kind === 'insert' || res?.meta?.changes === 1) {
        accepted.push({
          id: op.item.id,
          version: op.targetVersion,
          serverSeq: seq,
        });
      } else {
        const latest = await c.env.DB.prepare(
          'SELECT * FROM sync_items WHERE id = ?',
        )
          .bind(op.item.id)
          .first<SyncItemRow>();
        if (latest) {
          conflicts.push({
            id: op.item.id,
            itemType: latest.item_type,
            serverItem: rowToEnvelope(latest),
          });
        }
      }
    }
  }

  const latestServerSeq = await getLatestServerSeq(c.env.DB);
  const response: SyncPushResponse = {
    accepted,
    conflicts,
    latestServerSeq,
  };
  return c.json(response);
});

syncRoutes.get('/pull', async (c) => {
  const cursorRaw = c.req.query('cursor') ?? '0';
  const limitRaw = c.req.query('limit') ?? '200';

  const cursor = Number.parseInt(cursorRaw, 10);
  if (Number.isNaN(cursor) || cursor < 0) {
    return c.json({ error: 'Invalid cursor parameter' }, 400);
  }

  const parsedLimit = Number.parseInt(limitRaw, 10);
  const limit = Number.isNaN(parsedLimit)
    ? 200
    : Math.min(Math.max(parsedLimit, 1), 500);

  const queryRes = await c.env.DB.prepare(
    `SELECT * FROM sync_items
     WHERE server_seq > ?
     ORDER BY server_seq ASC
     LIMIT ?`,
  )
    .bind(cursor, limit + 1)
    .all<SyncItemRow>();

  const rows = queryRes.results ?? [];
  const hasMore = rows.length > limit;
  const pageRows = hasMore ? rows.slice(0, limit) : rows;
  const latestServerSeq = await getLatestServerSeq(c.env.DB);

  const response: SyncPullResponse = {
    items: pageRows.map(rowToEnvelope),
    latestServerSeq,
    hasMore,
  };
  return c.json(response);
});

export default syncRoutes;
