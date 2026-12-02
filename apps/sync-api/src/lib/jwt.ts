import {
  base64UrlToBytes,
  bytesToBase64Url,
} from './crypto';

export const ACCESS_TOKEN_TTL_SEC = 900; // 15 minutes
export const REFRESH_TOKEN_TTL_SEC = 30 * 24 * 3600; // 30 days

export interface TokenPayload {
  sub: 'owner';
  type: 'access' | 'refresh';
  kv: number;
  jti?: string;
  iat: number;
  exp: number;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

async function importHmacKey(secret: string, usages: KeyUsage[]): Promise<CryptoKey> {
  return crypto.subtle.importKey(
    'raw',
    encoder.encode(secret),
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    usages,
  );
}

export async function signJwt(
  payload: TokenPayload,
  secret: string,
): Promise<string> {
  const headerB64 = bytesToBase64Url(
    encoder.encode(JSON.stringify({ alg: 'HS256', typ: 'JWT' })),
  );
  const payloadB64 = bytesToBase64Url(encoder.encode(JSON.stringify(payload)));
  const signingInput = `${headerB64}.${payloadB64}`;

  const key = await importHmacKey(secret, ['sign']);
  const sig = await crypto.subtle.sign('HMAC', key, encoder.encode(signingInput));
  return `${signingInput}.${bytesToBase64Url(new Uint8Array(sig))}`;
}

export async function verifyJwt(
  token: string,
  secret: string,
  expectedType: 'access' | 'refresh',
): Promise<TokenPayload | null> {
  const parts = token.split('.');
  if (parts.length !== 3) return null;

  const [headerB64, payloadB64, sigB64] = parts;
  if (!headerB64 || !payloadB64 || !sigB64) return null;

  try {
    const headerJson = JSON.parse(
      decoder.decode(base64UrlToBytes(headerB64)),
    ) as { alg?: string; typ?: string };
    if (headerJson.alg !== 'HS256') return null;

    const key = await importHmacKey(secret, ['verify']);
    const validSig = await crypto.subtle.verify(
      'HMAC',
      key,
      base64UrlToBytes(sigB64),
      encoder.encode(`${headerB64}.${payloadB64}`),
    );
    if (!validSig) return null;

    const payload = JSON.parse(
      decoder.decode(base64UrlToBytes(payloadB64)),
    ) as Partial<TokenPayload>;

    if (
      payload.sub !== 'owner' ||
      payload.type !== expectedType ||
      typeof payload.kv !== 'number' ||
      typeof payload.iat !== 'number' ||
      typeof payload.exp !== 'number'
    ) {
      return null;
    }

    const nowSec = Math.floor(Date.now() / 1000);
    if (payload.exp <= nowSec) return null;

    return payload as TokenPayload;
  } catch {
    return null;
  }
}
