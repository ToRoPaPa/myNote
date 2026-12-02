import { describe, expect, it } from 'vitest';
import type {
  AttachmentUploadResponse,
  SyncPullResponse,
  SyncPushResponse,
  VaultAuthResponse,
  VaultParamsResponse,
  VaultRefreshResponse,
} from '@mynote/shared';
import app from '../index';
import { bytesToBase64 } from '../lib/crypto';
import { createTestEnv } from './test-env';

function randomB64(byteLen: number): string {
  const buf = crypto.getRandomValues(new Uint8Array(byteLen));
  return bytesToBase64(buf);
}

describe('sync-api end-to-end tests (Workers + D1 + R2)', () => {
  it('GET /health returns ok', async () => {
    const env = createTestEnv();
    const res = await app.fetch(new Request('http://localhost/health'), env);
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, service: 'mynote-sync-api' });
  });

  it('supports vault setup, login, refresh rotation, logout, and password rotation', async () => {
    const env = createTestEnv();

    // Before setup -> initialized: false
    const p1 = await app.fetch(new Request('http://localhost/auth/params'), env);
    expect(p1.status).toBe(200);
    expect((await p1.json()) as VaultParamsResponse).toEqual({ initialized: false });

    const saltB64 = randomB64(16);
    const authKeyB64 = randomB64(32);
    const wrappedDek = { nonceB64: randomB64(24), ciphertextB64: randomB64(48) };
    const recoveryWrappedDek = { nonceB64: randomB64(24), ciphertextB64: randomB64(48) };
    const kdfParams = { mCostKib: 65536, tCost: 3, pCost: 1 };

    // Wrong setup token -> 403
    const badSetup = await app.fetch(
      new Request('http://localhost/auth/setup', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          setupToken: 'wrong-token',
          saltB64,
          kdfParams,
          authKeyB64,
          wrappedDek,
        }),
      }),
      env,
    );
    expect(badSetup.status).toBe(403);

    // Valid setup -> 201
    const okSetup = await app.fetch(
      new Request('http://localhost/auth/setup', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          setupToken: env.SETUP_TOKEN,
          saltB64,
          kdfParams,
          authKeyB64,
          wrappedDek,
          recoveryWrappedDek,
        }),
      }),
      env,
    );
    expect(okSetup.status).toBe(201);
    const setupData = (await okSetup.json()) as VaultAuthResponse;
    expect(setupData.keyVersion).toBe(1);
    expect(setupData.wrappedDek).toEqual(wrappedDek);

    // Duplicate setup -> 409
    const dupSetup = await app.fetch(
      new Request('http://localhost/auth/setup', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          setupToken: env.SETUP_TOKEN,
          saltB64,
          kdfParams,
          authKeyB64,
          wrappedDek,
        }),
      }),
      env,
    );
    expect(dupSetup.status).toBe(409);

    // Params now initialized: true
    const p2 = await app.fetch(new Request('http://localhost/auth/params'), env);
    expect((await p2.json()) as VaultParamsResponse).toEqual({
      initialized: true,
      saltB64,
      kdfParams,
      keyVersion: 1,
    });

    // Wrong password -> 401
    const badLogin = await app.fetch(
      new Request('http://localhost/auth/login', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ authKeyB64: randomB64(32) }),
      }),
      env,
    );
    expect(badLogin.status).toBe(401);

    // Correct login -> 200
    const okLogin = await app.fetch(
      new Request('http://localhost/auth/login', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ authKeyB64, deviceName: 'Arch Laptop' }),
      }),
      env,
    );
    expect(okLogin.status).toBe(200);
    const loginData = (await okLogin.json()) as VaultAuthResponse;

    // Refresh token rotation
    const refreshRes = await app.fetch(
      new Request('http://localhost/auth/refresh', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ refreshToken: loginData.refreshToken }),
      }),
      env,
    );
    expect(refreshRes.status).toBe(200);
    const refreshed = (await refreshRes.json()) as VaultRefreshResponse;

    // Reusing old refresh token must fail (401)
    const reuseRes = await app.fetch(
      new Request('http://localhost/auth/refresh', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ refreshToken: loginData.refreshToken }),
      }),
      env,
    );
    expect(reuseRes.status).toBe(401);

    // Rotate master password -> increments keyVersion & invalidates prior access tokens
    const newSaltB64 = randomB64(16);
    const newAuthKeyB64 = randomB64(32);
    const newWrappedDek = { nonceB64: randomB64(24), ciphertextB64: randomB64(48) };
    const rotateRes = await app.fetch(
      new Request('http://localhost/auth/rotate-password', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${refreshed.accessToken}`,
        },
        body: JSON.stringify({
          newSaltB64,
          newKdfParams: kdfParams,
          newAuthKeyB64,
          newWrappedDek,
        }),
      }),
      env,
    );
    expect(rotateRes.status).toBe(200);
    const rotated = (await rotateRes.json()) as VaultAuthResponse;
    expect(rotated.keyVersion).toBe(2);

    // Old access token (kv=1) must now be rejected on protected routes
    const staleSync = await app.fetch(
      new Request('http://localhost/sync/pull?cursor=0', {
        headers: { Authorization: `Bearer ${refreshed.accessToken}` },
      }),
      env,
    );
    expect(staleSync.status).toBe(401);

    // Logout revokes new refresh token
    const logoutRes = await app.fetch(
      new Request('http://localhost/auth/logout', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ refreshToken: rotated.refreshToken }),
      }),
      env,
    );
    expect(logoutRes.status).toBe(200);

    const postLogoutRefresh = await app.fetch(
      new Request('http://localhost/auth/refresh', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ refreshToken: rotated.refreshToken }),
      }),
      env,
    );
    expect(postLogoutRefresh.status).toBe(401);
  });

  it('enforces auth, optimistic concurrency conflicts, and paginated delta pulls on /sync', async () => {
    const env = createTestEnv();

    // Unauthenticated access rejected
    const unauth = await app.fetch(new Request('http://localhost/sync/pull'), env);
    expect(unauth.status).toBe(401);

    // Initialize vault
    const setupRes = await app.fetch(
      new Request('http://localhost/auth/setup', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          setupToken: env.SETUP_TOKEN,
          saltB64: randomB64(16),
          kdfParams: { mCostKib: 65536, tCost: 3, pCost: 1 },
          authKeyB64: randomB64(32),
          wrappedDek: { nonceB64: randomB64(24), ciphertextB64: randomB64(48) },
        }),
      }),
      env,
    );
    const { accessToken } = (await setupRes.json()) as VaultAuthResponse;
    const authHeaders = {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${accessToken}`,
    };

    // Push 2 new items (baseVersion: 0)
    const push1 = await app.fetch(
      new Request('http://localhost/sync/push', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({
          items: [
            {
              id: 'note-1',
              itemType: 'note',
              baseVersion: 0,
              deleted: false,
              updatedAt: '2026-12-01T10:00:00Z',
              nonceB64: randomB64(24),
              encryptedPayloadB64: randomB64(64),
              keyVersion: 1,
            },
            {
              id: 'nb-1',
              itemType: 'notebook',
              baseVersion: 0,
              deleted: false,
              updatedAt: '2026-12-01T10:00:01Z',
              nonceB64: randomB64(24),
              encryptedPayloadB64: randomB64(32),
              keyVersion: 1,
            },
          ],
        }),
      }),
      env,
    );
    expect(push1.status).toBe(200);
    const p1Body = (await push1.json()) as SyncPushResponse;
    expect(p1Body.conflicts).toEqual([]);
    expect(p1Body.accepted).toEqual([
      { id: 'note-1', version: 1, serverSeq: 1 },
      { id: 'nb-1', version: 1, serverSeq: 2 },
    ]);
    expect(p1Body.latestServerSeq).toBe(2);

    // Update note-1 with valid baseVersion: 1 -> version 2, seq 3
    const updatedPayload = randomB64(72);
    const push2 = await app.fetch(
      new Request('http://localhost/sync/push', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({
          items: [
            {
              id: 'note-1',
              itemType: 'note',
              baseVersion: 1,
              deleted: false,
              updatedAt: '2026-12-01T10:01:00Z',
              nonceB64: randomB64(24),
              encryptedPayloadB64: updatedPayload,
              keyVersion: 1,
            },
          ],
        }),
      }),
      env,
    );
    const p2Body = (await push2.json()) as SyncPushResponse;
    expect(p2Body.accepted).toEqual([{ id: 'note-1', version: 2, serverSeq: 3 }]);

    // Stale client pushes note-1 with baseVersion: 1 -> must conflict & preserve server version 2
    const pushConflict = await app.fetch(
      new Request('http://localhost/sync/push', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({
          items: [
            {
              id: 'note-1',
              itemType: 'note',
              baseVersion: 1,
              deleted: false,
              updatedAt: '2026-12-01T10:02:00Z',
              nonceB64: randomB64(24),
              encryptedPayloadB64: randomB64(64),
              keyVersion: 1,
            },
          ],
        }),
      }),
      env,
    );
    const conflictBody = (await pushConflict.json()) as SyncPushResponse;
    expect(conflictBody.accepted).toEqual([]);
    expect(conflictBody.conflicts).toHaveLength(1);
    expect(conflictBody.conflicts[0].serverItem.version).toBe(2);
    expect(conflictBody.conflicts[0].serverItem.encryptedPayloadB64).toBe(updatedPayload);

    // Paginated pull (limit=1 from cursor=0)
    const pullPage1 = await app.fetch(
      new Request('http://localhost/sync/pull?cursor=0&limit=1', {
        headers: { Authorization: `Bearer ${accessToken}` },
      }),
      env,
    );
    const page1 = (await pullPage1.json()) as SyncPullResponse;
    expect(page1.hasMore).toBe(true);
    expect(page1.items).toHaveLength(1);
    expect(page1.items[0].id).toBe('nb-1');
    expect(page1.items[0].serverSeq).toBe(2);

    const pullPage2 = await app.fetch(
      new Request(`http://localhost/sync/pull?cursor=${page1.items[0].serverSeq}&limit=10`, {
        headers: { Authorization: `Bearer ${accessToken}` },
      }),
      env,
    );
    const page2 = (await pullPage2.json()) as SyncPullResponse;
    expect(page2.hasMore).toBe(false);
    expect(page2.items).toHaveLength(1);
    expect(page2.items[0].id).toBe('note-1');
    expect(page2.items[0].version).toBe(2);

    // Missing server item pushed with stale baseVersion > 0 is accepted cleanly as version 1
    const pushReseeded = await app.fetch(
      new Request('http://localhost/sync/push', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({
          items: [
            {
              id: 'note-reseeded',
              itemType: 'note',
              baseVersion: 2,
              deleted: false,
              updatedAt: '2026-12-01T10:03:00Z',
              nonceB64: randomB64(24),
              encryptedPayloadB64: randomB64(64),
              keyVersion: 1,
            },
          ],
        }),
      }),
      env,
    );
    expect(pushReseeded.status).toBe(200);
    const reseededBody = (await pushReseeded.json()) as SyncPushResponse;
    expect(reseededBody.conflicts).toEqual([]);
    expect(reseededBody.accepted).toEqual([
      { id: 'note-reseeded', version: 1, serverSeq: 4 },
    ]);

    // Multi-item batch push reserves sequential serverSeq values atomically
    const batchItems = Array.from({ length: 25 }, (_, i) => ({
      id: `batch-note-${i}`,
      itemType: 'note' as const,
      baseVersion: 0,
      deleted: false,
      updatedAt: '2026-12-01T10:04:00Z',
      nonceB64: randomB64(24),
      encryptedPayloadB64: randomB64(64),
      keyVersion: 1,
    }));
    const batchPush = await app.fetch(
      new Request('http://localhost/sync/push', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ items: batchItems }),
      }),
      env,
    );
    expect(batchPush.status).toBe(200);
    const batchBody = (await batchPush.json()) as SyncPushResponse;
    expect(batchBody.conflicts).toEqual([]);
    expect(batchBody.accepted).toHaveLength(25);
    expect(batchBody.accepted[0]).toEqual({
      id: 'batch-note-0',
      version: 1,
      serverSeq: 5,
    });
    expect(batchBody.accepted[24]).toEqual({
      id: 'batch-note-24',
      version: 1,
      serverSeq: 29,
    });
    expect(batchBody.latestServerSeq).toBe(29);
  });

  it('streams encrypted attachments via HEAD, PUT, GET, and DELETE on R2', async () => {
    const env = createTestEnv();

    const setupRes = await app.fetch(
      new Request('http://localhost/auth/setup', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          setupToken: env.SETUP_TOKEN,
          saltB64: randomB64(16),
          kdfParams: { mCostKib: 65536, tCost: 3, pCost: 1 },
          authKeyB64: randomB64(32),
          wrappedDek: { nonceB64: randomB64(24), ciphertextB64: randomB64(48) },
        }),
      }),
      env,
    );
    const { accessToken } = (await setupRes.json()) as VaultAuthResponse;
    const authHeader = { Authorization: `Bearer ${accessToken}` };

    const attId = '01937f10-aaaa-7bbb-8ccc-1234567890ab';

    // Invalid ID rejected
    const badId = await app.fetch(
      new Request('http://localhost/attachments/..%2Fetc', { headers: authHeader }),
      env,
    );
    expect(badId.status).toBe(400);

    // HEAD before upload -> 404
    const headBefore = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, {
        method: 'HEAD',
        headers: authHeader,
      }),
      env,
    );
    expect(headBefore.status).toBe(404);

    // PUT encrypted MN01 binary bytes
    const encryptedBytes = new Uint8Array([0x4d, 0x4e, 0x30, 0x31, 1, 2, 3, 4, 5, 6]);
    const putRes = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, {
        method: 'PUT',
        headers: {
          ...authHeader,
          'Content-Type': 'application/octet-stream',
        },
        body: encryptedBytes,
      }),
      env,
    );
    expect(putRes.status).toBe(201);
    const uploaded = (await putRes.json()) as AttachmentUploadResponse;
    expect(uploaded.r2Key).toBe(`attachments/${attId}.mn01`);
    expect(uploaded.sizeBytes).toBe(encryptedBytes.byteLength);

    // HEAD after upload -> 200
    const headAfter = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, {
        method: 'HEAD',
        headers: authHeader,
      }),
      env,
    );
    expect(headAfter.status).toBe(200);
    expect(headAfter.headers.get('Content-Length')).toBe(
      String(encryptedBytes.byteLength),
    );

    // GET streams identical bytes back
    const getRes = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, { headers: authHeader }),
      env,
    );
    expect(getRes.status).toBe(200);
    const downloaded = new Uint8Array(await getRes.arrayBuffer());
    expect(downloaded).toEqual(encryptedBytes);

    // DELETE removes object
    const delRes = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, {
        method: 'DELETE',
        headers: authHeader,
      }),
      env,
    );
    expect(delRes.status).toBe(200);

    const getAfterDel = await app.fetch(
      new Request(`http://localhost/attachments/${attId}`, { headers: authHeader }),
      env,
    );
    expect(getAfterDel.status).toBe(404);
  });
});
