use std::io::{Read, Write};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::stream::{DecryptorBE32, EncryptorBE32};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::error::AppError;

const DEK_WRAP_AAD: &[u8] = b"mynote-dek-v1";
const RECOVERY_WRAP_AAD: &[u8] = b"mynote-recovery-dek-v1";
const STREAM_MAGIC: &[u8; 4] = b"MN01";
const STREAM_NONCE_LEN: usize = 19; // XChaCha20Poly1305 (24B) - BE32 counter/flag (5B)
const STREAM_CHUNK_SIZE: usize = 64 * 1024;
const RECOVERY_PREFIX: &str = "MNK1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_cost_kib: 65_536,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

pub struct DerivedMasterKeys {
    pub auth_key: Zeroizing<[u8; 32]>,
    pub kek: Zeroizing<[u8; 32]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WrappedKey {
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedBlob {
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

pub fn generate_salt() -> [u8; 16] {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    salt
}

pub fn generate_dek() -> Zeroizing<[u8; 32]> {
    let mut dek = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(dek.as_mut());
    dek
}

/// Derives independent 256-bit `auth_key` and `kek` from the user's master password via Argon2id.
pub fn derive_master_keys(
    password: &str,
    salt: &[u8; 16],
    params: &KdfParams,
) -> Result<DerivedMasterKeys, AppError> {
    if password.is_empty() {
        return Err(AppError::InvalidInput("Password cannot be empty".into()));
    }
    let argon_params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(64))
        .map_err(|e| AppError::Crypto(format!("Invalid Argon2 parameters: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);

    let mut out = Zeroizing::new([0u8; 64]);
    argon2
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|e| AppError::Crypto(format!("Argon2id derivation failed: {e}")))?;

    let mut auth_key = Zeroizing::new([0u8; 32]);
    let mut kek = Zeroizing::new([0u8; 32]);
    auth_key.copy_from_slice(&out[..32]);
    kek.copy_from_slice(&out[32..64]);

    Ok(DerivedMasterKeys { auth_key, kek })
}

pub fn wrap_dek(dek: &[u8; 32], kek: &[u8; 32]) -> Result<WrappedKey, AppError> {
    wrap_key_with_aad(dek, kek, DEK_WRAP_AAD)
}

pub fn unwrap_dek(wrapped: &WrappedKey, kek: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>, AppError> {
    unwrap_key_with_aad(wrapped, kek, DEK_WRAP_AAD)
}

pub fn wrap_dek_with_recovery(
    dek: &[u8; 32],
    recovery_key: &[u8; 32],
) -> Result<WrappedKey, AppError> {
    wrap_key_with_aad(dek, recovery_key, RECOVERY_WRAP_AAD)
}

pub fn unwrap_dek_with_recovery(
    wrapped: &WrappedKey,
    recovery_key: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>, AppError> {
    unwrap_key_with_aad(wrapped, recovery_key, RECOVERY_WRAP_AAD)
}

fn wrap_key_with_aad(
    secret: &[u8; 32],
    wrapping_key: &[u8; 32],
    aad: &[u8],
) -> Result<WrappedKey, AppError> {
    let blob = encrypt_payload(secret, wrapping_key, aad)?;
    Ok(WrappedKey {
        nonce_b64: blob.nonce_b64,
        ciphertext_b64: blob.ciphertext_b64,
    })
}

fn unwrap_key_with_aad(
    wrapped: &WrappedKey,
    wrapping_key: &[u8; 32],
    aad: &[u8],
) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let blob = EncryptedBlob {
        nonce_b64: wrapped.nonce_b64.clone(),
        ciphertext_b64: wrapped.ciphertext_b64.clone(),
    };
    let mut plaintext = decrypt_payload(&blob, wrapping_key, aad)?;
    if plaintext.len() != 32 {
        plaintext.zeroize();
        return Err(AppError::Crypto("Unwrapped DEK has invalid length".into()));
    }
    let mut dek = Zeroizing::new([0u8; 32]);
    dek.copy_from_slice(&plaintext);
    plaintext.zeroize();
    Ok(dek)
}

/// Generates a 256-bit recovery key and formats it as `MNK1-XXXX-...` (with a 2-byte SHA-256 checksum).
pub fn generate_recovery_key() -> (String, Zeroizing<[u8; 32]>) {
    let key = generate_dek();
    let checksum = recovery_checksum(&key);
    let mut full = Zeroizing::new([0u8; 34]);
    full[..32].copy_from_slice(key.as_ref());
    full[32..34].copy_from_slice(&checksum);

    let hex_str = hex_encode(full.as_ref());
    let mut formatted = String::from(RECOVERY_PREFIX);
    for chunk in hex_str.as_bytes().chunks(4) {
        formatted.push('-');
        formatted.push_str(std::str::from_utf8(chunk).expect("ascii hex"));
    }
    (formatted, key)
}

/// Parses and checksum-verifies a formatted recovery key string.
pub fn parse_recovery_key(formatted: &str) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let cleaned: String = formatted
        .trim()
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\t' | '\n' | '\r'))
        .collect();

    let hex_part = cleaned
        .strip_prefix(RECOVERY_PREFIX)
        .or_else(|| cleaned.strip_prefix("mnk1"))
        .ok_or_else(|| AppError::InvalidInput("Recovery key must start with MNK1-".into()))?;

    let mut bytes = Zeroizing::new(hex_decode(hex_part)?);
    if bytes.len() != 34 {
        return Err(AppError::InvalidInput("Recovery key has invalid length".into()));
    }

    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(&bytes[..32]);
    let expected = recovery_checksum(&key);
    if bytes[32..34] != expected {
        bytes.zeroize();
        return Err(AppError::InvalidInput(
            "Recovery key checksum mismatch".into(),
        ));
    }
    Ok(key)
}

fn recovery_checksum(key: &[u8; 32]) -> [u8; 2] {
    let digest = Sha256::digest(key);
    [digest[0], digest[1]]
}

pub fn encrypt_payload(
    plaintext: &[u8],
    key: &[u8; 32],
    aad: &[u8],
) -> Result<EncryptedBlob, AppError> {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let mut nonce_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| AppError::Crypto("Encryption failed".into()))?;

    Ok(EncryptedBlob {
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(ciphertext),
    })
}

pub fn decrypt_payload(
    blob: &EncryptedBlob,
    key: &[u8; 32],
    aad: &[u8],
) -> Result<Vec<u8>, AppError> {
    let nonce_vec = B64
        .decode(&blob.nonce_b64)
        .map_err(|_| AppError::Crypto("Invalid base64 nonce".into()))?;
    if nonce_vec.len() != 24 {
        return Err(AppError::Crypto("Invalid XChaCha20 nonce length".into()));
    }
    let ciphertext = B64
        .decode(&blob.ciphertext_b64)
        .map_err(|_| AppError::Crypto("Invalid base64 ciphertext".into()))?;

    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = XNonce::from_slice(&nonce_vec);

    cipher
        .decrypt(
            nonce,
            Payload {
                msg: &ciphertext,
                aad,
            },
        )
        .map_err(|_| AppError::Crypto("Decryption or authentication failed".into()))
}

/// Encrypts an arbitrary-length byte stream in 64 KiB chunks using XChaCha20-Poly1305 BE32.
///
/// Format: `b"MN01"` (4B) || `nonce` (19B) || repeated `[u32 BE frame_len][ciphertext_frame]`.
pub fn encrypt_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    key: &[u8; 32],
) -> Result<(), AppError> {
    let mut nonce_bytes = [0u8; STREAM_NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);

    writer.write_all(STREAM_MAGIC)?;
    writer.write_all(&nonce_bytes)?;

    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let mut encryptor = EncryptorBE32::from_aead(cipher, nonce_bytes.as_slice().into());

    let mut current = read_chunk(reader, STREAM_CHUNK_SIZE)?;
    loop {
        let next = read_chunk(reader, STREAM_CHUNK_SIZE)?;
        if next.is_empty() {
            let ct = encryptor
                .encrypt_last(current.as_slice())
                .map_err(|_| AppError::Crypto("Stream final chunk encryption failed".into()))?;
            write_frame(writer, &ct)?;
            break;
        } else {
            let ct = encryptor
                .encrypt_next(current.as_slice())
                .map_err(|_| AppError::Crypto("Stream chunk encryption failed".into()))?;
            write_frame(writer, &ct)?;
            current = next;
        }
    }
    writer.flush()?;
    Ok(())
}

/// Decrypts a byte stream produced by [`encrypt_stream`], authenticating every chunk and final block.
pub fn decrypt_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    key: &[u8; 32],
) -> Result<(), AppError> {
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|_| AppError::Crypto("Truncated encrypted stream header".into()))?;
    if &magic != STREAM_MAGIC {
        return Err(AppError::Crypto("Invalid encrypted stream magic".into()));
    }

    let mut nonce_bytes = [0u8; STREAM_NONCE_LEN];
    reader
        .read_exact(&mut nonce_bytes)
        .map_err(|_| AppError::Crypto("Truncated encrypted stream nonce".into()))?;

    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let mut decryptor = DecryptorBE32::from_aead(cipher, nonce_bytes.as_slice().into());

    let mut current = read_frame(reader)?
        .ok_or_else(|| AppError::Crypto("Encrypted stream contains no frames".into()))?;

    loop {
        if let Some(next) = read_frame(reader)? {
            let pt = decryptor
                .decrypt_next(current.as_slice())
                .map_err(|_| AppError::Crypto("Stream chunk decryption failed".into()))?;
            writer.write_all(&pt)?;
            current = next;
        } else {
            let pt = decryptor
                .decrypt_last(current.as_slice())
                .map_err(|_| AppError::Crypto("Stream final chunk decryption failed".into()))?;
            writer.write_all(&pt)?;
            break;
        }
    }
    writer.flush()?;
    Ok(())
}

fn read_chunk<R: Read>(reader: &mut R, max_len: usize) -> Result<Vec<u8>, AppError> {
    let mut buf = vec![0u8; max_len];
    let mut filled = 0;
    while filled < max_len {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    buf.truncate(filled);
    Ok(buf)
}

fn write_frame<W: Write>(writer: &mut W, frame: &[u8]) -> Result<(), AppError> {
    let len = u32::try_from(frame.len())
        .map_err(|_| AppError::Crypto("Encrypted frame exceeds u32 length".into()))?;
    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(frame)?;
    Ok(())
}

fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>, AppError> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..])?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(AppError::Crypto("Truncated frame length in stream".into()));
        }
        read_so_far += n;
    }
    let frame_len = u32::from_be_bytes(len_buf) as usize;
    if frame_len > STREAM_CHUNK_SIZE + 1024 {
        return Err(AppError::Crypto("Encrypted frame length exceeds bound".into()));
    }
    let mut frame = vec![0u8; frame_len];
    reader
        .read_exact(&mut frame)
        .map_err(|_| AppError::Crypto("Truncated frame payload in stream".into()))?;
    Ok(Some(frame))
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&Sha256::digest(data))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(input: &str) -> Result<Vec<u8>, AppError> {
    if !input.len().is_multiple_of(2) {
        return Err(AppError::InvalidInput("Invalid hex length".into()));
    }
    let mut out = Vec::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, AppError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(AppError::InvalidInput("Invalid hex character".into())),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn fast_test_kdf() -> KdfParams {
        KdfParams {
            m_cost_kib: 4096,
            t_cost: 1,
            p_cost: 1,
        }
    }

    #[test]
    fn argon2id_derivation_is_deterministic_and_independent() {
        let salt = [42u8; 16];
        let params = fast_test_kdf();
        let k1 = derive_master_keys("correct-horse-battery", &salt, &params).unwrap();
        let k2 = derive_master_keys("correct-horse-battery", &salt, &params).unwrap();
        assert_eq!(*k1.auth_key, *k2.auth_key);
        assert_eq!(*k1.kek, *k2.kek);
        assert_ne!(*k1.auth_key, *k1.kek);

        let k3 = derive_master_keys("different-password", &salt, &params).unwrap();
        assert_ne!(*k1.kek, *k3.kek);
    }

    #[test]
    fn dek_wrap_and_unwrap_rejects_wrong_kek() {
        let salt = generate_salt();
        let keys = derive_master_keys("master-pass", &salt, &fast_test_kdf()).unwrap();
        let wrong_keys = derive_master_keys("wrong-pass", &salt, &fast_test_kdf()).unwrap();
        let dek = generate_dek();

        let wrapped = wrap_dek(&dek, &keys.kek).unwrap();
        let unwrapped = unwrap_dek(&wrapped, &keys.kek).unwrap();
        assert_eq!(*unwrapped, *dek);

        assert!(unwrap_dek(&wrapped, &wrong_keys.kek).is_err());
    }

    #[test]
    fn recovery_key_roundtrip_and_checksum_validation() {
        let dek = generate_dek();
        let (formatted, rk) = generate_recovery_key();
        assert!(formatted.starts_with("MNK1-"));

        let parsed = parse_recovery_key(&formatted.to_lowercase()).unwrap();
        assert_eq!(*parsed, *rk);

        let wrapped = wrap_dek_with_recovery(&dek, &rk).unwrap();
        let unwrapped = unwrap_dek_with_recovery(&wrapped, &parsed).unwrap();
        assert_eq!(*unwrapped, *dek);

        let mut corrupted = formatted.clone();
        let last = corrupted.pop().unwrap();
        corrupted.push(if last == 'A' { 'B' } else { 'A' });
        assert!(parse_recovery_key(&corrupted).is_err());
    }

    #[test]
    fn payload_encrypt_decrypt_checks_aad_and_tampering() {
        let dek = generate_dek();
        let plaintext = "機密筆記內容 🔒".as_bytes();
        let aad = b"note:01900000:v1";

        let blob = encrypt_payload(plaintext, &dek, aad).unwrap();
        let decrypted = decrypt_payload(&blob, &dek, aad).unwrap();
        assert_eq!(decrypted, plaintext);

        // Wrong AAD must fail
        assert!(decrypt_payload(&blob, &dek, b"note:01900000:v2").is_err());

        // Tampered ciphertext must fail
        let mut raw_ct = B64.decode(&blob.ciphertext_b64).unwrap();
        raw_ct[0] ^= 0xff;
        let tampered = EncryptedBlob {
            nonce_b64: blob.nonce_b64,
            ciphertext_b64: B64.encode(raw_ct),
        };
        assert!(decrypt_payload(&tampered, &dek, aad).is_err());
    }

    #[test]
    fn streaming_encrypt_decrypt_handles_multichunk_empty_and_corruption() {
        let key = generate_dek();

        // Multi-chunk (> 200 KiB -> 4 chunks)
        let original: Vec<u8> = (0..210_000).map(|i| (i % 251) as u8).collect();
        let mut encrypted = Vec::new();
        encrypt_stream(&mut Cursor::new(&original), &mut encrypted, &key).unwrap();

        let mut decrypted = Vec::new();
        decrypt_stream(&mut Cursor::new(&encrypted), &mut decrypted, &key).unwrap();
        assert_eq!(decrypted, original);

        // Empty input roundtrip
        let mut enc_empty = Vec::new();
        encrypt_stream(&mut Cursor::new(b""), &mut enc_empty, &key).unwrap();
        let mut dec_empty = Vec::new();
        decrypt_stream(&mut Cursor::new(&enc_empty), &mut dec_empty, &key).unwrap();
        assert!(dec_empty.is_empty());

        // Corrupt a byte inside encrypted stream
        let mut corrupted = encrypted.clone();
        let mid = corrupted.len() / 2;
        corrupted[mid] ^= 0x01;
        let mut out = Vec::new();
        assert!(decrypt_stream(&mut Cursor::new(&corrupted), &mut out, &key).is_err());
    }
}
