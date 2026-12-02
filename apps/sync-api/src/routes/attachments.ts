import { Hono } from 'hono';
import type { AttachmentUploadResponse } from '@mynote/shared';
import type { AppEnv } from '../types';
import { requireAccessAuth } from '../lib/auth-middleware';

const attachmentRoutes = new Hono<AppEnv>();
attachmentRoutes.use('*', requireAccessAuth);

const MAX_ENCRYPTED_ATTACHMENT_BYTES = 55 * 1024 * 1024; // 50 MiB plaintext + MN01 framing overhead

function isValidAttachmentId(id: string): boolean {
  return /^[A-Za-z0-9_-]{8,128}$/.test(id);
}

function buildR2Key(id: string): string {
  return `attachments/${id}.mn01`;
}

attachmentRoutes.on('HEAD', '/:id', async (c) => {
  const id = c.req.param('id');
  if (!isValidAttachmentId(id)) {
    return c.body(null, 400);
  }
  const head = await c.env.ATTACHMENTS.head(buildR2Key(id));
  if (!head) {
    return c.body(null, 404);
  }
  return new Response(null, {
    status: 200,
    headers: {
      'Content-Length': String(head.size),
      ETag: head.httpEtag,
    },
  });
});

attachmentRoutes.put('/:id', async (c) => {
  const id = c.req.param('id');
  if (!isValidAttachmentId(id)) {
    return c.json({ error: 'Invalid attachment ID' }, 400);
  }

  const contentLenHeader = c.req.header('Content-Length');
  if (contentLenHeader) {
    const declared = Number.parseInt(contentLenHeader, 10);
    if (!Number.isNaN(declared) && declared > MAX_ENCRYPTED_ATTACHMENT_BYTES) {
      return c.json({ error: 'Attachment exceeds maximum allowed size' }, 413);
    }
  }

  const bytes = await c.req.arrayBuffer();
  if (bytes.byteLength === 0) {
    return c.json({ error: 'Attachment body cannot be empty' }, 400);
  }
  if (bytes.byteLength > MAX_ENCRYPTED_ATTACHMENT_BYTES) {
    return c.json({ error: 'Attachment exceeds maximum allowed size' }, 413);
  }

  const r2Key = buildR2Key(id);
  await c.env.ATTACHMENTS.put(r2Key, bytes, {
    httpMetadata: {
      contentType: 'application/octet-stream',
    },
  });

  const now = new Date().toISOString();
  await c.env.DB.prepare(
    `INSERT INTO attachments_index (id, r2_key, size_bytes, created_at, deleted_at)
     VALUES (?, ?, ?, ?, NULL)
     ON CONFLICT(id) DO UPDATE SET
       r2_key = excluded.r2_key,
       size_bytes = excluded.size_bytes,
       deleted_at = NULL`,
  )
    .bind(id, r2Key, bytes.byteLength, now)
    .run();

  const res: AttachmentUploadResponse = {
    id,
    r2Key,
    sizeBytes: bytes.byteLength,
    createdAt: now,
  };
  return c.json(res, 201);
});

attachmentRoutes.get('/:id', async (c) => {
  const id = c.req.param('id');
  if (!isValidAttachmentId(id)) {
    return c.json({ error: 'Invalid attachment ID' }, 400);
  }

  const object = await c.env.ATTACHMENTS.get(buildR2Key(id));
  if (!object) {
    return c.json({ error: 'Attachment not found' }, 404);
  }

  const headers = new Headers();
  headers.set('Content-Type', 'application/octet-stream');
  headers.set('Content-Length', String(object.size));
  headers.set('Cache-Control', 'private, max-age=31536000, immutable');
  if (object.httpEtag) {
    headers.set('ETag', object.httpEtag);
  }

  return new Response(object.body, {
    status: 200,
    headers,
  });
});

attachmentRoutes.delete('/:id', async (c) => {
  const id = c.req.param('id');
  if (!isValidAttachmentId(id)) {
    return c.json({ error: 'Invalid attachment ID' }, 400);
  }

  const r2Key = buildR2Key(id);
  await c.env.ATTACHMENTS.delete(r2Key);
  await c.env.DB.prepare(
    'UPDATE attachments_index SET deleted_at = ? WHERE id = ?',
  )
    .bind(new Date().toISOString(), id)
    .run();

  return c.json({ ok: true });
});

export default attachmentRoutes;
