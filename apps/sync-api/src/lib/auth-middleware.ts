import type { MiddlewareHandler } from 'hono';
import type { AppEnv, VaultConfigRow } from '../types';
import { verifyJwt } from './jwt';

export const requireAccessAuth: MiddlewareHandler<AppEnv> = async (c, next) => {
  const secret = c.env.JWT_SECRET;
  if (!secret) {
    return c.json({ error: 'Server JWT_SECRET is not configured' }, 500);
  }

  const authHeader = c.req.header('Authorization') ?? '';
  const match = authHeader.match(/^Bearer\s+(.+)$/i);
  if (!match) {
    return c.json({ error: 'Missing or invalid Authorization header' }, 401);
  }

  const payload = await verifyJwt(match[1].trim(), secret, 'access');
  if (!payload) {
    return c.json({ error: 'Invalid or expired access token' }, 401);
  }

  const vault = await c.env.DB.prepare(
    'SELECT key_version FROM vault_config WHERE id = 1',
  ).first<Pick<VaultConfigRow, 'key_version'>>();

  if (!vault || payload.kv !== vault.key_version) {
    return c.json({ error: 'Token invalidated by vault key rotation' }, 401);
  }

  c.set('keyVersion', payload.kv);
  await next();
};
