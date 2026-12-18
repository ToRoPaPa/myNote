pub mod client;
pub mod gdrive;
pub mod ocr;
pub mod payload;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use uuid::Uuid;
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
    Attachment, GoogleOAuthConfigStatus, GoogleOAuthConnectResult, RemoteVaultCheck,
    SyncProgressEvent, SyncRunSummary, SyncStatus, VaultSetupResult,
};
use client::{
    normalize_base_url, RemoteSyncEnvelope, RemoteSyncPushItem, RemoteVaultLoginReq,
    RemoteVaultSetupReq, SyncHttpClient, SyncHttpError,
};
use gdrive::{
    builtin_google_oauth_credentials, generate_oauth_state,
    generate_pkce_pair, scope_contains_drive_appdata, wait_for_oauth_callback, GoogleDeltaFile,
    GoogleDriveClient, GoogleDriveError, GoogleVaultFile, MISSING_DRIVE_SCOPE_MSG,
    RESUMABLE_UPLOAD_THRESHOLD,
};
use payload::{
    decrypt_secret_string, decrypt_sync_item, encrypt_secret_string, encrypt_sync_item,
    AttachmentMetaPayload, NotePayload, NotebookPayload, TagPayload,
};

const KEY_PROVIDER: &str = "sync.provider";
const KEY_ACCOUNT_EMAIL: &str = "sync.account_email";
const KEY_GOOGLE_CLIENT_ID: &str = "sync.google.client_id";
const KEY_GOOGLE_CLIENT_SECRET: &str = "sync.google.client_secret";
const KEY_GDRIVE_PAGE_TOKEN: &str = "sync.gdrive.page_token";
const KEY_GDRIVE_APPLIED_FILES: &str = "sync.gdrive.applied_files";
const KEY_DEVICE_ID: &str = "sync.device_id";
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
const MAX_GDRIVE_BATCH_ITEMS: usize = 50;
const MAX_GDRIVE_BATCH_BYTES: usize = 2 * 1024 * 1024;
const REFRESH_SECRET_AAD: &[u8] = b"mynote-refresh-token-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncProvider {
    Cloudflare,
    GoogleDrive,
}

impl SyncProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cloudflare => "cloudflare",
            Self::GoogleDrive => "google_drive",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "cloudflare" => Some(Self::Cloudflare),
            "google_drive" => Some(Self::GoogleDrive),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct PendingGoogleAuth {
    pub email: String,
    pub access_token: String,
    pub refresh_token: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub remote_vault: Option<GoogleVaultFile>,
}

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
    pub provider: SyncProvider,
    pub dek: Zeroizing<[u8; 32]>,
    pub key_version: i64,
    pub server_url: String,
    pub account_email: Option<String>,
    pub google_client_id: Option<String>,
    pub google_client_secret: Option<String>,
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

fn resolve_configured_provider(db: &Database) -> Result<Option<SyncProvider>, AppError> {
    if let Some(raw) = db.get_sync_state(KEY_PROVIDER)? {
        if let Some(p) = SyncProvider::from_str(&raw) {
            return Ok(Some(p));
        }
    }
    if db.get_sync_state(KEY_SERVER_URL)?.is_some() {
        return Ok(Some(SyncProvider::Cloudflare));
    }
    Ok(None)
}

fn resolve_google_oauth_credentials(
    db: &Database,
) -> Result<(Option<String>, Option<String>), AppError> {
    let custom_id = db
        .get_sync_state(KEY_GOOGLE_CLIENT_ID)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(cid) = custom_id {
        let custom_sec = db
            .get_sync_state(KEY_GOOGLE_CLIENT_SECRET)?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        return Ok((Some(cid), custom_sec));
    }
    let (builtin_id, builtin_sec) = builtin_google_oauth_credentials();
    Ok((
        builtin_id.map(str::to_string),
        builtin_sec.map(str::to_string),
    ))
}

fn read_sync_status_from_db(
    db: &Database,
    unlocked: bool,
    syncing: bool,
) -> Result<SyncStatus, AppError> {
    let provider = resolve_configured_provider(db)?;
    let server_url = db.get_sync_state(KEY_SERVER_URL)?;
    let account_email = db.get_sync_state(KEY_ACCOUNT_EMAIL)?;
    let last_sync_at = db.get_sync_state(KEY_LAST_SYNC_AT)?;
    let last_error = db.get_sync_state(KEY_LAST_ERROR)?;
    let auto_sync = db
        .get_sync_state(KEY_AUTO_SYNC)?
        .map(|v| v != "false")
        .unwrap_or(true);
    let remember_unlock = is_remember_unlock_enabled(db)?;
    let key_version = db
        .get_sync_state(KEY_VERSION)?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(1);
    let pending_count = db.count_dirty_items()?;

    Ok(SyncStatus {
        configured: provider.is_some(),
        unlocked,
        syncing,
        auto_sync,
        remember_unlock,
        provider: provider.map(|p| p.as_str().to_string()),
        account_email,
        server_url,
        last_sync_at,
        last_error,
        pending_count,
        key_version,
    })
}

pub fn read_sync_status(state: &AppState) -> Result<SyncStatus, AppError> {
    let unlocked = state
        .session
        .lock()
        .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?
        .is_some();
    let db = state
        .db
        .lock()
        .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
    read_sync_status_from_db(&db, unlocked, state.is_syncing.load(Ordering::SeqCst))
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
    provider: SyncProvider,
    server_url: Option<&str>,
    account_email: Option<&str>,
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

    db.set_sync_state(KEY_PROVIDER, provider.as_str())?;
    match server_url.filter(|s| !s.trim().is_empty()) {
        Some(url) => db.set_sync_state(KEY_SERVER_URL, url)?,
        None => db.delete_sync_state(KEY_SERVER_URL)?,
    }
    match account_email.filter(|s| !s.trim().is_empty()) {
        Some(email) => db.set_sync_state(KEY_ACCOUNT_EMAIL, email)?,
        None => db.delete_sync_state(KEY_ACCOUNT_EMAIL)?,
    }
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
        db.delete_sync_state(KEY_GDRIVE_PAGE_TOKEN)?;
        db.delete_sync_state(KEY_GDRIVE_APPLIED_FILES)?;
        persist_vault_config(
            &mut db,
            SyncProvider::Cloudflare,
            Some(&base_url),
            None,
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

    if let Ok(mut pending) = state.pending_google_auth.lock() {
        *pending = None;
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            provider: SyncProvider::Cloudflare,
            dek,
            key_version: auth_res.key_version,
            server_url: base_url,
            account_email: None,
            google_client_id: None,
            google_client_secret: None,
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
        let prev_provider = resolve_configured_provider(&db)?;
        let prev_server = db.get_sync_state(KEY_SERVER_URL)?;
        if prev_provider != Some(SyncProvider::Cloudflare)
            || prev_server.as_deref() != Some(base_url.as_str())
        {
            db.reset_local_sync_metadata()?;
        }
        db.delete_sync_state(KEY_GDRIVE_PAGE_TOKEN)?;
        db.delete_sync_state(KEY_GDRIVE_APPLIED_FILES)?;
        persist_vault_config(
            &mut db,
            SyncProvider::Cloudflare,
            Some(&base_url),
            None,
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

    if let Ok(mut pending) = state.pending_google_auth.lock() {
        *pending = None;
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            provider: SyncProvider::Cloudflare,
            dek,
            key_version: auth_res.key_version,
            server_url: base_url,
            account_email: None,
            google_client_id: None,
            google_client_secret: None,
            access_token: Some(auth_res.access_token),
            refresh_token: Some(auth_res.refresh_token),
        });
    }

    read_sync_status(state)
}

pub fn get_google_oauth_config(state: &AppState) -> Result<GoogleOAuthConfigStatus, AppError> {
    let db = state
        .db
        .lock()
        .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
    let (builtin_id, _) = builtin_google_oauth_credentials();
    let custom_client_id = db
        .get_sync_state(KEY_GOOGLE_CLIENT_ID)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_custom_client_secret = db
        .get_sync_state(KEY_GOOGLE_CLIENT_SECRET)?
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    Ok(GoogleOAuthConfigStatus {
        has_builtin_client: builtin_id.is_some(),
        custom_client_id,
        has_custom_client_secret,
    })
}

async fn request_google_tokens(
    app: &tauri::AppHandle,
    client: &GoogleDriveClient,
    client_id: &str,
    client_secret: Option<&str>,
    scopes: &str,
    login_hint: Option<&str>,
) -> Result<gdrive::GoogleTokenResponse, AppError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| AppError::Internal(format!("無法綁定本機 OAuth 回呼埠號: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AppError::Internal(format!("取得本機回呼埠號失敗: {e}")))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (verifier, challenge) = generate_pkce_pair();
    let oauth_state = generate_oauth_state();
    let auth_url = gdrive::google_auth_url_for_scopes(client_id, &redirect_uri, &challenge, &oauth_state, scopes, login_hint)?;

    #[allow(deprecated)]
    {
        use tauri_plugin_shell::ShellExt;
        app.shell()
            .open(&auth_url, None)
            .map_err(|e| AppError::Internal(format!("無法開啟系統瀏覽器進行 Google 登入: {e}")))?;
    }

    let code = wait_for_oauth_callback(listener, &oauth_state, Duration::from_secs(180)).await?;
    client.exchange_auth_code(client_id, client_secret, &code, &verifier, &redirect_uri).await
}

async fn fetch_drive_vault(
    client: &GoogleDriveClient,
    access_token: &str,
) -> Result<Option<GoogleVaultFile>, AppError> {
    let Some(file) = client.find_file_by_name(access_token, "vault.json").await.map_err(map_gdrive_err)? else {
        return Ok(None);
    };
    let raw = client.download_file_bytes(access_token, &file.id).await.map_err(map_gdrive_err)?;
    serde_json::from_slice(&raw).map(Some)
        .map_err(|e| AppError::Crypto(format!("Google Drive vault.json 格式錯誤: {e}")))
}

pub async fn reauthorize_google_drive(
    app: &tauri::AppHandle,
    state: &AppState,
) -> Result<(), AppError> {
    let _sync = state.sync_lock.lock().await;
    let sess = current_session(state)?;
    if sess.provider != SyncProvider::GoogleDrive {
        return Err(AppError::InvalidInput("請先連結 Google Drive".into()));
    }
    let client_id = sess.google_client_id.as_deref()
        .ok_or_else(|| AppError::InvalidInput("缺少原本的 Google OAuth Client ID".into()))?;
    let client = GoogleDriveClient::new()?;
    let hint = sess.account_email.as_deref().filter(|s| s.contains('@'));
    let tokens = request_google_tokens(
        app, &client, client_id, sess.google_client_secret.as_deref(), gdrive::GOOGLE_SCOPES, hint,
    ).await?;
    if tokens.scope.as_deref().is_some_and(|s| !scope_contains_drive_appdata(s)) {
        return Err(AppError::InvalidInput(MISSING_DRIVE_SCOPE_MSG.into()));
    }
    let email = client.fetch_user_email(&tokens.access_token).await;
    let vault = fetch_drive_vault(&client, &tokens.access_token).await?
        .ok_or_else(|| AppError::InvalidInput("找不到原本的保險庫，請使用原 Google 帳號重新登入".into()))?;
    replace_drive_tokens(state, &sess, email.as_deref(), &vault, tokens)
}

fn replace_drive_tokens(
    state: &AppState,
    sess: &VaultSession,
    email: Option<&str>,
    vault: &GoogleVaultFile,
    tokens: gdrive::GoogleTokenResponse,
) -> Result<(), AppError> {
    if let Some(expected) = sess.account_email.as_deref().filter(|s| s.contains('@')) {
        if !email.is_some_and(|e| expected.eq_ignore_ascii_case(e)) {
            return Err(AppError::InvalidInput("無法確認原 Google 帳號，請使用原帳號重新登入".into()));
        }
    }
    let refresh = tokens.refresh_token.filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::InvalidInput("Google 未提供離線授權，請重新登入並允許存取".into()))?;
    let encrypted = encrypt_secret_string(&sess.dek, REFRESH_SECRET_AAD, &refresh)?;

    // The browser may return after a lock, disconnect or vault change.
    let mut guard = state.session.lock()
        .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
    let current = guard.as_mut().filter(|s| {
        s.provider == SyncProvider::GoogleDrive && s.account_email == sess.account_email
            && s.dek == sess.dek && s.key_version == sess.key_version
            && s.google_client_id == sess.google_client_id
    }).ok_or_else(|| AppError::InvalidInput("同步已上鎖或帳號已變更，請重新操作".into()))?;
    let mut db = crate::commands::lock_db(state)?;
    let wrapped = db.get_sync_state(KEY_WRAPPED_DEK)?
        .and_then(|json| serde_json::from_str::<WrappedKey>(&json).ok());
    if wrapped.as_ref() != Some(&vault.wrapped_dek) || vault.key_version != sess.key_version {
        return Err(AppError::InvalidInput("雲端保險庫與本機不符，已保留原有同步設定".into()));
    }
    db.set_sync_state(KEY_REFRESH_ENC, &encrypted)?;
    current.refresh_token = Some(refresh);
    current.access_token = Some(tokens.access_token);
    Ok(())
}

pub async fn google_oauth_connect(
    app: &tauri::AppHandle,
    state: &AppState,
    custom_client_id: Option<String>,
    custom_client_secret: Option<String>,
) -> Result<GoogleOAuthConnectResult, AppError> {
    let (client_id, client_secret) = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

        if let Some(ref raw_id) = custom_client_id {
            let trimmed_id = raw_id.trim();
            if trimmed_id.is_empty() {
                db.delete_sync_state(KEY_GOOGLE_CLIENT_ID)?;
                db.delete_sync_state(KEY_GOOGLE_CLIENT_SECRET)?;
            } else {
                db.set_sync_state(KEY_GOOGLE_CLIENT_ID, trimmed_id)?;
                if let Some(ref raw_sec) = custom_client_secret {
                    let trimmed_sec = raw_sec.trim();
                    if !trimmed_sec.is_empty() {
                        db.set_sync_state(KEY_GOOGLE_CLIENT_SECRET, trimmed_sec)?;
                    }
                }
            }
        }

        let (cid_opt, csec_opt) = resolve_google_oauth_credentials(&db)?;
        let cid = cid_opt.ok_or_else(|| {
            AppError::InvalidInput(
                "尚未設定 Google OAuth Client ID，請於下方「進階設定」貼上桌面應用程式 Client ID（與 Secret）"
                    .into(),
            )
        })?;
        (cid, csec_opt)
    };

    let gclient = GoogleDriveClient::new()?;
    let tokens = request_google_tokens(app, &gclient, &client_id, client_secret.as_deref(), gdrive::GOOGLE_SCOPES, None).await?;

    if let Some(ref granted) = tokens.scope {
        if !scope_contains_drive_appdata(granted) {
            return Err(AppError::InvalidInput(MISSING_DRIVE_SCOPE_MSG.into()));
        }
    }

    let refresh_token = tokens.refresh_token.ok_or_else(|| {
        AppError::InvalidInput(
            "Google 未回傳 Refresh Token，請先至 Google 帳號權限撤銷存取權後再重新登入".into(),
        )
    })?;

    let email = gclient
        .fetch_user_email(&tokens.access_token)
        .await
        .unwrap_or_else(|| "Google 帳號".to_string());

    let remote_vault = fetch_drive_vault(&gclient, &tokens.access_token).await?;
    let vault_initialized = remote_vault.is_some();
    let key_version = remote_vault.as_ref().map(|v| v.key_version);

    {
        let mut guard = state
            .pending_google_auth
            .lock()
            .map_err(|_| AppError::Internal("Pending Google auth mutex poisoned".into()))?;
        *guard = Some(PendingGoogleAuth {
            email: email.clone(),
            access_token: tokens.access_token,
            refresh_token,
            client_id,
            client_secret,
            remote_vault,
        });
    }

    Ok(GoogleOAuthConnectResult {
        email,
        vault_initialized,
        key_version,
    })
}

pub async fn setup_google_drive_vault(
    state: &AppState,
    master_password: &str,
) -> Result<VaultSetupResult, AppError> {
    if master_password.chars().count() < 8 {
        return Err(AppError::InvalidInput("主密碼長度至少需 8 個字元".into()));
    }

    let pending = state
        .pending_google_auth
        .lock()
        .map_err(|_| AppError::Internal("Pending Google auth mutex poisoned".into()))?
        .clone()
        .ok_or_else(|| AppError::InvalidInput("請先點擊「使用 Google 帳號登入」完成授權".into()))?;

    if pending.remote_vault.is_some() {
        return Err(AppError::InvalidInput(
            "此 Google 帳號的雲端硬碟已存在加密保險庫，請直接輸入主密碼解鎖登入".into(),
        ));
    }

    let salt = generate_salt();
    let salt_b64 = B64.encode(salt);
    let kdf = KdfParams::default();
    let derived = derive_master_keys(master_password, &salt, &kdf)?;
    let dek = generate_dek();
    let wrapped_dek = wrap_dek(&dek, &derived.kek)?;
    let (recovery_key, rk_bytes) = generate_recovery_key();
    let recovery_wrapped = wrap_dek_with_recovery(&dek, &rk_bytes)?;
    let key_version = 1_i64;

    let vault_file = GoogleVaultFile {
        format_version: 1,
        salt_b64: salt_b64.clone(),
        kdf_params: kdf.clone(),
        wrapped_dek: wrapped_dek.clone(),
        recovery_wrapped_dek: Some(recovery_wrapped),
        key_version,
        created_at: Utc::now().to_rfc3339(),
    };
    let vault_json = serde_json::to_vec(&vault_file)
        .map_err(|e| AppError::Internal(format!("序列化 Google vault.json 失敗: {e}")))?;

    let gclient = GoogleDriveClient::new()?;
    gclient
        .upload_app_data_file(
            &pending.access_token,
            "vault.json",
            "application/json",
            &vault_json,
        )
        .await
        .map_err(|e| match e {
            GoogleDriveError::Unauthorized(m) => AppError::InvalidInput(m),
            GoogleDriveError::PageTokenExpired => {
                AppError::Internal("Google Drive 游標意外過期".into())
            }
            GoogleDriveError::Other(err) => err,
        })?;

    let remember = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.reset_local_sync_metadata()?;
        db.delete_sync_state(KEY_GDRIVE_PAGE_TOKEN)?;
        db.delete_sync_state(KEY_GDRIVE_APPLIED_FILES)?;
        persist_vault_config(
            &mut db,
            SyncProvider::GoogleDrive,
            None,
            Some(&pending.email),
            &salt_b64,
            &kdf,
            &wrapped_dek,
            key_version,
            &dek,
            &pending.refresh_token,
        )?;
        is_remember_unlock_enabled(&db)?
    };

    if remember {
        let _ = save_device_unlock_dek(&state.attachments_dir, &dek, key_version);
    }

    if let Ok(mut guard) = state.pending_google_auth.lock() {
        *guard = None;
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            provider: SyncProvider::GoogleDrive,
            dek,
            key_version,
            server_url: String::new(),
            account_email: Some(pending.email),
            google_client_id: Some(pending.client_id),
            google_client_secret: pending.client_secret,
            access_token: Some(pending.access_token),
            refresh_token: Some(pending.refresh_token),
        });
    }

    let status = read_sync_status(state)?;
    Ok(VaultSetupResult {
        recovery_key,
        status,
    })
}

pub async fn login_google_drive_vault(
    state: &AppState,
    master_password: &str,
) -> Result<SyncStatus, AppError> {
    if master_password.is_empty() {
        return Err(AppError::InvalidInput("請輸入主密碼".into()));
    }

    let pending = state
        .pending_google_auth
        .lock()
        .map_err(|_| AppError::Internal("Pending Google auth mutex poisoned".into()))?
        .clone()
        .ok_or_else(|| AppError::InvalidInput("請先點擊「使用 Google 帳號登入」完成授權".into()))?;

    let vault = pending.remote_vault.ok_or_else(|| {
        AppError::InvalidInput("此 Google 帳號尚未建立保險庫，請設定新主密碼初始化".into())
    })?;

    let salt_vec = B64
        .decode(&vault.salt_b64)
        .map_err(|_| AppError::Crypto("Google Drive Salt 格式錯誤".into()))?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| AppError::Crypto("Google Drive Salt 長度無效".into()))?;

    let derived = derive_master_keys(master_password, &salt, &vault.kdf_params)?;
    let dek = unwrap_dek(&vault.wrapped_dek, &derived.kek)
        .map_err(|_| AppError::InvalidInput("主密碼錯誤，無法解鎖 Google Drive 保險庫".into()))?;

    let remember = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let prev_provider = resolve_configured_provider(&db)?;
        let prev_email = db.get_sync_state(KEY_ACCOUNT_EMAIL)?;
        if prev_provider != Some(SyncProvider::GoogleDrive)
            || prev_email.as_deref() != Some(pending.email.as_str())
        {
            db.reset_local_sync_metadata()?;
            db.delete_sync_state(KEY_GDRIVE_PAGE_TOKEN)?;
            db.delete_sync_state(KEY_GDRIVE_APPLIED_FILES)?;
        }
        persist_vault_config(
            &mut db,
            SyncProvider::GoogleDrive,
            None,
            Some(&pending.email),
            &vault.salt_b64,
            &vault.kdf_params,
            &vault.wrapped_dek,
            vault.key_version,
            &dek,
            &pending.refresh_token,
        )?;
        is_remember_unlock_enabled(&db)?
    };

    if remember {
        let _ = save_device_unlock_dek(&state.attachments_dir, &dek, vault.key_version);
    }

    if let Ok(mut guard) = state.pending_google_auth.lock() {
        *guard = None;
    }

    {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        *guard = Some(VaultSession {
            provider: SyncProvider::GoogleDrive,
            dek,
            key_version: vault.key_version,
            server_url: String::new(),
            account_email: Some(pending.email),
            google_client_id: Some(pending.client_id),
            google_client_secret: pending.client_secret,
            access_token: Some(pending.access_token),
            refresh_token: Some(pending.refresh_token),
        });
    }

    read_sync_status(state)
}

pub fn unlock_local_vault(state: &AppState, master_password: &str) -> Result<SyncStatus, AppError> {
    if master_password.is_empty() {
        return Err(AppError::InvalidInput("請輸入主密碼".into()));
    }

    let (
        provider,
        server_url,
        account_email,
        google_client_id,
        google_client_secret,
        salt_b64,
        kdf,
        wrapped_json,
        key_version,
        enc_refresh,
        remember,
    ) = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let provider = resolve_configured_provider(&db)?
            .ok_or_else(|| AppError::InvalidInput("尚未設定雲端同步（Google Drive 或 Cloudflare）".into()))?;
        let server_url = db.get_sync_state(KEY_SERVER_URL)?.unwrap_or_default();
        let account_email = db.get_sync_state(KEY_ACCOUNT_EMAIL)?;
        let (google_client_id, google_client_secret) = if provider == SyncProvider::GoogleDrive {
            resolve_google_oauth_credentials(&db)?
        } else {
            (None, None)
        };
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
            provider,
            server_url,
            account_email,
            google_client_id,
            google_client_secret,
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
            provider,
            dek,
            key_version,
            server_url,
            account_email,
            google_client_id,
            google_client_secret,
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
    if let Ok(mut pending) = state.pending_google_auth.lock() {
        *pending = None;
    }
    let session = {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?;
        guard.take()
    };

    if let Some(sess) = session {
        match sess.provider {
            SyncProvider::Cloudflare => {
                if let Some(ref rt) = sess.refresh_token {
                    if let Ok(client) = SyncHttpClient::new() {
                        client.logout_vault(&sess.server_url, rt).await;
                    }
                }
            }
            SyncProvider::GoogleDrive => {
                if let Ok(gclient) = GoogleDriveClient::new() {
                    if let Some(ref tok) = sess.refresh_token.or(sess.access_token) {
                        gclient.revoke_token(tok).await;
                    }
                }
            }
        }
    }

    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        for k in [
            ocr::KEY_OCR_REFRESH,
            KEY_PROVIDER,
            KEY_ACCOUNT_EMAIL,
            KEY_GDRIVE_PAGE_TOKEN,
            KEY_GDRIVE_APPLIED_FILES,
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
    let Ok((
        provider,
        server_url,
        account_email,
        google_client_id,
        google_client_secret,
        enc_refresh,
        key_version,
        auto_sync,
        remember,
    )) = (|| {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let remember = is_remember_unlock_enabled(&db)?;
        let provider = resolve_configured_provider(&db)?;
        let server_url = db.get_sync_state(KEY_SERVER_URL)?.unwrap_or_default();
        let account_email = db.get_sync_state(KEY_ACCOUNT_EMAIL)?;
        let (google_client_id, google_client_secret) =
            if provider == Some(SyncProvider::GoogleDrive) {
                resolve_google_oauth_credentials(&db)?
            } else {
                (None, None)
            };
        let enc_refresh = db.get_sync_state(KEY_REFRESH_ENC)?;
        let key_version = db
            .get_sync_state(KEY_VERSION)?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(1);
        let auto_sync = db
            .get_sync_state(KEY_AUTO_SYNC)?
            .map(|v| v != "false")
            .unwrap_or(true);
        Ok::<_, AppError>((
            provider,
            server_url,
            account_email,
            google_client_id,
            google_client_secret,
            enc_refresh,
            key_version,
            auto_sync,
            remember,
        ))
    })() else {
        return false;
    };

    let (Some(provider), true) = (provider, remember) else {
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
            provider,
            dek,
            key_version: effective_kv,
            server_url,
            account_email,
            google_client_id,
            google_client_secret,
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
    let Ok(sess) = current_session(state) else {
        return Ok(0);
    };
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
    let mut count = 0usize;
    match sess.provider {
        SyncProvider::Cloudflare => {
            let client = SyncHttpClient::new()?;
            for att in remote_atts {
                if download_and_store_attachment(state, &client, &att)
                    .await
                    .is_ok()
                {
                    count += 1;
                }
            }
        }
        SyncProvider::GoogleDrive => {
            let gclient = GoogleDriveClient::new()?;
            for att in remote_atts {
                if download_and_store_gdrive_attachment(state, &gclient, &att, None)
                    .await
                    .is_ok()
                {
                    count += 1;
                }
            }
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

pub type SyncProgressCallback = Arc<dyn Fn(SyncProgressEvent) + Send + Sync>;

fn map_range_percent(start: u8, end: u8, completed: usize, total: usize) -> u8 {
    if total == 0 {
        return end;
    }
    let span = end.saturating_sub(start) as f64;
    let ratio = (completed.min(total) as f64) / (total as f64);
    let val = (start as f64) + span * ratio;
    val.round().clamp(start as f64, end as f64) as u8
}

fn emit_progress(
    cb: &Option<SyncProgressCallback>,
    phase: &str,
    completed: usize,
    total: usize,
    percent: u8,
    detail: Option<String>,
) {
    if let Some(ref f) = cb {
        f(SyncProgressEvent {
            phase: phase.to_string(),
            completed,
            total,
            percent: percent.min(100),
            detail,
        });
    }
}

pub async fn run_sync_once(state: &AppState) -> Result<SyncRunSummary, AppError> {
    run_sync_once_internal(state, None, false).await
}

pub async fn run_sync_once_with_progress(
    state: &AppState,
    on_progress: Option<SyncProgressCallback>,
) -> Result<SyncRunSummary, AppError> {
    run_sync_once_internal(state, on_progress, true).await
}

pub async fn run_background_sync_once(
    state: &AppState,
    on_progress: Option<SyncProgressCallback>,
) -> Result<SyncRunSummary, AppError> {
    run_sync_once_internal(state, on_progress, false).await
}

async fn run_sync_once_internal(
    state: &AppState,
    on_progress: Option<SyncProgressCallback>,
    emit_idle_progress: bool,
) -> Result<SyncRunSummary, AppError> {
    let _sync_mutex = state.sync_lock.lock().await;
    state.is_syncing.store(true, Ordering::SeqCst);
    let _guard = SyncingGuard {
        flag: &state.is_syncing,
    };

    let res = run_sync_inner(state, &on_progress, emit_idle_progress).await;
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

async fn refresh_google_session_token(
    state: &AppState,
    client: &GoogleDriveClient,
    sess: &VaultSession,
) -> Result<String, AppError> {
    let rt = sess
        .refresh_token
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("Google 登入工作階段已失效，請重新授權登入".into()))?;
    let client_id = sess
        .google_client_id
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("缺少 Google OAuth Client ID，請重新登入設定".into()))?;

    let refreshed = client
        .refresh_access_token(client_id, sess.google_client_secret.as_deref(), rt)
        .await
        .map_err(|e| match e {
            GoogleDriveError::Unauthorized(msg) => AppError::InvalidInput(msg),
            GoogleDriveError::PageTokenExpired => {
                AppError::Internal("Google Drive 游標意外過期".into())
            }
            GoogleDriveError::Other(err) => err,
        })?;

    if let Some(ref new_rt) = refreshed.refresh_token {
        let enc_refresh = encrypt_secret_string(&sess.dek, REFRESH_SECRET_AAD, new_rt)?;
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
            if let Some(new_rt) = refreshed.refresh_token {
                current.refresh_token = Some(new_rt);
            }
        }
    }

    Ok(refreshed.access_token)
}

async fn with_google_auth<'a, T, F, Fut>(
    state: &'a AppState,
    client: &'a GoogleDriveClient,
    op: F,
) -> Result<T, GoogleDriveError>
where
    F: Fn(&'a GoogleDriveClient, String) -> Fut,
    Fut: Future<Output = Result<T, GoogleDriveError>>,
{
    let sess = current_session(state).map_err(GoogleDriveError::Other)?;
    let token = match sess.access_token {
        Some(ref t) => t.clone(),
        None => refresh_google_session_token(state, client, &sess)
            .await
            .map_err(GoogleDriveError::Other)?,
    };

    match op(client, token).await {
        Ok(v) => Ok(v),
        Err(GoogleDriveError::Unauthorized(_)) => {
            let fresh_token = refresh_google_session_token(state, client, &sess)
                .await
                .map_err(GoogleDriveError::Other)?;
            op(client, fresh_token).await
        }
        Err(other) => Err(other),
    }
}

fn map_gdrive_err(err: GoogleDriveError) -> AppError {
    match err {
        GoogleDriveError::Unauthorized(msg) => AppError::InvalidInput(msg),
        GoogleDriveError::PageTokenExpired => {
            AppError::Internal("Google Drive 變更游標已過期".into())
        }
        GoogleDriveError::Other(e) => e,
    }
}

fn load_applied_gdrive_files(db: &Database) -> Result<HashSet<String>, AppError> {
    let Some(raw) = db.get_sync_state(KEY_GDRIVE_APPLIED_FILES)? else {
        return Ok(HashSet::new());
    };
    let list: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(list.into_iter().collect())
}

fn save_applied_gdrive_files(
    db: &mut Database,
    files: &HashSet<String>,
) -> Result<(), AppError> {
    let mut vec: Vec<&String> = files.iter().collect();
    vec.sort();
    let json = serde_json::to_string(&vec)
        .map_err(|e| AppError::Internal(format!("Serialize applied files failed: {e}")))?;
    db.set_sync_state(KEY_GDRIVE_APPLIED_FILES, &json)?;
    Ok(())
}

fn get_or_create_device_id(db: &mut Database) -> Result<String, AppError> {
    if let Some(existing) = db
        .get_sync_state(KEY_DEVICE_ID)?
        .filter(|s| !s.trim().is_empty())
    {
        return Ok(existing);
    }
    let id = Uuid::now_v7().simple().to_string();
    db.set_sync_state(KEY_DEVICE_ID, &id)?;
    Ok(id)
}

async fn current_google_access_token(
    state: &AppState,
    client: &GoogleDriveClient,
) -> Result<String, AppError> {
    let sess = current_session(state)?;
    match sess.access_token {
        Some(ref t) => Ok(t.clone()),
        None => refresh_google_session_token(state, client, &sess).await,
    }
}

async fn upload_pending_gdrive_attachments(
    state: &AppState,
    client: &GoogleDriveClient,
    existing_atts: &mut HashMap<String, String>,
    fetched_index: &mut bool,
    on_progress: &Option<SyncProgressCallback>,
) -> Result<usize, AppError> {
    let pending = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.list_pending_upload_attachments()?
    };

    if pending.is_empty() {
        return Ok(0);
    }

    let total = pending.len();
    emit_progress(
        on_progress,
        "uploading_attachments",
        0,
        total,
        15,
        Some("檢查雲端現有附件索引…".into()),
    );

    if !*fetched_index {
        *existing_atts = with_google_auth(state, client, |c, tok| async move {
            c.list_attachment_files(&tok).await
        })
        .await
        .map_err(map_gdrive_err)?;
        *fetched_index = true;
    }

    let mut uploaded = 0usize;
    let mut completed = 0usize;
    let mut small_atts: Vec<Attachment> = Vec::new();
    let mut large_atts: Vec<Attachment> = Vec::new();

    for att in pending {
        let filename = format!("att_{}.mn01", att.id);
        if existing_atts.contains_key(&filename) {
            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
            db.mark_attachment_sync_status(&att.id, "uploaded", None)?;
            uploaded += 1;
            completed += 1;
            emit_progress(
                on_progress,
                "uploading_attachments",
                completed,
                total,
                map_range_percent(15, 60, completed, total),
                Some(att.filename),
            );
            continue;
        }
        if att.size_bytes >= 0 && (att.size_bytes as usize) < RESUMABLE_UPLOAD_THRESHOLD {
            small_atts.push(att);
        } else {
            large_atts.push(att);
        }
    }

    // Upload small attachments in mini-batches of up to 3 concurrently
    for chunk in small_atts.chunks(3) {
        let tok = current_google_access_token(state, client).await?;
        let mut join_set = tokio::task::JoinSet::new();

        for att in chunk.iter().cloned() {
            let c = client.clone();
            let t = tok.clone();
            let dir = state.attachments_dir.clone();
            join_set.spawn(async move {
                let filename = format!("att_{}.mn01", att.id);
                let plaintext = match read_blob(&dir, &att.sha256) {
                    Ok(b) => b,
                    Err(e) => return (att, filename, Vec::new(), Err(GoogleDriveError::Other(e))),
                };
                let file_key = match decode_attachment_key(&att.enc_key_b64) {
                    Ok(k) => k,
                    Err(e) => return (att, filename, Vec::new(), Err(GoogleDriveError::Other(e))),
                };
                let mut encrypted = Vec::new();
                if let Err(e) = encrypt_stream(&mut Cursor::new(&plaintext), &mut encrypted, &file_key)
                {
                    return (att, filename, Vec::new(), Err(GoogleDriveError::Other(e)));
                }
                let res = c
                    .upload_app_data_file(&t, &filename, "application/octet-stream", &encrypted)
                    .await;
                (att, filename, encrypted, res)
            });
        }

        while let Some(joined) = join_set.join_next().await {
            let (att, filename, encrypted, res) = joined
                .map_err(|e| AppError::Internal(format!("附件併發上傳工作異常終止: {e}")))?;
            let uploaded_ref = match res {
                Ok(r) => r,
                Err(GoogleDriveError::Unauthorized(_)) => {
                    let fname_retry = filename.clone();
                    let payload_retry = encrypted;
                    with_google_auth(state, client, |c, fresh_tok| {
                        let name = fname_retry.clone();
                        let payload = payload_retry.clone();
                        async move {
                            c.upload_app_data_file(
                                &fresh_tok,
                                &name,
                                "application/octet-stream",
                                &payload,
                            )
                            .await
                        }
                    })
                    .await
                    .map_err(map_gdrive_err)?
                }
                Err(other) => return Err(map_gdrive_err(other)),
            };

            {
                let mut db = state
                    .db
                    .lock()
                    .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
                db.mark_attachment_sync_status(&att.id, "uploaded", None)?;
            }
            existing_atts.insert(filename, uploaded_ref.id);
            uploaded += 1;
            completed += 1;
            emit_progress(
                on_progress,
                "uploading_attachments",
                completed,
                total,
                map_range_percent(15, 60, completed, total),
                Some(att.filename),
            );
        }
    }

    // Upload large attachments sequentially using resumable upload
    for att in large_atts {
        let filename = format!("att_{}.mn01", att.id);
        let plaintext = read_blob(&state.attachments_dir, &att.sha256)?;
        let file_key = decode_attachment_key(&att.enc_key_b64)?;
        let mut encrypted = Vec::new();
        encrypt_stream(&mut Cursor::new(&plaintext), &mut encrypted, &file_key)?;

        let uploaded_ref = with_google_auth(state, client, |c, tok| {
            let name = filename.clone();
            let payload = encrypted.clone();
            async move {
                c.upload_app_data_file(&tok, &name, "application/octet-stream", &payload)
                    .await
            }
        })
        .await
        .map_err(map_gdrive_err)?;

        {
            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
            db.mark_attachment_sync_status(&att.id, "uploaded", None)?;
        }
        existing_atts.insert(filename, uploaded_ref.id);
        uploaded += 1;
        completed += 1;
        emit_progress(
            on_progress,
            "uploading_attachments",
            completed,
            total,
            map_range_percent(15, 60, completed, total),
            Some(att.filename),
        );
    }

    Ok(uploaded)
}

async fn download_and_store_gdrive_attachment(
    state: &AppState,
    client: &GoogleDriveClient,
    att: &Attachment,
    known_file_id: Option<String>,
) -> Result<(), AppError> {
    let filename = format!("att_{}.mn01", att.id);
    let fid = match known_file_id {
        Some(id) => id,
        None => with_google_auth(state, client, |c, tok| {
            let name = filename.clone();
            async move { c.find_file_by_name(&tok, &name).await }
        })
        .await
        .map_err(map_gdrive_err)?
        .ok_or_else(|| AppError::NotFound(format!("Google Drive 找不到加密附件 {filename}")))?
        .id,
    };

    let encrypted = with_google_auth(state, client, |c, tok| {
        let id_ref = fid.clone();
        async move { c.download_file_bytes(&tok, &id_ref).await }
    })
    .await
    .map_err(map_gdrive_err)?;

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

async fn run_google_drive_sync(
    state: &AppState,
    sess: &VaultSession,
    on_progress: &Option<SyncProgressCallback>,
    emit_idle_progress: bool,
) -> Result<SyncRunSummary, AppError> {
    let client = GoogleDriveClient::new()?;
    if emit_idle_progress {
        emit_progress(
            on_progress,
            "pulling",
            0,
            0,
            2,
            Some("檢查雲端變更中…".into()),
        );
    }

    // Phase A: Pull unseen remote delta files (using Drive changes cursor, fallback to full listing)
    let (existing_page_token, mut applied_files) = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        (
            db.get_sync_state(KEY_GDRIVE_PAGE_TOKEN)?,
            load_applied_gdrive_files(&db)?,
        )
    };

    let (delta_files, next_page_token) = if let Some(pt) = existing_page_token {
        let pt_clone = pt.clone();
        match with_google_auth(state, &client, |c, tok| {
            let cursor = pt_clone.clone();
            async move { c.list_delta_changes(&tok, &cursor).await }
        })
        .await
        {
            Ok(batch) => (batch.files, batch.new_start_page_token),
            Err(GoogleDriveError::PageTokenExpired) => {
                let start_tok =
                    with_google_auth(state, &client, |c, tok| async move {
                        c.get_start_page_token(&tok).await
                    })
                    .await
                    .map_err(map_gdrive_err)?;
                let files =
                    with_google_auth(state, &client, |c, tok| async move {
                        c.list_delta_files(&tok).await
                    })
                    .await
                    .map_err(map_gdrive_err)?;
                (files, start_tok)
            }
            Err(err) => return Err(map_gdrive_err(err)),
        }
    } else {
        let start_tok = with_google_auth(state, &client, |c, tok| async move {
            c.get_start_page_token(&tok).await
        })
        .await
        .map_err(map_gdrive_err)?;
        let files = with_google_auth(state, &client, |c, tok| async move {
            c.list_delta_files(&tok).await
        })
        .await
        .map_err(map_gdrive_err)?;
        (files, start_tok)
    };

    let unseen_deltas: Vec<_> = delta_files
        .into_iter()
        .filter(|f| !applied_files.contains(&f.id))
        .collect();
    let total_unseen = unseen_deltas.len();

    let mut pulled = 0usize;
    let mut conflicts = 0usize;

    for (idx, f) in unseen_deltas.into_iter().enumerate() {
        let fid = f.id.clone();
        let bytes = with_google_auth(state, &client, |c, tok| {
            let id_ref = fid.clone();
            async move { c.download_file_bytes(&tok, &id_ref).await }
        })
        .await
        .map_err(map_gdrive_err)?;

        let mut delta: GoogleDeltaFile = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::Crypto(format!("解析 Google Drive 同步檔 {} 失敗: {e}", f.name)))?;
        delta.items.sort_by_key(|e| item_type_rank(&e.item_type));

        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        for env in &delta.items {
            if apply_remote_envelope(&mut db, &state.attachments_dir, &sess.dek, env, true)? {
                conflicts += 1;
            }
            pulled += 1;
        }
        applied_files.insert(f.id);
        save_applied_gdrive_files(&mut db, &applied_files)?;
        emit_progress(
            on_progress,
            "pulling",
            idx + 1,
            total_unseen,
            map_range_percent(2, 15, idx + 1, total_unseen),
            Some(format!("已拉取 {} 筆遠端變更", pulled)),
        );
    }

    {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.set_sync_state(KEY_GDRIVE_PAGE_TOKEN, &next_page_token)?;
    }

    // Phase B: Upload pending local attachment blobs
    let mut existing_atts: HashMap<String, String> = HashMap::new();
    let mut fetched_att_index = false;
    let uploaded_attachments = upload_pending_gdrive_attachments(
        state,
        &client,
        &mut existing_atts,
        &mut fetched_att_index,
        on_progress,
    )
    .await?;

    // Phase C: Push dirty local records as immutable encrypted delta batches
    let (push_items, trackers, device_id) = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        let (items, trackers) = collect_dirty_push_items(&db, &sess.dek, sess.key_version)?;
        let device_id = get_or_create_device_id(&mut db)?;
        (items, trackers, device_id)
    };

    let total_push = push_items.len();
    let mut pushed = 0usize;
    if total_push > 0 {
        emit_progress(
            on_progress,
            "pushing_notes",
            0,
            total_push,
            60,
            Some(format!("準備上傳 {total_push} 筆筆記與資料…")),
        );
    }

    for batch in build_push_batches(&push_items, MAX_GDRIVE_BATCH_ITEMS, MAX_GDRIVE_BATCH_BYTES) {
        let envelopes: Vec<RemoteSyncEnvelope> = batch
            .iter()
            .map(|item| RemoteSyncEnvelope {
                id: item.id.clone(),
                item_type: item.item_type.clone(),
                version: item.base_version + 1,
                server_seq: 0,
                deleted: item.deleted,
                updated_at: item.updated_at.clone(),
                nonce_b64: item.nonce_b64.clone(),
                encrypted_payload_b64: item.encrypted_payload_b64.clone(),
                key_version: item.key_version,
            })
            .collect();

        let delta = GoogleDeltaFile {
            format_version: 1,
            device_id: device_id.clone(),
            created_at: Utc::now().to_rfc3339(),
            items: envelopes,
        };
        let payload = serde_json::to_vec(&delta)
            .map_err(|e| AppError::Internal(format!("序列化 Google Drive Delta 失敗: {e}")))?;

        let now_ms = Utc::now().timestamp_millis().max(0);
        let delta_name = format!("delta_{now_ms:013}_{}.json", Uuid::now_v7().simple());

        let uploaded_ref = with_google_auth(state, &client, |c, tok| {
            let name = delta_name.clone();
            let data = payload.clone();
            async move { c.upload_app_data_file(&tok, &name, "application/json", &data).await }
        })
        .await
        .map_err(map_gdrive_err)?;

        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        applied_files.insert(uploaded_ref.id);
        save_applied_gdrive_files(&mut db, &applied_files)?;

        for item in &batch {
            if let Some(tr) = trackers.get(&item.id) {
                let new_ver = item.base_version + 1;
                db.mark_item_synced(&tr.item_type, &tr.id, tr.local_version, new_ver)?;
                pushed += 1;
            }
        }
        emit_progress(
            on_progress,
            "pushing_notes",
            pushed,
            total_push,
            map_range_percent(60, 85, pushed, total_push),
            Some(format!("已上傳 {pushed} / {total_push} 筆筆記與資料")),
        );
    }

    // Phase D: Download missing remote attachments
    let remote_atts = {
        let db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        db.list_remote_attachments(None)?
    };
    let mut downloaded_attachments = 0usize;
    let total_download_atts = remote_atts.len();
    if total_download_atts > 0 && !fetched_att_index {
        existing_atts = with_google_auth(state, &client, |c, tok| async move {
            c.list_attachment_files(&tok).await
        })
        .await
        .map_err(map_gdrive_err)?;
    }

    for (idx, att) in remote_atts.iter().enumerate() {
        let known_id = existing_atts.get(&format!("att_{}.mn01", att.id)).cloned();
        if download_and_store_gdrive_attachment(state, &client, att, known_id)
            .await
            .is_ok()
        {
            downloaded_attachments += 1;
        }
        emit_progress(
            on_progress,
            "downloading_attachments",
            idx + 1,
            total_download_atts,
            map_range_percent(85, 98, idx + 1, total_download_atts),
            Some(att.filename.clone()),
        );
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
    if emit_idle_progress
        || pulled > 0
        || uploaded_attachments > 0
        || pushed > 0
        || downloaded_attachments > 0
    {
        emit_progress(
            on_progress,
            "finalizing",
            1,
            1,
            100,
            Some("同步完成".into()),
        );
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

async fn run_sync_inner(
    state: &AppState,
    on_progress: &Option<SyncProgressCallback>,
    emit_idle_progress: bool,
) -> Result<SyncRunSummary, AppError> {
    let sess = current_session(state)?;
    if sess.provider == SyncProvider::GoogleDrive {
        return run_google_drive_sync(state, &sess, on_progress, emit_idle_progress).await;
    }

    let client = SyncHttpClient::new()?;
    if emit_idle_progress {
        emit_progress(
            on_progress,
            "uploading_attachments",
            0,
            0,
            15,
            Some("上傳待同步附件中…".into()),
        );
    }

    // Phase A: Upload pending local attachment blobs
    let mut uploaded_attachments = upload_pending_attachments(state, &client).await?;

    if emit_idle_progress || uploaded_attachments > 0 {
        emit_progress(
            on_progress,
            "pushing_notes",
            0,
            0,
            50,
            Some("上傳筆記與分類資料中…".into()),
        );
    }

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
        let total_push = push_items.len();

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

            if total_push > 0 {
                emit_progress(
                    on_progress,
                    "pushing_notes",
                    pushed.min(total_push),
                    total_push,
                    map_range_percent(50, 80, pushed, total_push),
                    Some(format!("已上傳 {pushed} / {total_push} 筆筆記與資料")),
                );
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

    if emit_idle_progress || uploaded_attachments > 0 || pushed > 0 {
        emit_progress(
            on_progress,
            "pulling",
            0,
            0,
            80,
            Some("拉取雲端變更中…".into()),
        );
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
    let total_download_atts = remote_atts.len();
    for (idx, att) in remote_atts.iter().enumerate() {
        if download_and_store_attachment(state, &client, att)
            .await
            .is_ok()
        {
            downloaded_attachments += 1;
        }
        emit_progress(
            on_progress,
            "downloading_attachments",
            idx + 1,
            total_download_atts,
            map_range_percent(85, 98, idx + 1, total_download_atts),
            Some(att.filename.clone()),
        );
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
    if emit_idle_progress
        || uploaded_attachments > 0
        || pushed > 0
        || pulled > 0
        || downloaded_attachments > 0
    {
        emit_progress(
            on_progress,
            "finalizing",
            1,
            1,
            100,
            Some("同步完成".into()),
        );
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

    #[test]
    fn google_delta_roundtrip_applies_items_and_preserves_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let mut db_a = Database::open_in_memory().unwrap();
        let mut db_b = Database::open_in_memory().unwrap();
        let dek = generate_dek();

        let nb = db_a
            .create_notebook(CreateNotebookInput {
                parent_id: None,
                name: "雲端筆記本".into(),
                icon: None,
                color: None,
                sort_order: Some(0),
                created_at: None,
                updated_at: None,
            })
            .unwrap();
        let note = db_a
            .create_note(CreateNoteInput {
                notebook_id: Some(nb.id.clone()),
                title: Some("Drive Delta 測試".into()),
                content_html: Some("<p>來自裝置 A</p>".into()),
                content_plain: Some("來自裝置 A".into()),
                editor_mode: Some("wysiwyg".into()),
                source_url: None,
                is_pinned: Some(false),
                is_trashed: None,
                created_at: None,
                updated_at: None,
                tag_ids: None,
            })
            .unwrap();

        let (push_items, _) = collect_dirty_push_items(&db_a, &dek, 1).unwrap();
        let envelopes: Vec<RemoteSyncEnvelope> = push_items
            .iter()
            .map(|p| RemoteSyncEnvelope {
                id: p.id.clone(),
                item_type: p.item_type.clone(),
                version: p.base_version + 1,
                server_seq: 0,
                deleted: p.deleted,
                updated_at: p.updated_at.clone(),
                nonce_b64: p.nonce_b64.clone(),
                encrypted_payload_b64: p.encrypted_payload_b64.clone(),
                key_version: p.key_version,
            })
            .collect();

        let delta = GoogleDeltaFile {
            format_version: 1,
            device_id: "device-a".into(),
            created_at: Utc::now().to_rfc3339(),
            items: envelopes,
        };
        let bytes = serde_json::to_vec(&delta).unwrap();
        let mut parsed: GoogleDeltaFile = serde_json::from_slice(&bytes).unwrap();
        parsed.items.sort_by_key(|e| item_type_rank(&e.item_type));

        for env in &parsed.items {
            apply_remote_envelope(&mut db_b, dir.path(), &dek, env, true).unwrap();
        }
        assert_eq!(db_b.list_notebooks().unwrap().len(), 1);
        let synced_note = db_b.get_note(&note.id).unwrap();
        assert_eq!(synced_note.title, "Drive Delta 測試");
        assert!(!synced_note.dirty);
    }

    #[test]
    fn drive_relogin_only_replaces_tokens_for_the_original_unlocked_vault() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::open_in_memory().unwrap();
        let email = Some("owner@example.org");
        let dek = generate_dek();
        let vault = GoogleVaultFile {
            format_version: 1,
            salt_b64: B64.encode(generate_salt()),
            kdf_params: KdfParams::default(),
            wrapped_dek: wrap_dek(&dek, &generate_dek()).unwrap(),
            recovery_wrapped_dek: None,
            key_version: 1,
            created_at: Utc::now().to_rfc3339(),
        };
        persist_vault_config(
            &mut db, SyncProvider::GoogleDrive, None, email, &vault.salt_b64,
            &vault.kdf_params, &vault.wrapped_dek, 1, &dek, "old-refresh",
        ).unwrap();
        db.set_sync_state(KEY_GDRIVE_PAGE_TOKEN, "cursor").unwrap();
        db.set_sync_state(KEY_GDRIVE_APPLIED_FILES, "files").unwrap();
        db.create_note(CreateNoteInput::default()).unwrap();
        let original = db.get_sync_state(KEY_REFRESH_ENC).unwrap();
        let state = AppState::new(db, dir.path().join("attachments"));
        let session = VaultSession {
            provider: SyncProvider::GoogleDrive, dek, key_version: 1, server_url: String::new(),
            account_email: email.map(String::from), google_client_id: Some("client".into()),
            google_client_secret: None, access_token: None, refresh_token: Some("old-refresh".into()),
        };
        *state.session.lock().unwrap() = Some(session.clone());
        let tokens = gdrive::GoogleTokenResponse {
            access_token: "new-access".into(), refresh_token: Some("new-refresh".into()),
            expires_in: None, scope: Some(gdrive::GOOGLE_SCOPES.into()),
        };
        let mut other = vault.clone();
        other.wrapped_dek = wrap_dek(&generate_dek(), &generate_dek()).unwrap();
        let replace = |account, remote, credentials| {
            replace_drive_tokens(&state, &session, account, remote, credentials)
        };
        assert!(replace(Some("wrong@example.org"), &vault, tokens.clone()).is_err());
        assert!(replace(email, &other, tokens.clone()).is_err());
        let mut missing = tokens.clone();
        missing.refresh_token = None;
        assert!(replace(email, &vault, missing).is_err());
        assert_eq!(state.db.lock().unwrap().get_sync_state(KEY_REFRESH_ENC).unwrap(), original);
        assert!(current_session(&state).unwrap().access_token.is_none());

        replace(email, &vault, tokens.clone()).unwrap();
        let current = current_session(&state).unwrap();
        assert_eq!(current.access_token.as_deref(), Some("new-access"));
        assert_eq!(current.refresh_token, tokens.refresh_token);
        let db = state.db.lock().unwrap();
        let stored = db.get_sync_state(KEY_REFRESH_ENC).unwrap().unwrap();
        assert_eq!(decrypt_secret_string(&session.dek, REFRESH_SECRET_AAD, &stored).unwrap(), "new-refresh");
        assert_eq!(db.get_sync_state(KEY_GDRIVE_PAGE_TOKEN).unwrap().as_deref(), Some("cursor"));
        assert_eq!(db.get_sync_state(KEY_GDRIVE_APPLIED_FILES).unwrap().as_deref(), Some("files"));
        assert_eq!(db.count_dirty_items().unwrap(), 1);
        drop(db);
        lock_vault(&state).unwrap();
        assert!(replace(email, &vault, tokens).is_err());
    }

    #[test]
    fn read_sync_status_supports_legacy_cloudflare_and_google_drive() {
        let mut db = Database::open_in_memory().unwrap();
        let empty = read_sync_status_from_db(&db, false, false).unwrap();
        assert!(!empty.configured);
        assert_eq!(empty.provider, None);

        // Legacy Cloudflare config without KEY_PROVIDER should still resolve as cloudflare
        db.set_sync_state(KEY_SERVER_URL, "https://worker.example.com")
            .unwrap();
        let legacy_cf = read_sync_status_from_db(&db, true, false).unwrap();
        assert!(legacy_cf.configured);
        assert_eq!(legacy_cf.provider.as_deref(), Some("cloudflare"));
        assert_eq!(
            legacy_cf.server_url.as_deref(),
            Some("https://worker.example.com")
        );

        // Google Drive config
        db.delete_sync_state(KEY_SERVER_URL).unwrap();
        db.set_sync_state(KEY_PROVIDER, "google_drive").unwrap();
        db.set_sync_state(KEY_ACCOUNT_EMAIL, "user@gmail.com")
            .unwrap();
        let gd = read_sync_status_from_db(&db, true, false).unwrap();
        assert!(gd.configured);
        assert_eq!(gd.provider.as_deref(), Some("google_drive"));
        assert_eq!(gd.account_email.as_deref(), Some("user@gmail.com"));
        assert_eq!(gd.server_url, None);
    }
}
