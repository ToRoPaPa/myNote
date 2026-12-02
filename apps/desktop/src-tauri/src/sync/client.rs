use std::error::Error as _;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::crypto::{KdfParams, WrappedKey};
use crate::error::AppError;

#[derive(Debug)]
pub enum SyncHttpError {
    Unauthorized(String),
    Other(AppError),
}

impl From<AppError> for SyncHttpError {
    fn from(err: AppError) -> Self {
        Self::Other(err)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVaultParams {
    pub initialized: bool,
    pub salt_b64: Option<String>,
    pub kdf_params: Option<KdfParams>,
    pub key_version: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVaultSetupReq {
    pub setup_token: String,
    pub salt_b64: String,
    pub kdf_params: KdfParams,
    pub auth_key_b64: String,
    pub wrapped_dek: WrappedKey,
    pub recovery_wrapped_dek: Option<WrappedKey>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVaultLoginReq {
    pub auth_key_b64: String,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVaultAuthRes {
    pub access_token: String,
    pub refresh_token: String,
    pub salt_b64: String,
    pub kdf_params: KdfParams,
    pub wrapped_dek: WrappedKey,
    pub recovery_wrapped_dek: Option<WrappedKey>,
    pub key_version: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRefreshRes {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncEnvelope {
    pub id: String,
    pub item_type: String,
    pub version: i64,
    pub server_seq: i64,
    pub deleted: bool,
    pub updated_at: String,
    pub nonce_b64: String,
    pub encrypted_payload_b64: String,
    pub key_version: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPushItem {
    pub id: String,
    pub item_type: String,
    pub base_version: i64,
    pub deleted: bool,
    pub updated_at: String,
    pub nonce_b64: String,
    pub encrypted_payload_b64: String,
    pub key_version: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPushReq {
    pub items: Vec<RemoteSyncPushItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPushAccepted {
    pub id: String,
    pub version: i64,
    pub server_seq: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPushConflict {
    pub id: String,
    pub item_type: String,
    pub server_item: RemoteSyncEnvelope,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPushRes {
    pub accepted: Vec<RemoteSyncPushAccepted>,
    pub conflicts: Vec<RemoteSyncPushConflict>,
    pub latest_server_seq: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSyncPullRes {
    pub items: Vec<RemoteSyncEnvelope>,
    pub latest_server_seq: i64,
    pub has_more: bool,
}

#[derive(Debug, Deserialize)]
struct ErrorPayload {
    error: Option<String>,
}

pub fn normalize_base_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("伺服器網址不能為空".into()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("伺服器網址格式不正確：{e}")))?;
    match parsed.scheme() {
        "http" | "https" if parsed.host_str().is_some() => Ok(trimmed.to_string()),
        _ => Err(AppError::InvalidInput(
            "伺服器網址必須以 http:// 或 https:// 開頭".into(),
        )),
    }
}

pub struct SyncHttpClient {
    http: reqwest::Client,
}

impl SyncHttpClient {
    pub fn new() -> Result<Self, AppError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AppError::Internal(format!("建立同步 HTTP 用戶端失敗：{e}")))?;
        Ok(Self { http })
    }

    async fn parse_json_response<T: DeserializeOwned>(
        resp: reqwest::Response,
    ) -> Result<T, SyncHttpError> {
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncHttpError::Other(AppError::Internal(format!("讀取回應失敗：{e}"))))?;

        if status.as_u16() == 401 {
            let msg = extract_error_msg(&bytes, "未授權或存取權杖已過期");
            return Err(SyncHttpError::Unauthorized(msg));
        }
        if !status.is_success() {
            let msg = extract_error_msg(&bytes, &format!("伺服器回傳 HTTP {status}"));
            return Err(SyncHttpError::Other(AppError::Internal(msg)));
        }
        serde_json::from_slice(&bytes).map_err(|e| {
            SyncHttpError::Other(AppError::Internal(format!("解析伺服器 JSON 失敗：{e}")))
        })
    }

    pub async fn get_auth_params(&self, base_url: &str) -> Result<RemoteVaultParams, AppError> {
        let url = format!("{base_url}/auth/params");
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("無法連線同步伺服器：{e}")))?;
        match Self::parse_json_response(resp).await {
            Ok(v) => Ok(v),
            Err(SyncHttpError::Unauthorized(msg) | SyncHttpError::Other(AppError::Internal(msg))) => {
                Err(AppError::Internal(msg))
            }
            Err(SyncHttpError::Other(e)) => Err(e),
        }
    }

    pub async fn setup_vault(
        &self,
        base_url: &str,
        req: &RemoteVaultSetupReq,
    ) -> Result<RemoteVaultAuthRes, AppError> {
        let body = serde_json::to_vec(req)
            .map_err(|e| AppError::Internal(format!("序列化註冊請求失敗：{e}")))?;
        let resp = self
            .http
            .post(format!("{base_url}/auth/setup"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("連線初始化失敗：{e}")))?;
        match Self::parse_json_response(resp).await {
            Ok(v) => Ok(v),
            Err(SyncHttpError::Unauthorized(msg)) => Err(AppError::InvalidInput(msg)),
            Err(SyncHttpError::Other(e)) => Err(e),
        }
    }

    pub async fn login_vault(
        &self,
        base_url: &str,
        req: &RemoteVaultLoginReq,
    ) -> Result<RemoteVaultAuthRes, AppError> {
        let body = serde_json::to_vec(req)
            .map_err(|e| AppError::Internal(format!("序列化登入請求失敗：{e}")))?;
        let resp = self
            .http
            .post(format!("{base_url}/auth/login"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("連線登入失敗：{e}")))?;
        match Self::parse_json_response(resp).await {
            Ok(v) => Ok(v),
            Err(SyncHttpError::Unauthorized(_)) => {
                Err(AppError::InvalidInput("主密碼錯誤，驗證失敗".into()))
            }
            Err(SyncHttpError::Other(e)) => Err(e),
        }
    }

    pub async fn refresh_tokens(
        &self,
        base_url: &str,
        refresh_token: &str,
    ) -> Result<RemoteRefreshRes, SyncHttpError> {
        let body = serde_json::to_vec(&serde_json::json!({ "refreshToken": refresh_token }))
            .map_err(|e| AppError::Internal(format!("序列化更新權杖失敗：{e}")))?;
        let resp = self
            .http
            .post(format!("{base_url}/auth/refresh"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| SyncHttpError::Other(AppError::Internal(format!("更新權杖連線失敗：{e}"))))?;
        Self::parse_json_response(resp).await
    }

    pub async fn logout_vault(&self, base_url: &str, refresh_token: &str) {
        if let Ok(body) = serde_json::to_vec(&serde_json::json!({ "refreshToken": refresh_token }))
        {
            let _ = self
                .http
                .post(format!("{base_url}/auth/logout"))
                .header(CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .await;
        }
    }

    pub async fn push_items(
        &self,
        base_url: &str,
        access_token: &str,
        items: Vec<RemoteSyncPushItem>,
    ) -> Result<RemoteSyncPushRes, SyncHttpError> {
        let body = serde_json::to_vec(&RemoteSyncPushReq { items })
            .map_err(|e| AppError::Internal(format!("序列化 Push 請求失敗：{e}")))?;
        let resp = self
            .http
            .post(format!("{base_url}/sync/push"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| {
                SyncHttpError::Other(AppError::Internal(format_reqwest_error("Push 連線失敗", e)))
            })?;
        Self::parse_json_response(resp).await
    }

    pub async fn pull_items(
        &self,
        base_url: &str,
        access_token: &str,
        cursor: i64,
        limit: i64,
    ) -> Result<RemoteSyncPullRes, SyncHttpError> {
        let resp = self
            .http
            .get(format!("{base_url}/sync/pull?cursor={cursor}&limit={limit}"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| {
                SyncHttpError::Other(AppError::Internal(format_reqwest_error("Pull 連線失敗", e)))
            })?;
        Self::parse_json_response(resp).await
    }

    pub async fn head_attachment(
        &self,
        base_url: &str,
        access_token: &str,
        id: &str,
    ) -> Result<bool, SyncHttpError> {
        let resp = self
            .http
            .head(format!("{base_url}/attachments/{id}"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| {
                SyncHttpError::Other(AppError::Internal(format_reqwest_error("檢查附件連線失敗", e)))
            })?;
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(SyncHttpError::Unauthorized("未授權".into()));
        }
        if status == 200 {
            return Ok(true);
        }
        if status == 404 {
            return Ok(false);
        }
        Err(SyncHttpError::Other(AppError::Internal(format!(
            "檢查遠端附件失敗：HTTP {status}"
        ))))
    }

    pub async fn put_attachment(
        &self,
        base_url: &str,
        access_token: &str,
        id: &str,
        encrypted_bytes: Vec<u8>,
    ) -> Result<(), SyncHttpError> {
        let resp = self
            .http
            .put(format!("{base_url}/attachments/{id}"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(encrypted_bytes)
            .send()
            .await
            .map_err(|e| {
                SyncHttpError::Other(AppError::Internal(format_reqwest_error("上傳附件失敗", e)))
            })?;
        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(SyncHttpError::Unauthorized("未授權".into()));
        }
        if !status.is_success() {
            let bytes = resp.bytes().await.unwrap_or_default();
            return Err(SyncHttpError::Other(AppError::Internal(extract_error_msg(
                &bytes,
                &format!("上傳附件失敗：HTTP {status}"),
            ))));
        }
        Ok(())
    }

    pub async fn get_attachment(
        &self,
        base_url: &str,
        access_token: &str,
        id: &str,
    ) -> Result<Vec<u8>, SyncHttpError> {
        let resp = self
            .http
            .get(format!("{base_url}/attachments/{id}"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| {
                SyncHttpError::Other(AppError::Internal(format_reqwest_error("下載附件失敗", e)))
            })?;
        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(SyncHttpError::Unauthorized("未授權".into()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncHttpError::Other(AppError::Internal(format!("讀取附件失敗：{e}"))))?;
        if !status.is_success() {
            return Err(SyncHttpError::Other(AppError::Internal(extract_error_msg(
                &bytes,
                &format!("下載附件失敗：HTTP {status}"),
            ))));
        }
        Ok(bytes.to_vec())
    }
}

fn format_reqwest_error(prefix: &str, err: reqwest::Error) -> String {
    let mut details = vec![err.to_string()];
    let mut source = err.source();
    while let Some(cause) = source {
        details.push(cause.to_string());
        source = cause.source();
    }
    format!("{prefix}：{}", details.join(" -> "))
}

fn extract_error_msg(bytes: &[u8], fallback: &str) -> String {
    serde_json::from_slice::<ErrorPayload>(bytes)
        .ok()
        .and_then(|p| p.error)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}
