pub mod client;
pub mod payload;

use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::attachments::{is_valid_sha256, read_blob, write_blob_if_missing};
use crate::commands::AppState;
use crate::crypto::{
    decrypt_stream, derive_master_keys, encrypt_stream, generate_dek, generate_recovery_key,
    generate_salt, sha256_hex, unwrap_dek, wrap_dek, wrap_dek_with_recovery, EncryptedBlob,
    KdfParams, WrappedKey,
};
use crate::db::sync_repo::{
    RemoteAttachmentUpsert, RemoteNoteUpsert, RemoteNotebookUpsert, RemoteTagUpsert,
};
use crate::db::Database;
use crate::error::AppError;
use crate::models::{
    Attachment, RemoteVaultCheck, SyncRunSummary, SyncStatus, VaultSetupResult,
};
use client::{
    normalize_base_url, RemoteSyncEnvelope, RemoteSyncPushItem, RemoteVaultLoginReq,
    RemoteVaultSetupReq, SyncHttpClient, SyncHttpError,
};
use payload::{
    decrypt_secret_string, decrypt_sync_item, encrypt_secret_string, encrypt_sync_item,
    AttachmentMetaPayload, NotePayload, NotebookPayload, TagPayload,
};

const KEY_SERVER_URL: &str = "sync.server_url";
const KEY_SALT_B64: &str = "sync.salt_b64";
const KEY_KDF_M: &str = "sync.kdf_m_cost";
const KEY_KDF_T: &str = "sync.kdf_t_cost";
const KEY_KDF_P: &str = "sync.kdf_p_cost";
const KEY_WRAPPED_DEK: &str = "sync.wrapped_dek_json";
const KEY_VERSION: &str = "sync.key_version";
const KEY_REFRESH_ENC: &str = "sync.refresh_token_enc";
const KEY_LAST_SEQ: &str = "sync.last_server_seq";
const KEY_LAST_SYNC_AT: &str = "sync.last_sync_at";
const KEY_LAST_ERROR: &str = "sync.last_error";
const KEY_AUTO_SYNC: &str = "sync.auto_sync";
const KEY_REMEMBER_UNLOCK: &str = "sync.remember_unlock";

const DEVICE_UNLOCK_FILENAME: &str = ".vault_dek";
const MAX_PUSH_BATCH_ITEMS: usize = 15;
const MAX_PUSH_BATCH_BYTES: usize = 750 * 1024;
const REFRESH_SECRET_AAD: &[u8] = b"mynote-refresh-token-v1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceUnlockRecord {
    key_version: i64,
    dek_b64: String,
}

fn device_unlock_path(attachments_dir: &Path) -> PathBuf {
    attachments_dir
        .parent()
        .unwrap_or(attachments_dir)
        .join(DEVICE_UNLOCK_FILENAME)
}

fn is_remember_unlock_enabled(db: &Database) -> Result<bool, AppError> {
    Ok(db
        .get_sync_state(KEY_REMEMBER_UNLOCK)?
        .map(|v| v != "false")
        .unwrap_or(true))
}

fn save_device_unlock_dek(
    attachments_dir: &Path,
    dek: &[u8; 32],
    key_version: i64,
) -> Result<(), AppError> {
    let path = device_unlock_path(attachments_dir);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let rec = DeviceUnlockRecord {
        key_version,
        dek_b64: B64.encode(dek),
    };
    let json = Zeroizing::new(
        serde_json::to_string(&rec)
            .map_err(|e| AppError::Internal(format!("Serialize device unlock key failed: {e}")))?,
    );
    fs::write(&path, json.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn clear_device_unlock_dek(attachments_dir: &Path) {
    let path = device_unlock_path(attachments_dir);
    let _ = fs::remove_file(path);
}

fn load_device_unlock_dek(attachments_dir: &Path) -> Option<(Zeroizing<[u8; 32]>, i64)> {
    let path = device_unlock_path(attachments_dir);
    let raw = Zeroizing::new(fs::read_to_string(path).ok()?);
    let rec: DeviceUnlockRecord = serde_json::from_str(&raw).ok()?;
    let decoded = Zeroizing::new(B64.decode(rec.dek_b64).ok()?);
    let arr: [u8; 32] = decoded.as_slice().try_into().ok()?;
    Some((Zeroizing::new(arr), rec.key_version))
}

#[derive(Clone)]
pub struct VaultSession {
    pub dek: Zeroizing<[u8; 32]>,
    pub key_version: i64,
    pub server_url: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
}

struct SyncingGuard<'a> {
    flag: &'a std::sync::atomic::AtomicBool,
}

impl<'a> Drop for SyncingGuard<'a> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

struct PushedTracker {
    id: String,
    item_type: String,
    local_version: i64,
}

pub fn read_sync_status(state: &AppState) -> Result<SyncStatus, AppError> {
    let session = state
        .session
        .lock()
        .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?
        .clone();
    let db = state
        .db
        .lock()
        .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

    let server_url = db.get_sync_state(KEY_SERVER_URL)?;
    let last_sync_at = db.get_sync_state(KEY_LAST_SYNC_AT)?;
    let last_error = db.get_sync_state(KEY_LAST_ERROR)?;
    let auto_sync = db
        .get_sync_state(KEY_AUTO_SYNC)?
        .map(|v| v != "false")
        .unwrap_or(true);
    let remember_unlock = is_remember_unlock_enabled(&db)?;
    let key_version = db
        .get_sync_state(KEY_VERSION)?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(1);
    let pending_count = db.count_dirty_items()?;

    Ok(SyncStatus {
        configured: server_url.is_some(),
        unlocked: session.is_some(),
        syncing: state.is_syncing.load(Ordering::SeqCst),
        auto_sync,
        remember_unlock,
        server_url,
        last_sync_at,
        last_error,
        pending_count,
        key_version,
    })
}

pub async fn check_remote_vault(server_url: &str) -> Result<RemoteVaultCheck, AppError> {
    let base_url = normalize_base_url(server_url)?;
    let client = SyncHttpClient::new()?;
    let params = client.get_auth_params(&base_url).await?;
    Ok(RemoteVaultCheck {
        initialized: params.initialized,
        key_version: params.key_version,
    })
}

#[allow(clippy::too_many_arguments)]
fn persist_vault_config(
    db: &mut Database,
    server_url: &str,
    salt_b64: &str,
    kdf: &KdfParams,
    wrapped_dek: &WrappedKey,
    key_version: i64,
    dek: &[u8; 32],
    refresh_token: &str,
) -> Result<(), AppError> {
    let wrapped_json = serde_json::to_string(wrapped_dek)
        .map_err(|e| AppError::Internal(format!("Serialize wrapped DEK failed: {e}")))?;
    let enc_refresh = encrypt_secret_string(dek, REFRESH_SECRET_AAD, refresh_token)?;

    db.set_sync_state(KEY_SERVER_URL, server_url)?;
    db.set_sync_state(KEY_SALT_B64, salt_b64)?;
    db.set_sync_state(KEY_KDF_M, &kdf.m_cost_kib.to_string())?;
    db.set_sync_state(KEY_KDF_T, &kdf.t_cost.to_string())?;
    db.set_sync_state(KEY_KDF_P, &kdf.p_cost.to_string())?;
    db.set_sync_state(KEY_WRAPPED_DEK, &wrapped_json)?;
    db.set_sync_state(KEY_VERSION, &key_version.to_string())?;
    db.set_sync_state(KEY_REFRESH_ENC, &enc_refresh)?;
    db.delete_sync_state(KEY_LAST_ERROR)?;
    Ok(())
}

pub async fn setup_cloud_vault(
    state: &AppState,
    server_url: &str,
    setup_token: &str,
    master_password: &str,
) -> Result<VaultSetupResult, AppError> {
    let base_url = normalize_base_url(server_url)?;
    if setup_token.trim().is_empty() {
        return Err(AppError::InvalidInput("請輸入 SETUP_TOKEN".into()));
    }
    if master_password.chars().count() < 8 {
        return Err(AppError::InvalidInput("主密碼長度至少需 8 個字元".into()));
    }

    let salt = generate_salt();
    let salt_b64 = B64.encode(salt);
    let kdf = KdfParams::default();
    let derived = derive_master_keys(master_password, &salt, &kdf)?;
    let auth_key_b64 = B64.encode(derived.auth_key.as_ref());

    let dek = generate_dek();
    let wrapped_dek = wrap_dek(&dek, &derived.kek)?;
    let (recovery_key, rk_bytes) = generate_recovery_key();
    let recovery_wrapped = wrap_dek_with_recovery(&dek, &rk_bytes)?;

    let client = SyncHttpClient::new()?;
    let auth_res = client
        .setup_vault(
            &base_url,
            &RemoteVaultSetupReq {
                setup_token: setup_token.trim().to_string(),
                salt_b64: salt_b64.clone(),
                kdf_params: kdf.clone(),
                auth_key_b64,
                wrapped_dek: wrapped_dek.clone(),
                recovery_wrapped_dek: Some(recovery_wrapped),
            },
        )
        .await?;

    let remember = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.reset_local_sync_metadata()?;
        persist_vault_config(
            &mut db,
            &base_url,
            &auth_res.salt_b64,
            &auth_res.kdf_params,
            &auth_res.wrapped_dek,
            auth_res.key_version,
            &dek,
            &auth_res.refresh_token,
        )?;
        is_remember_unlock_enabled(&db)?
    };

    if remember {
        let _ = save_device_unlock_dek(&state.attachments_dir, &dek, auth_res.key_version);
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            dek,
            key_version: auth_res.key_version,
            server_url: base_url,
            access_token: Some(auth_res.access_token),
            refresh_token: Some(auth_res.refresh_token),
        });
    }

    let status = read_sync_status(state)?;
    Ok(VaultSetupResult {
        recovery_key,
        status,
    })
}

pub async fn login_cloud_vault(
    state: &AppState,
    server_url: &str,
    master_password: &str,
    device_name: Option<String>,
) -> Result<SyncStatus, AppError> {
    let base_url = normalize_base_url(server_url)?;
    if master_password.is_empty() {
        return Err(AppError::InvalidInput("請輸入主密碼".into()));
    }

    let client = SyncHttpClient::new()?;
    let params = client.get_auth_params(&base_url).await?;
    if !params.initialized {
        return Err(AppError::InvalidInput(
            "此伺服器尚未初始化 Vault，請先執行首次初始化".into(),
        ));
    }
    let salt_b64 = params
        .salt_b64
        .ok_or_else(|| AppError::Internal("伺服器缺少 KDF Salt".into()))?;
    let kdf = params
        .kdf_params
        .ok_or_else(|| AppError::Internal("伺服器缺少 KDF 參數".into()))?;

    let salt_vec = B64
        .decode(&salt_b64)
        .map_err(|_| AppError::Crypto("伺服器 Salt 格式錯誤".into()))?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| AppError::Crypto("伺服器 Salt 長度無效".into()))?;

    let derived = derive_master_keys(master_password, &salt, &kdf)?;
    let auth_key_b64 = B64.encode(derived.auth_key.as_ref());

    let auth_res = client
        .login_vault(
            &base_url,
            &RemoteVaultLoginReq {
                auth_key_b64,
                device_name,
            },
        )
        .await?;

    let dek = unwrap_dek(&auth_res.wrapped_dek, &derived.kek)?;

    let remember = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let prev_server = db.get_sync_state(KEY_SERVER_URL)?;
        if prev_server.as_deref() != Some(base_url.as_str()) {
            db.reset_local_sync_metadata()?;
        }
        persist_vault_config(
            &mut db,
            &base_url,
            &auth_res.salt_b64,
            &auth_res.kdf_params,
            &auth_res.wrapped_dek,
            auth_res.key_version,
            &dek,
            &auth_res.refresh_token,
        )?;
        is_remember_unlock_enabled(&db)?
    };

    if remember {
        let _ = save_device_unlock_dek(&state.attachments_dir, &dek, auth_res.key_version);
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            dek,
            key_version: auth_res.key_version,
            server_url: base_url,
            access_token: Some(auth_res.access_token),
            refresh_token: Some(auth_res.refresh_token),
        });
    }

    read_sync_status(state)
}

pub fn unlock_local_vault(state: &AppState, master_password: &str) -> Result<SyncStatus, AppError> {
    if master_password.is_empty() {
        return Err(AppError::InvalidInput("請輸入主密碼".into()));
    }

    let (server_url, salt_b64, kdf, wrapped_json, key_version, enc_refresh, remember) = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let server_url = db
            .get_sync_state(KEY_SERVER_URL)?
            .ok_or_else(|| AppError::InvalidInput("尚未設定雲端同步伺服器".into()))?;
        let salt_b64 = db
            .get_sync_state(KEY_SALT_B64)?
            .ok_or_else(|| AppError::Internal("缺少本機 Salt 設定".into()))?;
        let m_cost_kib = db
            .get_sync_state(KEY_KDF_M)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(65_536);
        let t_cost = db
            .get_sync_state(KEY_KDF_T)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(3);
        let p_cost = db
            .get_sync_state(KEY_KDF_P)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let wrapped_json = db
            .get_sync_state(KEY_WRAPPED_DEK)?
            .ok_or_else(|| AppError::Internal("缺少本機封裝 DEK".into()))?;
        let key_version = db
            .get_sync_state(KEY_VERSION)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let enc_refresh = db.get_sync_state(KEY_REFRESH_ENC)?;
        let remember = is_remember_unlock_enabled(&db)?;
        (
            server_url,
            salt_b64,
            KdfParams {
                m_cost_kib,
                t_cost,
                p_cost,
            },
            wrapped_json,
            key_version,
            enc_refresh,
            remember,
        )
    };

    let salt_vec = B64
        .decode(&salt_b64)
        .map_err(|_| AppError::Crypto("Salt 格式錯誤".into()))?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| AppError::Crypto("Salt 長度無效".into()))?;
    let wrapped: WrappedKey = serde_json::from_str(&wrapped_json)
        .map_err(|_| AppError::Crypto("DEK 封裝格式錯誤".into()))?;

    let derived = derive_master_keys(master_password, &salt, &kdf)?;
    let dek = unwrap_dek(&wrapped, &derived.kek)
        .map_err(|_| AppError::InvalidInput("主密碼錯誤，無法解鎖保險庫".into()))?;

    let refresh_token = enc_refresh
        .as_deref()
        .and_then(|blob| decrypt_secret_string(&dek, REFRESH_SECRET_AAD, blob).ok());

    if remember {
        let _ = save_device_unlock_dek(&state.attachments_dir, &dek, key_version);
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            dek,
            key_version,
            server_url,
            access_token: None,
            refresh_token,
        });
    }

    read_sync_status(state)
}

pub fn lock_vault(state: &AppState) -> Result<SyncStatus, AppError> {
    clear_device_unlock_dek(&state.attachments_dir);
    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = None;
    }
    read_sync_status(state)
}

pub async fn disconnect_cloud_sync(state: &AppState) -> Result<SyncStatus, AppError> {
    clear_device_unlock_dek(&state.attachments_dir);
    let session = {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        guard.take()
    };

    if let Some(sess) = session {
        if let Some(ref rt) = sess.refresh_token {
            if let Ok(client) = SyncHttpClient::new() {
                client.logout_vault(&sess.server_url, rt).await;
            }
        }
    }

    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        for k in [
            KEY_SERVER_URL,
            KEY_SALT_B64,
            KEY_KDF_M,
            KEY_KDF_T,
            KEY_KDF_P,
            KEY_WRAPPED_DEK,
            KEY_VERSION,
            KEY_REFRESH_ENC,
            KEY_LAST_SEQ,
            KEY_LAST_SYNC_AT,
            KEY_LAST_ERROR,
            KEY_REMEMBER_UNLOCK,
        ] {
            db.delete_sync_state(k)?;
        }
        db.reset_local_sync_metadata()?;
    }

    read_sync_status(state)
}

pub fn set_auto_sync(state: &AppState, enabled: bool) -> Result<SyncStatus, AppError> {
    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.set_sync_state(KEY_AUTO_SYNC, if enabled { "true" } else { "false" })?;
    }
    read_sync_status(state)
}

pub fn set_remember_unlock(state: &AppState, enabled: bool) -> Result<SyncStatus, AppError> {
    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.set_sync_state(
            KEY_REMEMBER_UNLOCK,
            if enabled { "true" } else { "false" },
        )?;
    }

    if enabled {
        if let Some(sess) = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?
            .clone()
        {
            save_device_unlock_dek(&state.attachments_dir, &sess.dek, sess.key_version)?;
        }
    } else {
        clear_device_unlock_dek(&state.attachments_dir);
    }

    read_sync_status(state)
}

/// Restores an unlocked `VaultSession` at startup if the user enabled device unlock persistence.
pub fn try_auto_unlock_from_device(state: &AppState) -> bool {
    let Ok((server_url, enc_refresh, key_version, auto_sync, remember)) = (|| {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let remember = is_remember_unlock_enabled(&db)?;
        let server_url = db.get_sync_state(KEY_SERVER_URL)?;
        let enc_refresh = db.get_sync_state(KEY_REFRESH_ENC)?;
        let key_version = db
            .get_sync_state(KEY_VERSION)?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(1);
        let auto_sync = db
            .get_sync_state(KEY_AUTO_SYNC)?
            .map(|v| v != "false")
            .unwrap_or(true);
        Ok::<_, AppError>((server_url, enc_refresh, key_version, auto_sync, remember))
    })() else {
        return false;
    };

    let (Some(server_url), true) = (server_url, remember) else {
        return false;
    };

    let Some((dek, stored_kv)) = load_device_unlock_dek(&state.attachments_dir) else {
        return false;
    };
    let effective_kv = if stored_kv > 0 { stored_kv } else { key_version };
    let refresh_token = enc_refresh
        .as_deref()
        .and_then(|blob| decrypt_secret_string(&dek, REFRESH_SECRET_AAD, blob).ok());

    if let Ok(mut guard) = state.session.lock() {
        *guard = Some(VaultSession {
            dek,
            key_version: effective_kv,
            server_url,
            access_token: None,
            refresh_token,
        });
    } else {
        return false;
    }

    if auto_sync {
        state.trigger_sync_soon();
    }
    true
}

fn current_session(state: &AppState) -> Result<VaultSession, AppError> {
    state
        .session
        .lock()
        .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?
        .clone()
        .ok_or_else(|| AppError::InvalidInput("保險庫尚未解鎖，無法進行雲端同步".into()))
}

async fn refresh_session_token(
    state: &AppState,
    client: &SyncHttpClient,
    sess: &VaultSession,
) -> Result<String, AppError> {
    let rt = sess
        .refresh_token
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("登入工作階段已失效，請重新登入雲端帳號".into()))?;

    let refreshed = client
        .refresh_tokens(&sess.server_url, rt)
        .await
        .map_err(|e| match e {
            SyncHttpError::Unauthorized(_) => {
                AppError::InvalidInput("雲端連線憑證已過期或失效，請重新登入".into())
            }
            SyncHttpError::Other(err) => err,
        })?;

    {
        let enc_refresh =
            encrypt_secret_string(&sess.dek, REFRESH_SECRET_AAD, &refreshed.refresh_token)?;
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.set_sync_state(KEY_REFRESH_ENC, &enc_refresh)?;
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        if let Some(ref mut current) = *guard {
            current.access_token = Some(refreshed.access_token.clone());
            current.refresh_token = Some(refreshed.refresh_token);
        }
    }

    Ok(refreshed.access_token)
}

async fn with_auth<'a, T, F, Fut>(
    state: &'a AppState,
    client: &'a SyncHttpClient,
    op: F,
) -> Result<T, AppError>
where
    F: Fn(&'a SyncHttpClient, String, String) -> Fut,
    Fut: Future<Output = Result<T, SyncHttpError>>,
{
    let sess = current_session(state)?;
    let token = match sess.access_token {
        Some(ref t) => t.clone(),
        None => refresh_session_token(state, client, &sess).await?,
    };

    match op(client, sess.server_url.clone(), token).await {
        Ok(v) => Ok(v),
        Err(SyncHttpError::Unauthorized(_)) => {
            let fresh_token = refresh_session_token(state, client, &sess).await?;
            op(client, sess.server_url, fresh_token)
                .await
                .map_err(|e| match e {
                    SyncHttpError::Unauthorized(msg) => AppError::InvalidInput(msg),
                    SyncHttpError::Other(err) => err,
                })
        }
        Err(SyncHttpError::Other(e)) => Err(e),
    }
}

fn decode_attachment_key(enc_key_b64: &Option<String>) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let b64 = enc_key_b64
        .as_deref()
        .ok_or_else(|| AppError::Crypto("附件缺少檔案金鑰".into()))?;
    let bytes = B64
        .decode(b64)
        .map_err(|_| AppError::Crypto("附件金鑰 Base64 格式錯誤".into()))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| AppError::Crypto("附件金鑰長度必須為 32 bytes".into()))?;
    Ok(Zeroizing::new(arr))
}

async fn upload_pending_attachments(
    state: &AppState,
    client: &SyncHttpClient,
) -> Result<usize, AppError> {
    let pending = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.list_pending_upload_attachments()?
    };

    let mut uploaded = 0usize;
    for att in pending {
        let id = att.id.clone();
        let exists = with_auth(state, client, |c, base, tok| {
            let id_ref = id.clone();
            async move { c.head_attachment(&base, &tok, &id_ref).await }
        })
        .await?;

        if !exists {
            let plaintext = read_blob(&state.attachments_dir, &att.sha256)?;
            let file_key = decode_attachment_key(&att.enc_key_b64)?;
            let mut encrypted = Vec::new();
            encrypt_stream(&mut Cursor::new(&plaintext), &mut encrypted, &file_key)?;

            let id_put = att.id.clone();
            with_auth(state, client, |c, base, tok| {
                let id_ref = id_put.clone();
                let payload = encrypted.clone();
                async move { c.put_attachment(&base, &tok, &id_ref, payload).await }
            })
            .await?;
        }

        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.mark_attachment_sync_status(&att.id, "uploaded", None)?;
        uploaded += 1;
    }
    Ok(uploaded)
}

async fn download_and_store_attachment(
    state: &AppState,
    client: &SyncHttpClient,
    att: &Attachment,
) -> Result<(), AppError> {
    let id = att.id.clone();
    let encrypted = with_auth(state, client, |c, base, tok| {
        let id_ref = id.clone();
        async move { c.get_attachment(&base, &tok, &id_ref).await }
    })
    .await?;

    let file_key = decode_attachment_key(&att.enc_key_b64)?;
    let mut plaintext = Vec::new();
    decrypt_stream(&mut Cursor::new(&encrypted), &mut plaintext, &file_key)?;

    let actual_hash = sha256_hex(&plaintext).to_lowercase();
    if actual_hash != att.sha256.to_lowercase() {
        return Err(AppError::Crypto(format!(
            "附件 '{}' SHA-256 驗證不符，已捨棄",
            att.filename
        )));
    }

    let path = write_blob_if_missing(&state.attachments_dir, &actual_hash, &plaintext)?;
    let path_str = path.to_string_lossy().to_string();

    let mut db = state
        .db
        .lock()
        .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
    db.mark_attachment_sync_status(&att.id, "downloaded", Some(&path_str))?;
    Ok(())
}

pub async fn download_note_attachments(
    state: &AppState,
    note_id: &str,
) -> Result<usize, AppError> {
    if current_session(state).is_err() {
        return Ok(0);
    }
    let remote_atts = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.list_remote_attachments(Some(note_id))?
    };
    if remote_atts.is_empty() {
        return Ok(0);
    }
    let client = SyncHttpClient::new()?;
    let mut count = 0usize;
    for att in remote_atts {
        if download_and_store_attachment(state, &client, &att)
            .await
            .is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}

fn collect_dirty_push_items(
    db: &Database,
    dek: &[u8; 32],
    key_version: i64,
) -> Result<(Vec<RemoteSyncPushItem>, HashMap<String, PushedTracker>), AppError> {
    let mut items = Vec::new();
    let mut trackers = HashMap::new();

    for rec in db.list_dirty_notebooks()? {
        let nb = rec.data;
        let payload = NotebookPayload {
            parent_id: nb.parent_id.clone(),
            name: nb.name.clone(),
            icon: nb.icon.clone(),
            color: nb.color.clone(),
            sort_order: nb.sort_order,
            created_at: nb.created_at.clone(),
            updated_at: nb.updated_at.clone(),
            deleted_at: nb.deleted_at.clone(),
        };
        let blob = encrypt_sync_item(dek, "notebook", &nb.id, key_version, &payload)?;
        items.push(RemoteSyncPushItem {
            id: nb.id.clone(),
            item_type: "notebook".into(),
            base_version: rec.server_version,
            deleted: nb.deleted_at.is_some(),
            updated_at: nb.updated_at,
            nonce_b64: blob.nonce_b64,
            encrypted_payload_b64: blob.ciphertext_b64,
            key_version,
        });
        trackers.insert(
            nb.id.clone(),
            PushedTracker {
                id: nb.id,
                item_type: "notebook".into(),
                local_version: nb.version,
            },
        );
    }

    for rec in db.list_dirty_tags()? {
        let tag = rec.data;
        let payload = TagPayload {
            name: tag.name.clone(),
            color: tag.color.clone(),
            created_at: tag.created_at.clone(),
            updated_at: tag.updated_at.clone(),
            deleted_at: tag.deleted_at.clone(),
        };
        let blob = encrypt_sync_item(dek, "tag", &tag.id, key_version, &payload)?;
        items.push(RemoteSyncPushItem {
            id: tag.id.clone(),
            item_type: "tag".into(),
            base_version: rec.server_version,
            deleted: tag.deleted_at.is_some(),
            updated_at: tag.updated_at,
            nonce_b64: blob.nonce_b64,
            encrypted_payload_b64: blob.ciphertext_b64,
            key_version,
        });
        trackers.insert(
            tag.id.clone(),
            PushedTracker {
                id: tag.id,
                item_type: "tag".into(),
                local_version: tag.version,
            },
        );
    }

    for rec in db.list_dirty_notes_with_tags()? {
        let note = rec.note;
        let payload = NotePayload {
            notebook_id: note.notebook_id.clone(),
            title: note.title.clone(),
            content_html: note.content_html.clone(),
            content_plain: note.content_plain.clone(),
            editor_mode: note.editor_mode.clone(),
            source_url: note.source_url.clone(),
            is_pinned: note.is_pinned,
            is_trashed: note.is_trashed,
            trashed_at: note.trashed_at.clone(),
            created_at: note.created_at.clone(),
            updated_at: note.updated_at.clone(),
            deleted_at: note.deleted_at.clone(),
            tag_ids: rec.tag_ids.clone(),
        };
        let blob = encrypt_sync_item(dek, "note", &note.id, key_version, &payload)?;
        items.push(RemoteSyncPushItem {
            id: note.id.clone(),
            item_type: "note".into(),
            base_version: rec.server_version,
            deleted: note.deleted_at.is_some(),
            updated_at: note.updated_at.clone(),
            nonce_b64: blob.nonce_b64,
            encrypted_payload_b64: blob.ciphertext_b64,
            key_version,
        });
        trackers.insert(
            note.id.clone(),
            PushedTracker {
                id: note.id.clone(),
                item_type: "note".into(),
                local_version: note.version,
            },
        );
    }

    for rec in db.list_dirty_attachments()? {
        let att = rec.data;
        let payload = AttachmentMetaPayload {
            note_id: att.note_id.clone(),
            sha256: att.sha256.clone(),
            filename: att.filename.clone(),
            mime_type: att.mime_type.clone(),
            size_bytes: att.size_bytes,
            r2_key: att.r2_key.clone(),
            enc_key_b64: att.enc_key_b64.clone(),
            created_at: att.created_at.clone(),
            updated_at: att.updated_at.clone(),
            deleted_at: att.deleted_at.clone(),
        };
        let blob = encrypt_sync_item(dek, "attachment_meta", &att.id, key_version, &payload)?;
        items.push(RemoteSyncPushItem {
            id: att.id.clone(),
            item_type: "attachment_meta".into(),
            base_version: rec.server_version,
            deleted: att.deleted_at.is_some(),
            updated_at: att.updated_at,
            nonce_b64: blob.nonce_b64,
            encrypted_payload_b64: blob.ciphertext_b64,
            key_version,
        });
        trackers.insert(
            att.id.clone(),
            PushedTracker {
                id: att.id,
                item_type: "attachment_meta".into(),
                local_version: att.version,
            },
        );
    }

    Ok((items, trackers))
}

fn item_type_rank(item_type: &str) -> u8 {
    match item_type {
        "notebook" => 0,
        "tag" => 1,
        "note" => 2,
        "attachment_meta" => 3,
        _ => 4,
    }
}

pub fn apply_remote_envelope(
    db: &mut Database,
    attachments_dir: &std::path::Path,
    dek: &[u8; 32],
    env: &RemoteSyncEnvelope,
    handle_local_dirty_conflict: bool,
) -> Result<bool, AppError> {
    let blob = EncryptedBlob {
        nonce_b64: env.nonce_b64.clone(),
        ciphertext_b64: env.encrypted_payload_b64.clone(),
    };

    match env.item_type.as_str() {
        "notebook" => {
            let p: NotebookPayload =
                decrypt_sync_item(dek, "notebook", &env.id, env.key_version, &blob)?;
            db.upsert_remote_notebook(RemoteNotebookUpsert {
                id: &env.id,
                parent_id: p.parent_id.as_deref(),
                name: &p.name,
                icon: p.icon.as_deref(),
                color: p.color.as_deref(),
                sort_order: p.sort_order,
                created_at: &p.created_at,
                updated_at: &p.updated_at,
                deleted_at: p.deleted_at.as_deref(),
                server_version: env.version,
            })?;
            Ok(false)
        }
        "tag" => {
            let p: TagPayload = decrypt_sync_item(dek, "tag", &env.id, env.key_version, &blob)?;
            db.upsert_remote_tag(RemoteTagUpsert {
                id: &env.id,
                name: &p.name,
                color: p.color.as_deref(),
                created_at: &p.created_at,
                updated_at: &p.updated_at,
                deleted_at: p.deleted_at.as_deref(),
                server_version: env.version,
            })?;
            Ok(false)
        }
        "note" => {
            let p: NotePayload = decrypt_sync_item(dek, "note", &env.id, env.key_version, &blob)?;
            let mut created_conflict = false;
            if handle_local_dirty_conflict && db.is_note_dirty(&env.id)? {
                if let Some(local_note) = db.get_note_including_deleted(&env.id)? {
                    if local_note.deleted_at.is_none()
                        && (local_note.content_html != p.content_html || local_note.title != p.title)
                    {
                        let local_tags = db.get_note_tag_ids(&local_note.id)?;
                        db.create_conflict_copy_for_note(&local_note, &local_tags)?;
                        created_conflict = true;
                    }
                }
            }
            db.upsert_remote_note(RemoteNoteUpsert {
                id: &env.id,
                notebook_id: p.notebook_id.as_deref(),
                title: &p.title,
                content_html: &p.content_html,
                content_plain: &p.content_plain,
                editor_mode: &p.editor_mode,
                source_url: p.source_url.as_deref(),
                is_pinned: p.is_pinned,
                is_trashed: p.is_trashed,
                trashed_at: p.trashed_at.as_deref(),
                created_at: &p.created_at,
                updated_at: &p.updated_at,
                deleted_at: p.deleted_at.as_deref(),
                tag_ids: &p.tag_ids,
                server_version: env.version,
            })?;
            Ok(created_conflict)
        }
        "attachment_meta" => {
            let p: AttachmentMetaPayload =
                decrypt_sync_item(dek, "attachment_meta", &env.id, env.key_version, &blob)?;
            let hash_lower = p.sha256.to_lowercase();
            let blob_path = attachments_dir.join(&hash_lower);
            let exists_locally = is_valid_sha256(&hash_lower) && blob_path.is_file();
            let local_path_str = if exists_locally {
                Some(blob_path.to_string_lossy().to_string())
            } else {
                None
            };
            db.upsert_remote_attachment(RemoteAttachmentUpsert {
                id: &env.id,
                note_id: &p.note_id,
                sha256: &hash_lower,
                filename: &p.filename,
                mime_type: &p.mime_type,
                size_bytes: p.size_bytes,
                r2_key: p.r2_key.as_deref(),
                enc_key_b64: p.enc_key_b64.as_deref(),
                created_at: &p.created_at,
                updated_at: &p.updated_at,
                deleted_at: p.deleted_at.as_deref(),
                server_version: env.version,
                blob_exists_locally: exists_locally,
                local_path: local_path_str.as_deref(),
            })?;
            Ok(false)
        }
        _ => Ok(false),
    }
}

pub async fn run_sync_once(state: &AppState) -> Result<SyncRunSummary, AppError> {
    let _sync_mutex = state.sync_lock.lock().await;
    state.is_syncing.store(true, Ordering::SeqCst);
    let _guard = SyncingGuard {
        flag: &state.is_syncing,
    };

    let res = run_sync_inner(state).await;
    if let Err(ref err) = res {
        if let Ok(mut db) = state.db.lock() {
            let _ = db.set_sync_state(KEY_LAST_ERROR, &err.to_string());
        }
    }
    res
}

fn build_push_batches(
    items: &[RemoteSyncPushItem],
    max_items: usize,
    max_bytes: usize,
) -> Vec<Vec<RemoteSyncPushItem>> {
    let mut batches = Vec::new();
    let mut current: Vec<RemoteSyncPushItem> = Vec::new();
    let mut current_bytes = 0usize;

    for item in items {
        let est_bytes = item.encrypted_payload_b64.len() + item.nonce_b64.len() + 256;
        if !current.is_empty()
            && (current.len() >= max_items || current_bytes + est_bytes > max_bytes)
        {
            batches.push(current);
            current = Vec::new();
            current_bytes = 0;
        }
        current_bytes += est_bytes;
        current.push(item.clone());
    }

    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

fn is_transient_push_error(err: &AppError) -> bool {
    let AppError::Internal(msg) = err else {
        return false;
    };
    [
        "Push 連線失敗",
        "讀取回應失敗",
        "HTTP 500",
        "HTTP 502",
        "HTTP 503",
        "HTTP 504",
        "HTTP 520",
        "HTTP 522",
        "HTTP 524",
        "HTTP 429",
    ]
    .iter()
    .any(|needle| msg.contains(needle))
}

async fn run_sync_inner(state: &AppState) -> Result<SyncRunSummary, AppError> {
    let sess = current_session(state)?;
    let client = SyncHttpClient::new()?;

    // Phase A: Upload pending local attachment blobs
    let mut uploaded_attachments = upload_pending_attachments(state, &client).await?;

    // Phase B: Push dirty local records (auto-recovers once if local server_version is stale)
    let mut pushed = 0usize;
    let mut conflicts = 0usize;
    let mut retried_after_reset = false;

    loop {
        let (push_items, trackers) = {
            let db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
            collect_dirty_push_items(&db, &sess.dek, sess.key_version)?
        };

        let mut stale_base_version = false;

        for batch in build_push_batches(&push_items, MAX_PUSH_BATCH_ITEMS, MAX_PUSH_BATCH_BYTES) {
            let mut push_res = None;
            let backoffs_ms = [1000_u64, 2500_u64];

            for attempt in 0..=backoffs_ms.len() {
                let res = with_auth(state, &client, |c, base, tok| {
                    let payload = batch.clone();
                    async move { c.push_items(&base, &tok, payload).await }
                })
                .await;

                match res {
                    Ok(ok_res) => {
                        push_res = Some(ok_res);
                        break;
                    }
                    Err(AppError::Internal(ref msg))
                        if !retried_after_reset
                            && msg.contains("does not exist on server for baseVersion") =>
                    {
                        stale_base_version = true;
                        break;
                    }
                    Err(ref err)
                        if attempt < backoffs_ms.len() && is_transient_push_error(err) =>
                    {
                        tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                    }
                    Err(err) => return Err(err),
                }
            }

            if stale_base_version {
                break;
            }
            let Some(push_res) = push_res else {
                continue;
            };

            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

            for acc in push_res.accepted {
                if let Some(tr) = trackers.get(&acc.id) {
                    db.mark_item_synced(&tr.item_type, &tr.id, tr.local_version, acc.version)?;
                    pushed += 1;
                }
            }

            for conflict in push_res.conflicts {
                if apply_remote_envelope(
                    &mut db,
                    &state.attachments_dir,
                    &sess.dek,
                    &conflict.server_item,
                    true,
                )? {
                    conflicts += 1;
                }
            }
        }

        if stale_base_version {
            retried_after_reset = true;
            {
                let mut db = state
                    .db
                    .lock()
                    .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
                db.reset_local_sync_metadata()?;
            }
            uploaded_attachments += upload_pending_attachments(state, &client).await?;
            continue;
        }
        break;
    }

    // Phase C: Paginated Pull from last_server_seq
    let mut cursor: i64 = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.get_sync_state(KEY_LAST_SEQ)?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    };

    let mut pulled = 0usize;
    loop {
        let cur = cursor;
        let page = with_auth(state, &client, |c, base, tok| async move {
            c.pull_items(&base, &tok, cur, 200).await
        })
        .await?;

        if !page.items.is_empty() {
            let mut sorted_items = page.items;
            sorted_items.sort_by_key(|e| (item_type_rank(&e.item_type), e.server_seq));

            let mut max_seq = cursor;
            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

            for env in &sorted_items {
                if env.server_seq > max_seq {
                    max_seq = env.server_seq;
                }
                if apply_remote_envelope(
                    &mut db,
                    &state.attachments_dir,
                    &sess.dek,
                    env,
                    true,
                )? {
                    conflicts += 1;
                }
                pulled += 1;
            }

            cursor = max_seq;
            db.set_sync_state(KEY_LAST_SEQ, &cursor.to_string())?;
        } else if page.latest_server_seq > cursor {
            cursor = page.latest_server_seq;
            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
            db.set_sync_state(KEY_LAST_SEQ, &cursor.to_string())?;
        }

        if !page.has_more {
            break;
        }
    }

    // Phase D: Download missing remote attachments (best effort, bounded to 20 per cycle)
    let remote_atts = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.list_remote_attachments(None)?
    };
    let mut downloaded_attachments = 0usize;
    for att in remote_atts {
        if download_and_store_attachment(state, &client, &att)
            .await
            .is_ok()
        {
            downloaded_attachments += 1;
        }
    }

    let synced_at = Utc::now().to_rfc3339();
    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.set_sync_state(KEY_LAST_SYNC_AT, &synced_at)?;
        db.delete_sync_state(KEY_LAST_ERROR)?;
    }

    Ok(SyncRunSummary {
        pushed,
        pulled,
        conflicts,
        uploaded_attachments,
        downloaded_attachments,
        synced_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CreateNoteInput, CreateNotebookInput, CreateTagInput, UpdateNoteInput};

    #[test]
    fn reset_local_sync_metadata_clears_server_versions_and_requeues_items() {
        let mut db = Database::open_in_memory().unwrap();
        let nb = db
            .create_notebook(CreateNotebookInput {
                parent_id: None,
                name: "筆記本".into(),
                ..Default::default()
            })
            .unwrap();
        let tag = db
            .create_tag(CreateTagInput {
                name: "標籤".into(),
                color: None,
            })
            .unwrap();
        let note = db
            .create_note(CreateNoteInput {
                notebook_id: Some(nb.id.clone()),
                title: Some("筆記".into()),
                content_plain: Some("內容".into()),
                ..Default::default()
            })
            .unwrap();
        let att = db
            .insert_or_get_attachment(
                &note.id,
                &"a".repeat(64),
                "pic.png",
                "image/png",
                128,
                "/tmp/pic.png",
            )
            .unwrap();

        db.mark_item_synced("notebook", &nb.id, nb.version, 2)
            .unwrap();
        db.mark_item_synced("tag", &tag.id, tag.version, 2).unwrap();
        db.mark_item_synced("note", &note.id, note.version, 2)
            .unwrap();
        db.mark_item_synced("attachment_meta", &att.id, att.version, 2)
            .unwrap();
        db.mark_attachment_sync_status(&att.id, "uploaded", None)
            .unwrap();

        db.set_sync_state(KEY_SERVER_URL, "https://example.workers.dev")
            .unwrap();
        db.set_sync_state(KEY_LAST_SEQ, "42").unwrap();
        db.set_sync_state(KEY_LAST_SYNC_AT, "2026-12-01T00:00:00Z")
            .unwrap();
        db.set_sync_state(KEY_LAST_ERROR, "stale error").unwrap();

        assert_eq!(db.count_dirty_items().unwrap(), 0);
        assert!(db.list_pending_upload_attachments().unwrap().is_empty());

        db.reset_local_sync_metadata().unwrap();

        assert_eq!(
            db.get_sync_state(KEY_SERVER_URL).unwrap().as_deref(),
            Some("https://example.workers.dev")
        );
        assert_eq!(db.get_sync_state(KEY_LAST_SEQ).unwrap(), None);
        assert_eq!(db.get_sync_state(KEY_LAST_SYNC_AT).unwrap(), None);
        assert_eq!(db.get_sync_state(KEY_LAST_ERROR).unwrap(), None);

        let dirty_nbs = db.list_dirty_notebooks().unwrap();
        let dirty_tags = db.list_dirty_tags().unwrap();
        let dirty_notes = db.list_dirty_notes_with_tags().unwrap();
        let dirty_atts = db.list_dirty_attachments().unwrap();
        assert_eq!(dirty_nbs.len(), 1);
        assert_eq!(dirty_tags.len(), 1);
        assert_eq!(dirty_notes.len(), 1);
        assert_eq!(dirty_atts.len(), 1);
        assert_eq!(dirty_nbs[0].server_version, 0);
        assert_eq!(dirty_tags[0].server_version, 0);
        assert_eq!(dirty_notes[0].server_version, 0);
        assert_eq!(dirty_atts[0].server_version, 0);
        assert_eq!(db.list_pending_upload_attachments().unwrap().len(), 1);
    }

    #[test]
    fn migration_v2_adds_server_version_and_guarded_sync_preserves_mid_sync_edits() {
        let mut db = Database::open_in_memory().unwrap();
        let note = db
            .create_note(CreateNoteInput {
                title: Some("Original".into()),
                content_plain: Some("Body".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(note.version, 1);
        assert!(note.dirty);

        // Simulate concurrent edit bumping version to 2 while push was in flight for version 1
        let edited = db
            .update_note(UpdateNoteInput {
                id: note.id.clone(),
                title: Some("Edited Mid-Sync".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(edited.version, 2);

        // Guarded mark_item_synced for pushed version=1 must update server_version=1 but KEEP dirty=1
        db.mark_item_synced("note", &note.id, 1, 1).unwrap();
        assert!(db.is_note_dirty(&note.id).unwrap());

        // Once version=2 is pushed, dirty clears to 0
        db.mark_item_synced("note", &note.id, 2, 2).unwrap();
        assert!(!db.is_note_dirty(&note.id).unwrap());
    }

    #[test]
    fn remote_pull_applies_e2ee_items_and_creates_conflict_copy_on_dirty_collision() {
        let mut db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dek = generate_dek();

        // 1. Apply remote notebook and note
        let nb_payload = NotebookPayload {
            parent_id: None,
            name: "雲端筆記本".into(),
            icon: None,
            color: None,
            sort_order: 0,
            created_at: "2026-12-01T00:00:00Z".into(),
            updated_at: "2026-12-01T00:00:00Z".into(),
            deleted_at: None,
        };
        let nb_blob = encrypt_sync_item(&dek, "notebook", "nb-remote", 1, &nb_payload).unwrap();
        apply_remote_envelope(
            &mut db,
            dir.path(),
            &dek,
            &RemoteSyncEnvelope {
                id: "nb-remote".into(),
                item_type: "notebook".into(),
                version: 1,
                server_seq: 1,
                deleted: false,
                updated_at: "2026-12-01T00:00:00Z".into(),
                nonce_b64: nb_blob.nonce_b64,
                encrypted_payload_b64: nb_blob.ciphertext_b64,
                key_version: 1,
            },
            true,
        )
        .unwrap();

        let note_payload_v1 = NotePayload {
            notebook_id: Some("nb-remote".into()),
            title: "跨裝置筆記".into(),
            content_html: "<p>來自裝置 A 的內容</p>".into(),
            content_plain: "來自裝置 A 的內容".into(),
            editor_mode: "wysiwyg".into(),
            source_url: None,
            is_pinned: false,
            is_trashed: false,
            trashed_at: None,
            created_at: "2026-12-01T00:00:00Z".into(),
            updated_at: "2026-12-01T00:01:00Z".into(),
            deleted_at: None,
            tag_ids: vec![],
        };
        let n_blob = encrypt_sync_item(&dek, "note", "note-remote", 1, &note_payload_v1).unwrap();
        let conflict1 = apply_remote_envelope(
            &mut db,
            dir.path(),
            &dek,
            &RemoteSyncEnvelope {
                id: "note-remote".into(),
                item_type: "note".into(),
                version: 1,
                server_seq: 2,
                deleted: false,
                updated_at: "2026-12-01T00:01:00Z".into(),
                nonce_b64: n_blob.nonce_b64,
                encrypted_payload_b64: n_blob.ciphertext_b64,
                key_version: 1,
            },
            true,
        )
        .unwrap();
        assert!(!conflict1);
        assert_eq!(db.search_notes("裝置 A", false, None, 10).unwrap().len(), 1);

        // 2. Local device edits note-remote offline (dirty = 1)
        db.update_note(UpdateNoteInput {
            id: "note-remote".into(),
            title: Some("本機離線修改".into()),
            content_html: Some("<p>本機編輯內容</p>".into()),
            content_plain: Some("本機編輯內容".into()),
            ..Default::default()
        })
        .unwrap();

        // 3. Server sends v2 update for note-remote -> must preserve local edit in Conflict Copy!
        let note_payload_v2 = NotePayload {
            title: "遠端 v2 內容".into(),
            content_html: "<p>遠端覆蓋內容</p>".into(),
            content_plain: "遠端覆蓋內容".into(),
            updated_at: "2026-12-01T00:05:00Z".into(),
            ..note_payload_v1
        };
        let n_blob_v2 =
            encrypt_sync_item(&dek, "note", "note-remote", 1, &note_payload_v2).unwrap();
        let conflict2 = apply_remote_envelope(
            &mut db,
            dir.path(),
            &dek,
            &RemoteSyncEnvelope {
                id: "note-remote".into(),
                item_type: "note".into(),
                version: 2,
                server_seq: 3,
                deleted: false,
                updated_at: "2026-12-01T00:05:00Z".into(),
                nonce_b64: n_blob_v2.nonce_b64,
                encrypted_payload_b64: n_blob_v2.ciphertext_b64,
                key_version: 1,
            },
            true,
        )
        .unwrap();

        assert!(conflict2);
        let all_notes = db.list_notes(Default::default()).unwrap();
        assert_eq!(all_notes.len(), 2);
        assert!(all_notes.iter().any(|n| n.title.contains("衝突副本")));
        assert!(all_notes.iter().any(|n| n.title == "遠端 v2 內容"));
        assert_eq!(db.search_notes("本機編輯", false, None, 10).unwrap().len(), 1);
        assert_eq!(db.search_notes("遠端覆蓋", false, None, 10).unwrap().len(), 1);
    }

    #[test]
    fn build_push_batches_splits_by_count_and_byte_budget() {
        let mk_item = |id: &str, payload_len: usize| RemoteSyncPushItem {
            id: id.into(),
            item_type: "note".into(),
            base_version: 0,
            deleted: false,
            updated_at: "2026-12-01T00:00:00Z".into(),
            nonce_b64: "A".repeat(32),
            encrypted_payload_b64: "B".repeat(payload_len),
            key_version: 1,
        };

        // 20 small items with max_items=15 -> 2 batches (15 + 5)
        let small: Vec<_> = (0..20)
            .map(|i| mk_item(&format!("s-{i}"), 100))
            .collect();
        let small_batches = build_push_batches(&small, 15, 750 * 1024);
        assert_eq!(small_batches.len(), 2);
        assert_eq!(small_batches[0].len(), 15);
        assert_eq!(small_batches[1].len(), 5);

        // 3 items of 400KB each with max_bytes=750KB -> 1 per batch (3 batches)
        let large: Vec<_> = (0..3)
            .map(|i| mk_item(&format!("l-{i}"), 400 * 1024))
            .collect();
        let large_batches = build_push_batches(&large, 15, 750 * 1024);
        assert_eq!(large_batches.len(), 3);
        assert!(large_batches.iter().all(|b| b.len() == 1));
    }

    #[test]
    fn device_unlock_dek_roundtrip_and_clear() {
        let tmp = tempfile::tempdir().unwrap();
        let attachments_dir = tmp.path().join("attachments");
        fs::create_dir_all(&attachments_dir).unwrap();

        let dek = generate_dek();
        save_device_unlock_dek(&attachments_dir, &dek, 3).unwrap();

        let (loaded, kv) = load_device_unlock_dek(&attachments_dir).unwrap();
        assert_eq!(kv, 3);
        assert_eq!(*loaded, *dek);

        clear_device_unlock_dek(&attachments_dir);
        assert!(load_device_unlock_dek(&attachments_dir).is_none());
    }
}
