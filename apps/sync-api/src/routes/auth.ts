import { Hono } from 'hono';
import type {
  KdfParams,
  VaultAuthResponse,
  VaultLoginRequest,
  VaultParamsResponse,
  VaultRefreshRequest,
  VaultRefreshResponse,
  VaultRotatePasswordRequest,
  VaultSetupRequest,
  WrappedKey,
} from '@mynote/shared';
import type { AppEnv, VaultConfigRow } from '../types';
import { requireAccessAuth } from '../lib/auth-middleware';
import {
  hashAuthKey,
  isValidBase64,
  timingSafeEqualStrings,
  verifyAuthKey,
} from '../lib/crypto';
import {
  ACCESS_TOKEN_TTL_SEC,
  REFRESH_TOKEN_TTL_SEC,
  signJwt,
  verifyJwt,
} from '../lib/jwt';

const authRoutes = new Hono<AppEnv>();

function isValidKdfParams(p: unknown): p is KdfParams {
  if (!p || typeof p !== 'object') return false;
  const k = p as Partial<KdfParams>;
  return (
    Number.isInteger(k.mCostKib) &&
    (k.mCostKib as number) >= 4096 &&
    Number.isInteger(k.tCost) &&
    (k.tCost as number) >= 1 &&
    Number.isInteger(k.pCost) &&
    (k.pCost as number) >= 1
  );
}

function isValidWrappedKey(w: unknown): w is WrappedKey {
  if (!w || typeof w !== 'object') return false;
  const wk = w as Partial<WrappedKey>;
  return (
    typeof wk.nonceB64 === 'string' &&
    isValidBase64(wk.nonceB64) &&
    typeof wk.ciphertextB64 === 'string' &&
    isValidBase64(wk.ciphertextB64)
  );
}

async function issueSessionTokens(
  db: D1Database,
  secret: string,
  keyVersion: number,
  deviceName?: string,
): Promise<{ accessToken: string; refreshToken: string }> {
  const nowSec = Math.floor(Date.now() / 1000);
  const nowIso = new Date(nowSec * 1000).toISOString();
  const refreshExpSec = nowSec + REFRESH_TOKEN_TTL_SEC;
  const refreshExpiresIso = new Date(refreshExpSec * 1000).toISOString();
  const jti = crypto.randomUUID();

  await db
    .prepare(
      `INSERT INTO refresh_sessions (jti, device_name, key_version, expires_at, revoked_at, created_at)
       VALUES (?, ?, ?, ?, NULL, ?)`,
    )
    .bind(jti, deviceName?.trim() || null, keyVersion, refreshExpiresIso, nowIso)
    .run();

  const [accessToken, refreshToken] = await Promise.all([
    signJwt(
      {
        sub: 'owner',
        type: 'access',
        kv: keyVersion,
        iat: nowSec,
        exp: nowSec + ACCESS_TOKEN_TTL_SEC,
      },
      secret,
    ),
    signJwt(
      {
        sub: 'owner',
        type: 'refresh',
        kv: keyVersion,
        jti,
        iat: nowSec,
        exp: refreshExpSec,
      },
      secret,
    ),
  ]);

  return { accessToken, refreshToken };
}

function buildAuthResponse(
  row: VaultConfigRow,
  tokens: { accessToken: string; refreshToken: string },
): VaultAuthResponse {
  const res: VaultAuthResponse = {
    accessToken: tokens.accessToken,
    refreshToken: tokens.refreshToken,
    saltB64: row.salt_b64,
    kdfParams: {
      mCostKib: row.kdf_m_cost,
      tCost: row.kdf_t_cost,
      pCost: row.kdf_p_cost,
    },
    wrappedDek: {
      nonceB64: row.dek_nonce_b64,
      ciphertextB64: row.encrypted_dek_b64,
    },
    keyVersion: row.key_version,
  };
  if (row.recovery_encrypted_dek_b64 && row.recovery_dek_nonce_b64) {
    res.recoveryWrappedDek = {
      nonceB64: row.recovery_dek_nonce_b64,
      ciphertextB64: row.recovery_encrypted_dek_b64,
    };
  }
  return res;
}

authRoutes.get('/params', async (c) => {
  const row = await c.env.DB.prepare(
    'SELECT salt_b64, kdf_m_cost, kdf_t_cost, kdf_p_cost, key_version FROM vault_config WHERE id = 1',
  ).first<
    Pick<
      VaultConfigRow,
      'salt_b64' | 'kdf_m_cost' | 'kdf_t_cost' | 'kdf_p_cost' | 'key_version'
    >
  >();

  if (!row) {
    const body: VaultParamsResponse = { initialized: false };
    return c.json(body);
  }

  const body: VaultParamsResponse = {
    initialized: true,
    saltB64: row.salt_b64,
    kdfParams: {
      mCostKib: row.kdf_m_cost,
      tCost: row.kdf_t_cost,
      pCost: row.kdf_p_cost,
    },
    keyVersion: row.key_version,
  };
  return c.json(body);
});

authRoutes.post('/setup', async (c) => {
  if (!c.env.SETUP_TOKEN || !c.env.JWT_SECRET) {
    return c.json(
      { error: 'Server SETUP_TOKEN or JWT_SECRET is not configured' },
      500,
    );
  }

  const body = await c.req.json<Partial<VaultSetupRequest>>().catch(() => null);
  if (!body || typeof body.setupToken !== 'string') {
    return c.json({ error: 'Invalid setup request body' }, 400);
  }

  const tokenOk = await timingSafeEqualStrings(
    body.setupToken,
    c.env.SETUP_TOKEN,
  );
  if (!tokenOk) {
    return c.json({ error: 'Invalid setup token' }, 403);
  }

  const existing = await c.env.DB.prepare(
    'SELECT id FROM vault_config WHERE id = 1',
  ).first<{ id: number }>();
  if (existing) {
    return c.json({ error: 'Vault is already initialized' }, 409);
  }

  if (
    typeof body.saltB64 !== 'string' ||
    !isValidBase64(body.saltB64) ||
    !isValidKdfParams(body.kdfParams) ||
    typeof body.authKeyB64 !== 'string' ||
    !isValidBase64(body.authKeyB64) ||
    !isValidWrappedKey(body.wrappedDek)
  ) {
    return c.json({ error: 'Invalid vault setup cryptographic parameters' }, 400);
  }

  if (
    body.recoveryWrappedDek !== undefined &&
    !isValidWrappedKey(body.recoveryWrappedDek)
  ) {
    return c.json({ error: 'Invalid recovery wrapped DEK' }, 400);
  }

  const { hashB64, saltB64 } = await hashAuthKey(body.authKeyB64);
  const now = new Date().toISOString();

  await c.env.DB.prepare(
    `INSERT INTO vault_config (
      id, salt_b64, kdf_m_cost, kdf_t_cost, kdf_p_cost,
      auth_verifier_hash, auth_verifier_salt,
      encrypted_dek_b64, dek_nonce_b64,
      recovery_encrypted_dek_b64, recovery_dek_nonce_b64,
      key_version, created_at, updated_at
    ) VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)`,
  )
    .bind(
      body.saltB64,
      body.kdfParams.mCostKib,
      body.kdfParams.tCost,
      body.kdfParams.pCost,
      hashB64,
      saltB64,
      body.wrappedDek.ciphertextB64,
      body.wrappedDek.nonceB64,
      body.recoveryWrappedDek?.ciphertextB64 ?? null,
      body.recoveryWrappedDek?.nonceB64 ?? null,
      now,
      now,
    )
    .run();

  const row = await c.env.DB.prepare(
    'SELECT * FROM vault_config WHERE id = 1',
  ).first<VaultConfigRow>();
  if (!row) {
    return c.json({ error: 'Failed to persist vault config' }, 500);
  }

  const tokens = await issueSessionTokens(
    c.env.DB,
    c.env.JWT_SECRET,
    row.key_version,
    'initial-device',
  );
  return c.json(buildAuthResponse(row, tokens), 201);
});

authRoutes.post('/login', async (c) => {
  if (!c.env.JWT_SECRET) {
    return c.json({ error: 'Server JWT_SECRET is not configured' }, 500);
  }

  const body = await c.req.json<Partial<VaultLoginRequest>>().catch(() => null);
  if (!body || typeof body.authKeyB64 !== 'string') {
    return c.json({ error: 'authKeyB64 is required' }, 400);
  }

  const row = await c.env.DB.prepare(
    'SELECT * FROM vault_config WHERE id = 1',
  ).first<VaultConfigRow>();
  if (!row) {
    return c.json({ error: 'Vault has not been initialized yet' }, 404);
  }

  const valid = await verifyAuthKey(
    body.authKeyB64,
    row.auth_verifier_salt,
    row.auth_verifier_hash,
  );
  if (!valid) {
    return c.json({ error: 'Invalid credentials' }, 401);
  }

  const tokens = await issueSessionTokens(
    c.env.DB,
    c.env.JWT_SECRET,
    row.key_version,
    body.deviceName,
  );
  return c.json(buildAuthResponse(row, tokens));
});

authRoutes.post('/refresh', async (c) => {
  if (!c.env.JWT_SECRET) {
    return c.json({ error: 'Server JWT_SECRET is not configured' }, 500);
  }

  const body = await c.req
    .json<Partial<VaultRefreshRequest>>()
    .catch(() => null);
  if (!body || typeof body.refreshToken !== 'string') {
    return c.json({ error: 'refreshToken is required' }, 400);
  }

  const payload = await verifyJwt(
    body.refreshToken,
    c.env.JWT_SECRET,
    'refresh',
  );
  if (!payload || !payload.jti) {
    return c.json({ error: 'Invalid or expired refresh token' }, 401);
  }

  const session = await c.env.DB.prepare(
    'SELECT jti, device_name, key_version, expires_at, revoked_at FROM refresh_sessions WHERE jti = ?',
  )
    .bind(payload.jti)
    .first<{
      jti: string;
      device_name: string | null;
      key_version: number;
      expires_at: string;
      revoked_at: string | null;
    }>();

  if (!session || session.revoked_at !== null) {
    return c.json({ error: 'Refresh session has been revoked' }, 401);
  }

  if (Date.parse(session.expires_at) <= Date.now()) {
    return c.json({ error: 'Refresh session expired' }, 401);
  }

  const vault = await c.env.DB.prepare(
    'SELECT key_version FROM vault_config WHERE id = 1',
  ).first<Pick<VaultConfigRow, 'key_version'>>();
  if (!vault || session.key_version !== vault.key_version) {
    return c.json({ error: 'Session invalidated by password rotation' }, 401);
  }

  const nowIso = new Date().toISOString();
  await c.env.DB.prepare(
    'UPDATE refresh_sessions SET revoked_at = ? WHERE jti = ?',
  )
    .bind(nowIso, session.jti)
    .run();

  const nextTokens = await issueSessionTokens(
    c.env.DB,
    c.env.JWT_SECRET,
    vault.key_version,
    session.device_name ?? undefined,
  );
  const response: VaultRefreshResponse = nextTokens;
  return c.json(response);
});

authRoutes.post('/logout', async (c) => {
  const body = await c.req
    .json<Partial<VaultRefreshRequest>>()
    .catch(() => null);
  if (body?.refreshToken && c.env.JWT_SECRET) {
    const payload = await verifyJwt(
      body.refreshToken,
      c.env.JWT_SECRET,
      'refresh',
    );
    if (payload?.jti) {
      await c.env.DB.prepare(
        'UPDATE refresh_sessions SET revoked_at = ? WHERE jti = ? AND revoked_at IS NULL',
      )
        .bind(new Date().toISOString(), payload.jti)
        .run();
    }
  }
  return c.json({ ok: true });
});

authRoutes.post('/rotate-password', requireAccessAuth, async (c) => {
  const body = await c.req
    .json<Partial<VaultRotatePasswordRequest>>()
    .catch(() => null);
  if (
    !body ||
    typeof body.newSaltB64 !== 'string' ||
    !isValidBase64(body.newSaltB64) ||
    !isValidKdfParams(body.newKdfParams) ||
    typeof body.newAuthKeyB64 !== 'string' ||
    !isValidBase64(body.newAuthKeyB64) ||
    !isValidWrappedKey(body.newWrappedDek)
  ) {
    return c.json({ error: 'Invalid password rotation payload' }, 400);
  }

  if (
    body.newRecoveryWrappedDek !== undefined &&
    !isValidWrappedKey(body.newRecoveryWrappedDek)
  ) {
    return c.json({ error: 'Invalid recovery wrapped DEK' }, 400);
  }

  const { hashB64, saltB64 } = await hashAuthKey(body.newAuthKeyB64);
  const now = new Date().toISOString();

  await c.env.DB.prepare(
    `UPDATE vault_config SET
      salt_b64 = ?,
      kdf_m_cost = ?,
      kdf_t_cost = ?,
      kdf_p_cost = ?,
      auth_verifier_hash = ?,
      auth_verifier_salt = ?,
      encrypted_dek_b64 = ?,
      dek_nonce_b64 = ?,
      recovery_encrypted_dek_b64 = COALESCE(?, recovery_encrypted_dek_b64),
      recovery_dek_nonce_b64 = COALESCE(?, recovery_dek_nonce_b64),
      key_version = key_version + 1,
      updated_at = ?
     WHERE id = 1`,
  )
    .bind(
      body.newSaltB64,
      body.newKdfParams.mCostKib,
      body.newKdfParams.tCost,
      body.newKdfParams.pCost,
      hashB64,
      saltB64,
      body.newWrappedDek.ciphertextB64,
      body.newWrappedDek.nonceB64,
      body.newRecoveryWrappedDek?.ciphertextB64 ?? null,
      body.newRecoveryWrappedDek?.nonceB64 ?? null,
      now,
    )
    .run();

  await c.env.DB.prepare(
    'UPDATE refresh_sessions SET revoked_at = ? WHERE revoked_at IS NULL',
  )
    .bind(now)
    .run();

  const row = await c.env.DB.prepare(
    'SELECT * FROM vault_config WHERE id = 1',
  ).first<VaultConfigRow>();
  if (!row) {
    return c.json({ error: 'Vault not found' }, 404);
  }

  const tokens = await issueSessionTokens(
    c.env.DB,
    c.env.JWT_SECRET,
    row.key_version,
    'rotated-device',
  );
  return c.json(buildAuthResponse(row, tokens));
});

export default authRoutes;
