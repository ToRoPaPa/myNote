use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::crypto::{decrypt_payload, encrypt_payload, EncryptedBlob};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotebookPayload {
    pub parent_id: Option<String>,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TagPayload {
    pub name: String,
    pub color: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotePayload {
    pub notebook_id: Option<String>,
    pub title: String,
    pub content_html: String,
    pub content_plain: String,
    pub editor_mode: String,
    pub source_url: Option<String>,
    pub is_pinned: bool,
    pub is_trashed: bool,
    pub trashed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub tag_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMetaPayload {
    pub note_id: String,
    pub sha256: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub r2_key: Option<String>,
    pub enc_key_b64: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

pub fn build_sync_aad(item_type: &str, id: &str, key_version: i64) -> Vec<u8> {
    format!("{item_type}:{id}:v{key_version}").into_bytes()
}

pub fn encrypt_sync_item<T: Serialize>(
    dek: &[u8; 32],
    item_type: &str,
    id: &str,
    key_version: i64,
    payload: &T,
) -> Result<EncryptedBlob, AppError> {
    let json = serde_json::to_vec(payload)
        .map_err(|e| AppError::Internal(format!("Serialize sync payload failed: {e}")))?;
    let aad = build_sync_aad(item_type, id, key_version);
    encrypt_payload(&json, dek, &aad)
}

pub fn decrypt_sync_item<T: DeserializeOwned>(
    dek: &[u8; 32],
    item_type: &str,
    id: &str,
    key_version: i64,
    blob: &EncryptedBlob,
) -> Result<T, AppError> {
    let aad = build_sync_aad(item_type, id, key_version);
    let plaintext = decrypt_payload(blob, dek, &aad)?;
    serde_json::from_slice(&plaintext)
        .map_err(|e| AppError::Crypto(format!("Deserialize decrypted sync payload failed: {e}")))
}

pub fn encrypt_secret_string(
    dek: &[u8; 32],
    aad: &[u8],
    secret: &str,
) -> Result<String, AppError> {
    let blob = encrypt_payload(secret.as_bytes(), dek, aad)?;
    serde_json::to_string(&blob)
        .map_err(|e| AppError::Internal(format!("Serialize encrypted secret failed: {e}")))
}

pub fn decrypt_secret_string(
    dek: &[u8; 32],
    aad: &[u8],
    json_blob: &str,
) -> Result<String, AppError> {
    let blob: EncryptedBlob = serde_json::from_str(json_blob)
        .map_err(|e| AppError::Crypto(format!("Invalid encrypted secret JSON: {e}")))?;
    let bytes = decrypt_payload(&blob, dek, aad)?;
    String::from_utf8(bytes)
        .map_err(|e| AppError::Crypto(format!("Decrypted secret is not UTF-8: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::generate_dek;

    #[test]
    fn sync_item_roundtrip_and_aad_binding() {
        let dek = generate_dek();
        let note = NotePayload {
            notebook_id: Some("nb-1".into()),
            title: "加密同步測試".into(),
            content_html: "<p>Secret HTML</p>".into(),
            content_plain: "Secret HTML".into(),
            editor_mode: "wysiwyg".into(),
            source_url: None,
            is_pinned: true,
            is_trashed: false,
            trashed_at: None,
            created_at: "2026-12-01T00:00:00Z".into(),
            updated_at: "2026-12-01T00:00:00Z".into(),
            deleted_at: None,
            tag_ids: vec!["tag-1".into(), "tag-2".into()],
        };

        let blob = encrypt_sync_item(&dek, "note", "note-1", 1, &note).unwrap();
        let decoded: NotePayload =
            decrypt_sync_item(&dek, "note", "note-1", 1, &blob).unwrap();
        assert_eq!(decoded, note);

        // Wrong ID or key version AAD must fail
        assert!(decrypt_sync_item::<NotePayload>(&dek, "note", "note-2", 1, &blob).is_err());
        assert!(decrypt_sync_item::<NotePayload>(&dek, "note", "note-1", 2, &blob).is_err());
    }

    #[test]
    fn encrypted_secret_string_roundtrip_and_wrong_key() {
        let dek = generate_dek();
        let wrong = generate_dek();
        let aad = b"mynote-refresh-token-v1";
        let enc = encrypt_secret_string(&dek, aad, "jwt.refresh.token").unwrap();
        assert_eq!(
            decrypt_secret_string(&dek, aad, &enc).unwrap(),
            "jwt.refresh.token"
        );
        assert!(decrypt_secret_string(&wrong, aad, &enc).is_err());
    }
}
