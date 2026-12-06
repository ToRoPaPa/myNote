use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::models::CleanupReport;

pub const MAX_ATTACHMENT_BYTES: usize = 200 * 1024 * 1024;
pub const MEDIA_PROTOCOL_SCHEME: &str = "mynote-media";

/// Validates that a hash string is exactly 64 ASCII hexadecimal characters (prevents path traversal).
pub fn is_valid_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Builds the canonical platform-agnostic URI stored inside note HTML.
pub fn canonical_media_url(sha256: &str) -> String {
    format!("{MEDIA_PROTOCOL_SCHEME}://localhost/{}", sha256.to_lowercase())
}

/// Detects MIME type from magic bytes first, falling back to filename extension.
pub fn guess_mime_type(filename: &str, bytes: &[u8]) -> String {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "image/png".into();
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg".into();
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif".into();
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf".into();
    }
    if bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04]) {
        return "application/zip".into();
    }
    if bytes.starts_with(b"BM") {
        return "image/bmp".into();
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return "image/tiff".into();
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return "image/x-icon".into();
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if matches!(brand, b"avif" | b"avis") {
            return "image/avif".into();
        }
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") {
            return "image/heic".into();
        }
    }
    let head = std::str::from_utf8(&bytes[..bytes.len().min(512)]).unwrap_or("");
    if head.trim_start().starts_with("<svg") || head.contains("<svg ") {
        return "image/svg+xml".into();
    }

    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "heic" | "heif" => "image/heic",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "json" => "application/json",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Writes attachment bytes to `<attachments_dir>/<sha256>` atomically if not already present.
pub fn write_blob_if_missing(
    attachments_dir: &Path,
    sha256: &str,
    bytes: &[u8],
) -> Result<PathBuf, AppError> {
    let normalized = sha256.to_lowercase();
    if !is_valid_sha256(&normalized) {
        return Err(AppError::InvalidInput("Invalid SHA-256 hash".into()));
    }
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(AppError::InvalidInput(format!(
            "Attachment exceeds maximum allowed size of {} MiB",
            MAX_ATTACHMENT_BYTES / (1024 * 1024)
        )));
    }

    fs::create_dir_all(attachments_dir)?;
    let target = attachments_dir.join(&normalized);
    if target.exists() {
        return Ok(target);
    }

    let tmp_name = format!(".{normalized}.{}.tmp", uuid::Uuid::now_v7());
    let tmp_path = attachments_dir.join(tmp_name);
    fs::write(&tmp_path, bytes)?;

    // Retry briefly against transient Windows Defender / antivirus file locks on `.tmp`
    for delay_ms in [15_u64, 30, 60, 120, 240] {
        match fs::rename(&tmp_path, &target) {
            Ok(()) => return Ok(target),
            Err(_) if target.exists() => {
                let _ = fs::remove_file(&tmp_path);
                return Ok(target);
            }
            Err(_) => {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
        }
    }

    if fs::rename(&tmp_path, &target).is_err() {
        if !target.exists() {
            fs::write(&target, bytes)?;
        }
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(target)
}

/// Reads an attachment blob from `<attachments_dir>/<sha256>` after strict hash validation.
pub fn read_blob(attachments_dir: &Path, sha256: &str) -> Result<Vec<u8>, AppError> {
    let normalized = sha256.to_lowercase();
    if !is_valid_sha256(&normalized) {
        return Err(AppError::InvalidInput("Invalid SHA-256 hash".into()));
    }
    let path = attachments_dir.join(&normalized);
    if !path.is_file() {
        return Err(AppError::NotFound(format!(
            "Attachment blob '{normalized}' not found"
        )));
    }
    Ok(fs::read(path)?)
}

/// Deletes files in `attachments_dir` whose SHA-256 names are not present in `active_hashes`.
pub fn cleanup_orphan_files(
    attachments_dir: &Path,
    active_hashes: &HashSet<String>,
) -> Result<CleanupReport, AppError> {
    if !attachments_dir.exists() {
        return Ok(CleanupReport {
            removed_files: 0,
            freed_bytes: 0,
        });
    }

    let mut removed_files = 0_u64;
    let mut freed_bytes = 0_u64;

    for entry in fs::read_dir(attachments_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let normalized = name.to_lowercase();
        if !is_valid_sha256(&normalized) {
            continue;
        }
        if !active_hashes.contains(&normalized) {
            let size = entry.metadata()?.len();
            fs::remove_file(&path)?;
            removed_files += 1;
            freed_bytes += size;
        }
    }

    Ok(CleanupReport {
        removed_files,
        freed_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::sha256_hex;

    #[test]
    fn sha256_validation_rejects_traversal_and_malformed_hashes() {
        let valid = sha256_hex(b"hello");
        assert!(is_valid_sha256(&valid));
        assert!(!is_valid_sha256("../etc/passwd"));
        assert!(!is_valid_sha256("abcd"));
        assert!(!is_valid_sha256(&format!("{}z", &valid[..63])));
    }

    #[test]
    fn guess_mime_detects_magic_bytes_and_extensions() {
        assert_eq!(
            guess_mime_type("photo", &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
            "image/png"
        );
        assert_eq!(guess_mime_type("pic.bin", &[0xff, 0xd8, 0xff, 0xe0]), "image/jpeg");
        assert_eq!(guess_mime_type("img.bin", b"BM1234"), "image/bmp");
        assert_eq!(guess_mime_type("scan.bin", b"II*\0\x08\0\0\0"), "image/tiff");
        assert_eq!(guess_mime_type("icon.bin", &[0x00, 0x00, 0x01, 0x00, 0x01, 0x00]), "image/x-icon");
        assert_eq!(guess_mime_type("hero.bin", b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00"), "image/avif");
        assert_eq!(guess_mime_type("photo.bin", b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00"), "image/heic");
        assert_eq!(guess_mime_type("fallback.heif", b"1234"), "image/heic");
        assert_eq!(guess_mime_type("doc.bin", b"%PDF-1.7"), "application/pdf");
        assert_eq!(guess_mime_type("notes.md", b"# Hello"), "text/markdown; charset=utf-8");
        assert_eq!(guess_mime_type("unknown.xyz", b"1234"), "application/octet-stream");
    }

    #[test]
    fn write_dedup_read_and_cleanup_orphans() {
        let dir = tempfile::tempdir().unwrap();
        let data_a = b"image-a-bytes";
        let hash_a = sha256_hex(data_a).to_lowercase();
        let data_b = b"image-b-bytes";
        let hash_b = sha256_hex(data_b).to_lowercase();

        let p1 = write_blob_if_missing(dir.path(), &hash_a, data_a).unwrap();
        let p2 = write_blob_if_missing(dir.path(), &hash_a, data_a).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(read_blob(dir.path(), &hash_a).unwrap(), data_a);

        write_blob_if_missing(dir.path(), &hash_b, data_b).unwrap();

        let mut active = HashSet::new();
        active.insert(hash_a.clone());

        let report = cleanup_orphan_files(dir.path(), &active).unwrap();
        assert_eq!(report.removed_files, 1);
        assert_eq!(report.freed_bytes, data_b.len() as u64);

        assert!(read_blob(dir.path(), &hash_a).is_ok());
        assert!(read_blob(dir.path(), &hash_b).is_err());
    }
}
