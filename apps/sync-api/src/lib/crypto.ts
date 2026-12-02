const PBKDF2_ITERATIONS = 100_000; // Cloudflare Workers Web Crypto maximum

export function bytesToBase64(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = '';
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const chunk = bytes.subarray(i, i + chunkSize);
    for (let j = 0; j < chunk.length; j++) {
      binary += String.fromCharCode(chunk[j]);
    }
  }
  return btoa(binary);
}

export function base64ToBytes(b64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(b64);
  const out = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

export function bytesToBase64Url(bytes: Uint8Array): string {
  return bytesToBase64(bytes)
    .replaceAll('+', '-')
    .replaceAll('/', '_')
    .replace(/=+$/, '');
}

export function base64UrlToBytes(b64u: string): Uint8Array<ArrayBuffer> {
  const padded =
    b64u.replaceAll('-', '+').replaceAll('_', '/') +
    '==='.slice((b64u.length + 3) % 4);
  return base64ToBytes(padded);
}

export function timingSafeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a[i] ^ b[i];
  }
  return diff === 0;
}

export async function timingSafeEqualStrings(a: string, b: string): Promise<boolean> {
  const enc = new TextEncoder();
  const [ha, hb] = await Promise.all([
    crypto.subtle.digest('SHA-256', enc.encode(a)),
    crypto.subtle.digest('SHA-256', enc.encode(b)),
  ]);
  return timingSafeEqual(new Uint8Array(ha), new Uint8Array(hb));
}

export function isValidBase64(input: string): boolean {
  if (!input || input.length % 4 !== 0) return false;
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(input)) return false;
  try {
    atob(input);
    return true;
  } catch {
    return false;
  }
}

/**
 * Derives a server-side PBKDF2-SHA256 verifier from the client's `authKeyB64`.
 * Note: The client already derived `authKeyB64` via Argon2id on-device.
 */
export async function hashAuthKey(
  authKeyB64: string,
  existingSaltB64?: string,
): Promise<{ hashB64: string; saltB64: string }> {
  const keyBytes = base64ToBytes(authKeyB64);
  const saltBytes = existingSaltB64
    ? base64ToBytes(existingSaltB64)
    : crypto.getRandomValues(new Uint8Array(new ArrayBuffer(16)));

  const imported = await crypto.subtle.importKey(
    'raw',
    keyBytes,
    'PBKDF2',
    false,
    ['deriveBits'],
  );

  const derived = await crypto.subtle.deriveBits(
    {
      name: 'PBKDF2',
      salt: saltBytes,
      iterations: PBKDF2_ITERATIONS,
      hash: 'SHA-256',
    },
    imported,
    256,
  );

  return {
    hashB64: bytesToBase64(new Uint8Array(derived)),
    saltB64: bytesToBase64(saltBytes),
  };
}

export async function verifyAuthKey(
  authKeyB64: string,
  saltB64: string,
  expectedHashB64: string,
): Promise<boolean> {
  if (!isValidBase64(authKeyB64)) return false;
  const { hashB64 } = await hashAuthKey(authKeyB64, saltB64);
  return timingSafeEqual(base64ToBytes(hashB64), base64ToBytes(expectedHashB64));
}
