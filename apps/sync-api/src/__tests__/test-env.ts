import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { DatabaseSync } from 'node:sqlite';
import type { Bindings } from '../types';

const __dirname = dirname(fileURLToPath(import.meta.url));
const MIGRATIONS_DIR = join(__dirname, '../../migrations');

function createSqliteD1Adapter(sqlite: DatabaseSync): D1Database {
  const makeStatement = (sql: string, bound: unknown[] = []) => {
    const normalizeParams = (params: unknown[]) =>
      params.map((p) => {
        if (p === undefined) return null;
        if (typeof p === 'boolean') return p ? 1 : 0;
        return p;
      });

    return {
      bind(...values: unknown[]) {
        return makeStatement(sql, normalizeParams(values));
      },
      async first<T = Record<string, unknown>>(colName?: string): Promise<T | null> {
        const stmt = sqlite.prepare(sql);
        const row = stmt.get(...(bound as never[])) as Record<string, unknown> | undefined;
        if (!row) return null;
        if (colName) {
          return (row[colName] ?? null) as T | null;
        }
        return row as T;
      },
      async run() {
        const stmt = sqlite.prepare(sql);
        const info = stmt.run(...(bound as never[]));
        return {
          results: [],
          success: true,
          meta: {
            duration: 0,
            size_after: 0,
            rows_read: 0,
            rows_written: Number(info.changes),
            last_row_id: Number(info.lastInsertRowid),
            changed_db: Number(info.changes) > 0,
            changes: Number(info.changes),
          },
        };
      },
      async all<T = Record<string, unknown>>() {
        const stmt = sqlite.prepare(sql);
        const rows = stmt.all(...(bound as never[])) as T[];
        return {
          results: rows,
          success: true,
          meta: {
            duration: 0,
            size_after: 0,
            rows_read: rows.length,
            rows_written: 0,
            last_row_id: 0,
            changed_db: false,
            changes: 0,
          },
        };
      },
      async raw<T = unknown[]>() {
        const stmt = sqlite.prepare(sql);
        const rows = stmt.all(...(bound as never[])) as Record<string, unknown>[];
        return rows.map((r) => Object.values(r)) as T[];
      },
    };
  };

  return {
    prepare(query: string) {
      return makeStatement(query) as unknown as D1PreparedStatement;
    },
    async batch(statements: D1PreparedStatement[]) {
      const results = [];
      for (const s of statements) {
        results.push(await s.run());
      }
      return results;
    },
    async exec(query: string) {
      sqlite.exec(query);
      return { count: 1, duration: 0 };
    },
    async dump() {
      return new ArrayBuffer(0);
    },
    withSession() {
      return this;
    },
  } as unknown as D1Database;
}

function createMemoryR2Bucket(): R2Bucket {
  const store = new Map<string, { bytes: Uint8Array; etag: string }>();

  return {
    async head(key: string) {
      const entry = store.get(key);
      if (!entry) return null;
      return {
        key,
        size: entry.bytes.byteLength,
        etag: entry.etag,
        httpEtag: `"${entry.etag}"`,
      } as unknown as R2Object;
    },
    async put(key: string, value: ArrayBuffer | ArrayBufferView | Blob | string | ReadableStream | null) {
      let bytes: Uint8Array;
      if (value instanceof ArrayBuffer) {
        bytes = new Uint8Array(value);
      } else if (ArrayBuffer.isView(value)) {
        bytes = new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
      } else if (typeof value === 'string') {
        bytes = new TextEncoder().encode(value);
      } else {
        bytes = new Uint8Array(0);
      }
      const copy = new Uint8Array(bytes);
      const etag = `etag-${copy.byteLength}-${Date.now()}`;
      store.set(key, { bytes: copy, etag });
      return {
        key,
        size: copy.byteLength,
        etag,
        httpEtag: `"${etag}"`,
      } as unknown as R2Object;
    },
    async get(key: string) {
      const entry = store.get(key);
      if (!entry) return null;
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(entry.bytes);
          controller.close();
        },
      });
      return {
        key,
        size: entry.bytes.byteLength,
        etag: entry.etag,
        httpEtag: `"${entry.etag}"`,
        body,
        async arrayBuffer() {
          return entry.bytes.slice().buffer;
        },
      } as unknown as R2ObjectBody;
    },
    async delete(keys: string | string[]) {
      const list = Array.isArray(keys) ? keys : [keys];
      for (const k of list) store.delete(k);
    },
  } as unknown as R2Bucket;
}

export function createTestEnv(): Bindings {
  const sqlite = new DatabaseSync(':memory:');
  sqlite.exec(readFileSync(join(MIGRATIONS_DIR, '0001_init.sql'), 'utf8'));
  sqlite.exec(readFileSync(join(MIGRATIONS_DIR, '0002_sessions.sql'), 'utf8'));

  return {
    DB: createSqliteD1Adapter(sqlite),
    ATTACHMENTS: createMemoryR2Bucket(),
    JWT_SECRET: 'test-jwt-secret-key-at-least-32-characters-long',
    SETUP_TOKEN: 'test-one-time-setup-token',
  };
}
