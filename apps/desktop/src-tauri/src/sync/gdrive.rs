use std::collections::HashMap;
use std::error::Error as _;
use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::RngCore;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;

use crate::crypto::{KdfParams, WrappedKey};
use crate::error::AppError;
use crate::sync::client::RemoteSyncEnvelope;

pub const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
pub const GOOGLE_USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
pub const GDRIVE_API_BASE: &str = "https://www.googleapis.com/drive/v3";
pub const GDRIVE_UPLOAD_BASE: &str = "https://www.googleapis.com/upload/drive/v3";
pub const GOOGLE_DRIVE_APPDATA_SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
pub const GOOGLE_SCOPES: &str = GOOGLE_DRIVE_APPDATA_SCOPE;
pub const RESUMABLE_UPLOAD_THRESHOLD: usize = 4 * 1024 * 1024;
pub const RESUMABLE_CHUNK_SIZE: usize = 4 * 1024 * 1024;
pub const MISSING_DRIVE_SCOPE_MSG: &str = "未勾選 Google 雲端硬碟專屬資料夾（appDataFolder）權限。請重新點擊「使用 Google 帳號登入」，並在 Google 授權畫面中勾選「查看、建立及刪除 Google 雲端硬碟中專屬的設定資料」後再按「繼續」。";

#[derive(Debug)]
pub enum GoogleDriveError {
    Unauthorized(String),
    PageTokenExpired,
    Other(AppError),
}

impl From<AppError> for GoogleDriveError {
    fn from(err: AppError) -> Self {
        Self::Other(err)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleVaultFile {
    pub format_version: u32,
    pub salt_b64: String,
    pub kdf_params: KdfParams,
    pub wrapped_dek: WrappedKey,
    pub recovery_wrapped_dek: Option<WrappedKey>,
    pub key_version: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleDeltaFile {
    pub format_version: u32,
    pub device_id: String,
    pub created_at: String,
    pub items: Vec<RemoteSyncEnvelope>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFileRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct DriveChangesBatch {
    pub files: Vec<DriveFileRef>,
    pub new_start_page_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GoogleTokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
    pub scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutUser {
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutRes {
    user: Option<DriveAboutUser>,
}

#[derive(Debug, Deserialize)]
struct GoogleUserInfoRes {
    email: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFilesListRes {
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<DriveFileRef>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveStartPageTokenRes {
    start_page_token: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveChangeFileMeta {
    id: Option<String>,
    name: Option<String>,
    trashed: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveChangeItem {
    #[allow(dead_code)]
    file_id: Option<String>,
    removed: Option<bool>,
    file: Option<DriveChangeFileMeta>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveChangesListRes {
    next_page_token: Option<String>,
    new_start_page_token: Option<String>,
    #[serde(default)]
    changes: Vec<DriveChangeItem>,
}

#[derive(Debug, Deserialize)]
struct GoogleApiErrorEnvelope {
    error: Option<GoogleApiErrorDetail>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum GoogleApiErrorDetail {
    Object { message: Option<String> },
    Text(String),
}

pub fn builtin_google_oauth_credentials() -> (Option<&'static str>, Option<&'static str>) {
    let cid = option_env!("MYNOTE_GOOGLE_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let csec = option_env!("MYNOTE_GOOGLE_CLIENT_SECRET")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    (cid, csec)
}

pub fn generate_pkce_pair() -> (String, String) {
    let mut random_bytes = [0u8; 48];
    rand::thread_rng().fill_bytes(&mut random_bytes);
    let verifier = URL_SAFE_NO_PAD.encode(random_bytes);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

pub fn generate_oauth_state() -> String {
    let mut random_bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut random_bytes);
    URL_SAFE_NO_PAD.encode(random_bytes)
}

pub fn google_auth_url_for_scopes(
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
    scopes: &str,
    login_hint: Option<&str>,
) -> Result<String, AppError> {
    let clean_id = client_id.trim();
    if clean_id.is_empty() {
        return Err(AppError::InvalidInput(
            "尚未設定 Google OAuth Client ID".into(),
        ));
    }

    let mut url = Url::parse(GOOGLE_AUTH_URL)
        .map_err(|e| AppError::Internal(format!("Invalid Google Auth URL: {e}")))?;
    url.query_pairs_mut()
        .append_pair("client_id", clean_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", scopes)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");

    if let Some(hint) = login_hint {
        url.query_pairs_mut().append_pair("login_hint", hint);
    }
    Ok(url.to_string())
}

pub fn scope_contains_drive_appdata(scope: &str) -> bool {
    scope
        .split_whitespace()
        .any(|s| s == GOOGLE_DRIVE_APPDATA_SCOPE)
}

fn is_insufficient_scope_error(status: u16, body: &str) -> bool {
    status == 403 && {
        let lower = body.to_ascii_lowercase();
        lower.contains("insufficient")
            && (lower.contains("scope") || lower.contains("permission"))
    }
}

/// Parses an incoming loopback HTTP request from the browser after Google OAuth redirect.
/// - Returns `Ok(None)` for unrelated browser requests (e.g., `/favicon.ico`) so the listener keeps waiting.
/// - Returns `Ok(Some(Ok(code)))` when `state` matches and `code` is present.
/// - Returns `Ok(Some(Err(message)))` when Google returned an OAuth error or state mismatches.
pub fn parse_oauth_callback_request(
    raw_http: &str,
    expected_state: &str,
) -> Result<Option<Result<String, String>>, AppError> {
    let first_line = raw_http
        .lines()
        .next()
        .ok_or_else(|| AppError::InvalidInput("無效的 OAuth 回呼請求".into()))?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" || !target.starts_with('/') {
        return Ok(None);
    }

    let path_only = target.split('?').next().unwrap_or("/");
    if path_only == "/favicon.ico" {
        return Ok(None);
    }

    let parsed = Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|e| AppError::InvalidInput(format!("無法解析 OAuth 回呼網址: {e}")))?;

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut granted_scope: Option<String> = None;
    let mut error: Option<String> = None;
    let mut error_desc: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "scope" => granted_scope = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error_desc = Some(v.into_owned()),
            _ => {}
        }
    }

    if code.is_none() && error.is_none() && state.is_none() {
        return Ok(None);
    }

    if let Some(err) = error {
        let detail = error_desc
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(err.clone());
        let friendly = if err == "access_denied" {
            "使用者已取消 Google 帳號授權".to_string()
        } else {
            format!("Google 授權失敗：{detail}")
        };
        return Ok(Some(Err(friendly)));
    }

    if state.as_deref() != Some(expected_state) {
        return Ok(Some(Err(
            "OAuth 狀態碼驗證不符（state mismatch），請重新登入".into()
        )));
    }

    if let Some(ref scope_str) = granted_scope {
        if !scope_contains_drive_appdata(scope_str) {
            return Ok(Some(Err(MISSING_DRIVE_SCOPE_MSG.to_string())));
        }
    }

    match code.filter(|c| !c.trim().is_empty()) {
        Some(c) => Ok(Some(Ok(c))),
        None => Ok(Some(Err("Google 回呼缺少授權碼（code）".into()))),
    }
}

pub fn escape_drive_query_literal(val: &str) -> String {
    val.replace('\\', "\\\\").replace('\'', "\\'")
}

pub fn build_multipart_related_body(
    boundary: &str,
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> Vec<u8> {
    let meta = serde_json::json!({
        "name": filename,
        "parents": ["appDataFolder"],
    });
    multipart_with_metadata(boundary, &meta, content_type, data)
}

pub(super) fn multipart_with_metadata(
    boundary: &str, meta: &serde_json::Value, content_type: &str, data: &[u8],
) -> Vec<u8> {
    let meta_str = meta.to_string();

    let mut body = Vec::with_capacity(meta_str.len() + data.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(meta_str.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
    body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn format_reqwest_error(prefix: &str, err: &reqwest::Error) -> AppError {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    while let Some(src) = cur {
        let msg = src.to_string();
        if parts.last().map(|p| p != &msg).unwrap_or(true) {
            parts.push(msg);
        }
        cur = src.source();
    }
    AppError::Internal(format!("{prefix}: {}", parts.join(" -> ")))
}

fn extract_google_error_message(text: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<GoogleApiErrorEnvelope>(text) {
        if let Some(desc) = parsed.error_description.filter(|s| !s.trim().is_empty()) {
            return desc;
        }
        if let Some(err) = parsed.error {
            match err {
                GoogleApiErrorDetail::Object { message: Some(m) } if !m.trim().is_empty() => {
                    return m
                }
                GoogleApiErrorDetail::Text(t) if !t.trim().is_empty() => return t,
                _ => {}
            }
        }
    }
    text.chars().take(240).collect()
}

fn render_callback_html(success: bool, message: &str) -> String {
    let (title, badge, color) = if success {
        ("Google 授權完成", "授權成功", "#10b981")
    } else {
        ("Google 授權失敗", "授權未完成", "#ef4444")
    };
    let escaped = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html><html lang=\"zh-Hant\"><head><meta charset=\"utf-8\" /><title>{title} - myNote</title>\
<style>body{{font-family:system-ui,-apple-system,sans-serif;background:#09090b;color:#f4f4f5;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;}}\
.card{{max-width:420px;background:#18181b;border:1px solid #27272a;border-radius:16px;padding:28px;text-align:center;box-shadow:0 20px 40px rgba(0,0,0,.4);}}\
.badge{{display:inline-block;padding:4px 12px;border-radius:999px;font-size:12px;font-weight:600;background:{color}22;color:{color};margin-bottom:12px;}}\
h1{{font-size:18px;margin:0 0 8px;}}p{{font-size:14px;color:#a1a1aa;line-height:1.6;margin:0;}}</style></head>\
<body><div class=\"card\"><div class=\"badge\">{badge}</div><h1>{title}</h1><p>{escaped}</p></div></body></html>"
    )
}

async fn send_http_html(
    socket: &mut tokio::net::TcpStream,
    status: &str,
    html: &str,
) -> Result<(), AppError> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    socket
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| AppError::Internal(format!("寫入 OAuth 回呼頁面失敗: {e}")))?;
    let _ = socket.flush().await;
    Ok(())
}

pub async fn wait_for_oauth_callback(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, AppError> {
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(AppError::InvalidInput(
                "等待 Google 登入授權逾時（超過 3 分鐘），請重試".into(),
            ));
        }

        let accept_res = tokio::time::timeout_at(deadline, listener.accept()).await;
        let (mut socket, _) = match accept_res {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => {
                return Err(AppError::Internal(format!(
                    "接收本機 OAuth 回呼連線失敗: {e}"
                )));
            }
            Err(_) => {
                return Err(AppError::InvalidInput(
                    "等待 Google 登入授權逾時（超過 3 分鐘），請重試".into(),
                ));
            }
        };

        let mut buf = vec![0u8; 8192];
        let n = match tokio::time::timeout(Duration::from_secs(5), socket.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => continue,
        };
        let raw_http = String::from_utf8_lossy(&buf[..n]);

        match parse_oauth_callback_request(&raw_http, expected_state)? {
            None => {
                let _ = socket
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                continue;
            }
            Some(Ok(code)) => {
                let html = render_callback_html(
                    true,
                    "您可以關閉此瀏覽器分頁，並返回 myNote 繼續設定或同步筆記。",
                );
                let _ = send_http_html(&mut socket, "200 OK", &html).await;
                return Ok(code);
            }
            Some(Err(err_msg)) => {
                let html = render_callback_html(false, &err_msg);
                let _ = send_http_html(&mut socket, "400 Bad Request", &html).await;
                return Err(AppError::InvalidInput(err_msg));
            }
        }
    }
}

pub fn is_transient_gdrive_error(err: &GoogleDriveError) -> bool {
    let GoogleDriveError::Other(AppError::Internal(msg)) = err else {
        return false;
    };
    let lower = msg.to_ascii_lowercase();
    [
        "timed out",
        "timeout",
        "連線失敗",
        "讀取",
        "connection reset",
        "broken pipe",
        "http 429",
        "http 500",
        "http 502",
        "http 503",
        "http 504",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn format_content_range(offset: usize, chunk_len: usize, total: usize) -> String {
    format!("bytes {offset}-{}/{total}", offset + chunk_len - 1)
}

#[derive(Clone)]
pub struct GoogleDriveClient {
    pub(super) http: reqwest::Client,
}

impl GoogleDriveClient {
    pub fn new() -> Result<Self, AppError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| AppError::Internal(format!("建立 Google HTTP 客戶端失敗: {e}")))?;
        Ok(Self { http })
    }

    pub async fn exchange_auth_code(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
        code: &str,
        code_verifier: &str,
        redirect_uri: &str,
    ) -> Result<GoogleTokenResponse, AppError> {
        let mut params = vec![
            ("code", code),
            ("client_id", client_id),
            ("code_verifier", code_verifier),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ];
        if let Some(sec) = client_secret.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("client_secret", sec));
        }

        let res = self
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&params)
            .send()
            .await
            .map_err(|e| format_reqwest_error("交換 Google OAuth Token 連線失敗", &e))?;

        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Token 回應失敗", &e))?;

        if !status.is_success() {
            return Err(AppError::InvalidInput(format!(
                "Google OAuth Token 交換失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&body)
            )));
        }

        serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("解析 Google Token JSON 失敗: {e}")))
    }

    pub async fn refresh_access_token(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
        refresh_token: &str,
    ) -> Result<GoogleTokenResponse, GoogleDriveError> {
        let mut params = vec![
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ];
        if let Some(sec) = client_secret.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("client_secret", sec));
        }

        let res = self
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&params)
            .send()
            .await
            .map_err(|e| format_reqwest_error("更新 Google OAuth Token 連線失敗", &e))?;

        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Refresh 回應失敗", &e))?;

        if status.as_u16() == 400 || status.as_u16() == 401 {
            return Err(GoogleDriveError::Unauthorized(format!(
                "Google 授權已過期或失效，請重新登入 Google 帳號（{}）",
                extract_google_error_message(&body)
            )));
        }
        if !status.is_success() {
            return Err(GoogleDriveError::Other(AppError::Internal(format!(
                "更新 Google 憑證失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&body)
            ))));
        }

        let parsed: GoogleTokenResponse = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("解析 Google Refresh JSON 失敗: {e}")))?;
        Ok(parsed)
    }

    pub async fn revoke_token(&self, token: &str) {
        let _ = self
            .http
            .post(GOOGLE_REVOKE_URL)
            .form(&[("token", token)])
            .send()
            .await;
    }

    pub async fn fetch_user_email(&self, access_token: &str) -> Option<String> {
        if let Ok(about_res) = self
            .http
            .get(format!("{GDRIVE_API_BASE}/about?fields=user(emailAddress)"))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
        {
            if about_res.status().is_success() {
                if let Ok(body) = about_res.text().await {
                    if let Ok(about) = serde_json::from_str::<DriveAboutRes>(&body) {
                        if let Some(email) = about
                            .user
                            .and_then(|u| u.email_address)
                            .filter(|e| !e.trim().is_empty())
                        {
                            return Some(email);
                        }
                    }
                }
            }
        }

        let res = self
            .http
            .get(GOOGLE_USERINFO_URL)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let body = res.text().await.ok()?;
        let info: GoogleUserInfoRes = serde_json::from_str(&body).ok()?;
        info.email.filter(|e| !e.trim().is_empty())
    }

    pub async fn find_file_by_name(
        &self,
        access_token: &str,
        name: &str,
    ) -> Result<Option<DriveFileRef>, GoogleDriveError> {
        let query = format!(
            "name = '{}' and trashed = false",
            escape_drive_query_literal(name)
        );
        let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/files"))
            .map_err(|e| AppError::Internal(format!("Invalid Drive URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("spaces", "appDataFolder")
            .append_pair("q", &query)
            .append_pair("orderBy", "createdTime asc")
            .append_pair("pageSize", "5")
            .append_pair("fields", "files(id,name)");

        let res = self
            .http
            .get(url)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| format_reqwest_error("查詢 Google Drive 檔案連線失敗", &e))?;

        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Drive 回應失敗", &e))?;

        if status.as_u16() == 401 {
            return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                &body,
            )));
        }
        if is_insufficient_scope_error(status.as_u16(), &body) {
            return Err(GoogleDriveError::Unauthorized(
                MISSING_DRIVE_SCOPE_MSG.to_string(),
            ));
        }
        if !status.is_success() {
            return Err(GoogleDriveError::Other(AppError::Internal(format!(
                "查詢 Google Drive 檔案失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&body)
            ))));
        }

        let list: DriveFilesListRes = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("解析 Drive 檔案清單失敗: {e}")))?;
        Ok(list.files.into_iter().next())
    }

    pub async fn list_delta_files(
        &self,
        access_token: &str,
    ) -> Result<Vec<DriveFileRef>, GoogleDriveError> {
        let mut all_files = Vec::new();
        let mut page_token: Option<String> = None;

        loop {
            let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/files"))
                .map_err(|e| AppError::Internal(format!("Invalid Drive URL: {e}")))?;
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("spaces", "appDataFolder")
                    .append_pair("q", "name contains 'delta_' and trashed = false")
                    .append_pair("orderBy", "name")
                    .append_pair("pageSize", "1000")
                    .append_pair("fields", "nextPageToken,files(id,name)");
                if let Some(ref pt) = page_token {
                    q.append_pair("pageToken", pt);
                }
            }

            let res = self
                .http
                .get(url)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .send()
                .await
                .map_err(|e| format_reqwest_error("列出 Google Drive 同步檔失敗", &e))?;

            let status = res.status();
            let body = res
                .text()
                .await
                .map_err(|e| format_reqwest_error("讀取 Google Drive 清單失敗", &e))?;

            if status.as_u16() == 401 {
                return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                    &body,
                )));
            }
            if is_insufficient_scope_error(status.as_u16(), &body) {
                return Err(GoogleDriveError::Unauthorized(
                    MISSING_DRIVE_SCOPE_MSG.to_string(),
                ));
            }
            if !status.is_success() {
                return Err(GoogleDriveError::Other(AppError::Internal(format!(
                    "列出 Google Drive 同步檔失敗（HTTP {}）：{}",
                    status.as_u16(),
                    extract_google_error_message(&body)
                ))));
            }

            let list: DriveFilesListRes = serde_json::from_str(&body)
                .map_err(|e| AppError::Internal(format!("解析 Drive Delta 清單失敗: {e}")))?;
            for f in list.files {
                if f.name.starts_with("delta_") && f.name.ends_with(".json") {
                    all_files.push(f);
                }
            }

            match list.next_page_token.filter(|t| !t.is_empty()) {
                Some(next) => page_token = Some(next),
                None => break,
            }
        }

        all_files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(all_files)
    }

    pub async fn get_start_page_token(
        &self,
        access_token: &str,
    ) -> Result<String, GoogleDriveError> {
        let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/changes/startPageToken"))
            .map_err(|e| AppError::Internal(format!("Invalid Drive URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("spaces", "appDataFolder");

        let res = self
            .http
            .get(url)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| format_reqwest_error("取得 Google Drive 變更游標失敗", &e))?;

        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Drive 游標失敗", &e))?;

        if status.as_u16() == 401 {
            return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                &body,
            )));
        }
        if is_insufficient_scope_error(status.as_u16(), &body) {
            return Err(GoogleDriveError::Unauthorized(
                MISSING_DRIVE_SCOPE_MSG.to_string(),
            ));
        }
        if !status.is_success() {
            return Err(GoogleDriveError::Other(AppError::Internal(format!(
                "取得 Google Drive 變更游標失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&body)
            ))));
        }

        let parsed: DriveStartPageTokenRes = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("解析 Drive startPageToken 失敗: {e}")))?;
        Ok(parsed.start_page_token)
    }

    pub async fn list_delta_changes(
        &self,
        access_token: &str,
        page_token: &str,
    ) -> Result<DriveChangesBatch, GoogleDriveError> {
        let mut cursor = page_token.to_string();
        let mut files = Vec::new();

        loop {
            let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/changes"))
                .map_err(|e| AppError::Internal(format!("Invalid Drive URL: {e}")))?;
            url.query_pairs_mut()
                .append_pair("pageToken", &cursor)
                .append_pair("spaces", "appDataFolder")
                .append_pair("includeRemoved", "false")
                .append_pair("pageSize", "1000")
                .append_pair(
                    "fields",
                    "nextPageToken,newStartPageToken,changes(fileId,removed,file(id,name,trashed))",
                );

            let res = self
                .http
                .get(url)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .send()
                .await
                .map_err(|e| format_reqwest_error("拉取 Google Drive 增量變更失敗", &e))?;

            let status = res.status();
            let body = res
                .text()
                .await
                .map_err(|e| format_reqwest_error("讀取 Google Drive 變更回應失敗", &e))?;

            if status.as_u16() == 401 {
                return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                    &body,
                )));
            }
            if is_insufficient_scope_error(status.as_u16(), &body) {
                return Err(GoogleDriveError::Unauthorized(
                    MISSING_DRIVE_SCOPE_MSG.to_string(),
                ));
            }
            if status.as_u16() == 410
                || (status.as_u16() == 400
                    && (body.contains("pageToken") || body.contains("Invalid Value")))
            {
                return Err(GoogleDriveError::PageTokenExpired);
            }
            if !status.is_success() {
                return Err(GoogleDriveError::Other(AppError::Internal(format!(
                    "拉取 Google Drive 增量變更失敗（HTTP {}）：{}",
                    status.as_u16(),
                    extract_google_error_message(&body)
                ))));
            }

            let parsed: DriveChangesListRes = serde_json::from_str(&body)
                .map_err(|e| AppError::Internal(format!("解析 Drive changes 回應失敗: {e}")))?;

            for ch in parsed.changes {
                if ch.removed.unwrap_or(false) {
                    continue;
                }
                if let Some(meta) = ch.file {
                    if meta.trashed.unwrap_or(false) {
                        continue;
                    }
                    if let (Some(id), Some(name)) = (meta.id, meta.name) {
                        if name.starts_with("delta_") && name.ends_with(".json") {
                            files.push(DriveFileRef { id, name });
                        }
                    }
                }
            }

            if let Some(next) = parsed.next_page_token.filter(|t| !t.is_empty()) {
                cursor = next;
                continue;
            }

            let new_token = parsed
                .new_start_page_token
                .filter(|t| !t.is_empty())
                .unwrap_or(cursor);
            files.sort_by(|a, b| a.name.cmp(&b.name));
            return Ok(DriveChangesBatch {
                files,
                new_start_page_token: new_token,
            });
        }
    }

    pub async fn list_attachment_files(
        &self,
        access_token: &str,
    ) -> Result<HashMap<String, String>, GoogleDriveError> {
        let mut map = HashMap::new();
        let mut page_token: Option<String> = None;

        loop {
            let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/files"))
                .map_err(|e| AppError::Internal(format!("Invalid Drive URL: {e}")))?;
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("spaces", "appDataFolder")
                    .append_pair("q", "name contains 'att_' and trashed = false")
                    .append_pair("pageSize", "1000")
                    .append_pair("fields", "nextPageToken,files(id,name)");
                if let Some(ref pt) = page_token {
                    q.append_pair("pageToken", pt);
                }
            }

            let res = self
                .http
                .get(url)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .send()
                .await
                .map_err(|e| format_reqwest_error("列出 Google Drive 附件索引失敗", &e))?;

            let status = res.status();
            let body = res
                .text()
                .await
                .map_err(|e| format_reqwest_error("讀取 Google Drive 附件索引失敗", &e))?;

            if status.as_u16() == 401 {
                return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                    &body,
                )));
            }
            if is_insufficient_scope_error(status.as_u16(), &body) {
                return Err(GoogleDriveError::Unauthorized(
                    MISSING_DRIVE_SCOPE_MSG.to_string(),
                ));
            }
            if !status.is_success() {
                return Err(GoogleDriveError::Other(AppError::Internal(format!(
                    "列出 Google Drive 附件索引失敗（HTTP {}）：{}",
                    status.as_u16(),
                    extract_google_error_message(&body)
                ))));
            }

            let list: DriveFilesListRes = serde_json::from_str(&body)
                .map_err(|e| AppError::Internal(format!("解析 Drive 附件索引失敗: {e}")))?;
            for f in list.files {
                if f.name.starts_with("att_") && f.name.ends_with(".mn01") {
                    map.entry(f.name).or_insert(f.id);
                }
            }

            match list.next_page_token.filter(|t| !t.is_empty()) {
                Some(next) => page_token = Some(next),
                None => break,
            }
        }

        Ok(map)
    }

    async fn download_file_bytes_once(
        &self,
        access_token: &str,
        file_id: &str,
    ) -> Result<Vec<u8>, GoogleDriveError> {
        let mut url = Url::parse(&format!("{GDRIVE_API_BASE}/files/{file_id}"))
            .map_err(|e| AppError::Internal(format!("Invalid Drive file URL: {e}")))?;
        url.query_pairs_mut().append_pair("alt", "media");

        let res = self
            .http
            .get(url)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .timeout(Duration::from_secs(180))
            .send()
            .await
            .map_err(|e| format_reqwest_error("下載 Google Drive 檔案連線失敗", &e))?;

        let status = res.status();
        if status.as_u16() == 401 {
            let body = res.text().await.unwrap_or_default();
            return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                &body,
            )));
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            if is_insufficient_scope_error(status.as_u16(), &body) {
                return Err(GoogleDriveError::Unauthorized(
                    MISSING_DRIVE_SCOPE_MSG.to_string(),
                ));
            }
            return Err(GoogleDriveError::Other(AppError::Internal(format!(
                "下載 Google Drive 檔案失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&body)
            ))));
        }

        let bytes = res
            .bytes()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Drive 檔案串流失敗", &e))?;
        Ok(bytes.to_vec())
    }

    pub async fn download_file_bytes(
        &self,
        access_token: &str,
        file_id: &str,
    ) -> Result<Vec<u8>, GoogleDriveError> {
        let backoffs_ms = [1000_u64, 2500_u64];
        for attempt in 0..=backoffs_ms.len() {
            match self.download_file_bytes_once(access_token, file_id).await {
                Ok(bytes) => return Ok(bytes),
                Err(ref err) if attempt < backoffs_ms.len() && is_transient_gdrive_error(err) => {
                    tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!()
    }

    async fn upload_app_data_file_multipart_once(
        &self,
        access_token: &str,
        filename: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<DriveFileRef, GoogleDriveError> {
        let boundary = format!("mynote_{}", Uuid::now_v7().simple());
        let body = build_multipart_related_body(&boundary, filename, content_type, data);

        let url = format!("{GDRIVE_UPLOAD_BASE}/files?uploadType=multipart&fields=id,name");
        let res = self
            .http
            .post(url)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(
                CONTENT_TYPE,
                format!("multipart/related; boundary={boundary}"),
            )
            .timeout(Duration::from_secs(120))
            .body(body)
            .send()
            .await
            .map_err(|e| format_reqwest_error("上傳 Google Drive 檔案連線失敗", &e))?;

        let status = res.status();
        let text = res
            .text()
            .await
            .map_err(|e| format_reqwest_error("讀取 Google Drive 上傳回應失敗", &e))?;

        if status.as_u16() == 401 {
            return Err(GoogleDriveError::Unauthorized(extract_google_error_message(
                &text,
            )));
        }
        if is_insufficient_scope_error(status.as_u16(), &text) {
            return Err(GoogleDriveError::Unauthorized(
                MISSING_DRIVE_SCOPE_MSG.to_string(),
            ));
        }
        if !status.is_success() {
            return Err(GoogleDriveError::Other(AppError::Internal(format!(
                "上傳 Google Drive 檔案失敗（HTTP {}）：{}",
                status.as_u16(),
                extract_google_error_message(&text)
            ))));
        }

        serde_json::from_str(&text)
            .map_err(|e| GoogleDriveError::Other(AppError::Internal(format!("解析上傳回應失敗: {e}"))))
    }

    async fn initiate_resumable_upload(
        &self,
        access_token: &str,
        filename: &str,
        content_type: &str,
        total_len: usize,
    ) -> Result<String, GoogleDriveError> {
        let meta = serde_json::json!({
            "name": filename,
            "parents": ["appDataFolder"],
        });
        let init_url = format!("{GDRIVE_UPLOAD_BASE}/files?uploadType=resumable&fields=id,name");
        let backoffs_ms = [1000_u64, 2500_u64, 5000_u64];

        for attempt in 0..=backoffs_ms.len() {
            let res = self
                .http
                .post(&init_url)
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(CONTENT_TYPE, "application/json; charset=UTF-8")
                .header("X-Upload-Content-Type", content_type)
                .header("X-Upload-Content-Length", total_len.to_string())
                .timeout(Duration::from_secs(60))
                .body(meta.to_string())
                .send()
                .await
                .map_err(|e| GoogleDriveError::Other(format_reqwest_error("建立 Google Drive 分段上傳失敗", &e)));

            match res {
                Ok(resp) => {
                    let status = resp.status();
                    if status.as_u16() == 401 {
                        let text = resp.text().await.unwrap_or_default();
                        return Err(GoogleDriveError::Unauthorized(
                            extract_google_error_message(&text),
                        ));
                    }
                    if status.is_success() {
                        if let Some(loc) = resp
                            .headers()
                            .get(reqwest::header::LOCATION)
                            .and_then(|v| v.to_str().ok())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            return Ok(loc.to_string());
                        }
                        return Err(GoogleDriveError::Other(AppError::Internal(
                            "Google Drive 分段上傳未回傳 Location URL".into(),
                        )));
                    }
                    let text = resp.text().await.unwrap_or_default();
                    if is_insufficient_scope_error(status.as_u16(), &text) {
                        return Err(GoogleDriveError::Unauthorized(
                            MISSING_DRIVE_SCOPE_MSG.to_string(),
                        ));
                    }
                    let err = GoogleDriveError::Other(AppError::Internal(format!(
                        "建立 Google Drive 分段上傳失敗（HTTP {}）：{}",
                        status.as_u16(),
                        extract_google_error_message(&text)
                    )));
                    if attempt < backoffs_ms.len() && is_transient_gdrive_error(&err) {
                        tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                        continue;
                    }
                    return Err(err);
                }
                Err(err) => {
                    if attempt < backoffs_ms.len() && is_transient_gdrive_error(&err) {
                        tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        unreachable!()
    }

    async fn upload_app_data_file_resumable(
        &self,
        access_token: &str,
        filename: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<DriveFileRef, GoogleDriveError> {
        let total = data.len();
        let session_uri = self
            .initiate_resumable_upload(access_token, filename, content_type, total)
            .await?;

        let backoffs_ms = [1000_u64, 2500_u64, 5000_u64];
        let mut offset = 0usize;

        while offset < total {
            let end = (offset + RESUMABLE_CHUNK_SIZE).min(total);
            let chunk = &data[offset..end];
            let content_range = format_content_range(offset, chunk.len(), total);

            let mut chunk_ok: Option<DriveFileRef> = None;
            let mut chunk_incomplete = false;

            for attempt in 0..=backoffs_ms.len() {
                let res = self
                    .http
                    .put(&session_uri)
                    .header(CONTENT_TYPE, content_type)
                    .header("Content-Range", &content_range)
                    .timeout(Duration::from_secs(180))
                    .body(chunk.to_vec())
                    .send()
                    .await
                    .map_err(|e| GoogleDriveError::Other(format_reqwest_error("上傳 Google Drive 分段連線失敗", &e)));

                match res {
                    Ok(resp) => {
                        let status = resp.status();
                        if status.as_u16() == 308 {
                            chunk_incomplete = true;
                            break;
                        }
                        if status.as_u16() == 401 {
                            let text = resp.text().await.unwrap_or_default();
                            return Err(GoogleDriveError::Unauthorized(
                                extract_google_error_message(&text),
                            ));
                        }
                        let text = resp
                            .text()
                            .await
                            .map_err(|e| GoogleDriveError::Other(format_reqwest_error("讀取 Google Drive 分段回應失敗", &e)));
                        match text {
                            Ok(body) if status.is_success() => {
                                let parsed: DriveFileRef = serde_json::from_str(&body).map_err(|e| {
                                    GoogleDriveError::Other(AppError::Internal(format!(
                                        "解析分段上傳回應失敗: {e}"
                                    )))
                                })?;
                                chunk_ok = Some(parsed);
                                break;
                            }
                            Ok(body) => {
                                if is_insufficient_scope_error(status.as_u16(), &body) {
                                    return Err(GoogleDriveError::Unauthorized(
                                        MISSING_DRIVE_SCOPE_MSG.to_string(),
                                    ));
                                }
                                let err = GoogleDriveError::Other(AppError::Internal(format!(
                                    "上傳 Google Drive 分段失敗（HTTP {}）：{}",
                                    status.as_u16(),
                                    extract_google_error_message(&body)
                                )));
                                if attempt < backoffs_ms.len() && is_transient_gdrive_error(&err) {
                                    tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt]))
                                        .await;
                                    continue;
                                }
                                return Err(err);
                            }
                            Err(err) => {
                                if attempt < backoffs_ms.len() && is_transient_gdrive_error(&err) {
                                    tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt]))
                                        .await;
                                    continue;
                                }
                                return Err(err);
                            }
                        }
                    }
                    Err(err) => {
                        if attempt < backoffs_ms.len() && is_transient_gdrive_error(&err) {
                            tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                            continue;
                        }
                        return Err(err);
                    }
                }
            }

            if let Some(done) = chunk_ok {
                return Ok(done);
            }
            if chunk_incomplete {
                offset = end;
                continue;
            }
        }

        Err(GoogleDriveError::Other(AppError::Internal(
            "Google Drive 分段上傳未收到完成回應".into(),
        )))
    }

    pub async fn upload_app_data_file(
        &self,
        access_token: &str,
        filename: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<DriveFileRef, GoogleDriveError> {
        if data.len() >= RESUMABLE_UPLOAD_THRESHOLD {
            return self
                .upload_app_data_file_resumable(access_token, filename, content_type, data)
                .await;
        }

        let backoffs_ms = [1000_u64, 2500_u64, 5000_u64];
        for attempt in 0..=backoffs_ms.len() {
            match self
                .upload_app_data_file_multipart_once(access_token, filename, content_type, data)
                .await
            {
                Ok(file_ref) => return Ok(file_ref),
                Err(ref err) if attempt < backoffs_ms.len() && is_transient_gdrive_error(err) => {
                    tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_pair_generates_valid_s256_challenge() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(verifier.len() >= 43);
        let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected);
    }

    #[test]
    fn google_auth_url_contains_pkce_and_appdata_scope() {
        let url_str = google_auth_url_for_scopes(
            "123.apps.googleusercontent.com",
            "http://127.0.0.1:43210/callback",
            "challenge_abc",
            "state_xyz",
            GOOGLE_SCOPES,
            None,
        )
        .unwrap();
        let parsed = Url::parse(&url_str).unwrap();
        let params: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params.get("client_id").map(String::as_str), Some("123.apps.googleusercontent.com"));
        assert_eq!(params.get("redirect_uri").map(String::as_str), Some("http://127.0.0.1:43210/callback"));
        assert_eq!(params.get("code_challenge").map(String::as_str), Some("challenge_abc"));
        assert_eq!(params.get("code_challenge_method").map(String::as_str), Some("S256"));
        assert_eq!(params.get("state").map(String::as_str), Some("state_xyz"));
        assert_eq!(params.get("access_type").map(String::as_str), Some("offline"));
        assert_eq!(
            params.get("scope").map(String::as_str),
            Some(GOOGLE_DRIVE_APPDATA_SCOPE)
        );
    }

    #[test]
    fn parse_oauth_callback_handles_valid_favicon_error_and_state_mismatch() {
        let valid = parse_oauth_callback_request(
            "GET /callback?code=auth_123&state=ok_state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert_eq!(valid, Some(Ok("auth_123".to_string())));

        let valid_with_scope = parse_oauth_callback_request(
            "GET /callback?code=auth_123&state=ok_state&scope=https://www.googleapis.com/auth/drive.appdata HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert_eq!(valid_with_scope, Some(Ok("auth_123".to_string())));

        let partial_scope = parse_oauth_callback_request(
            "GET /callback?code=auth_123&state=ok_state&scope=email+openid HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert_eq!(partial_scope, Some(Err(MISSING_DRIVE_SCOPE_MSG.to_string())));

        let favicon = parse_oauth_callback_request(
            "GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert_eq!(favicon, None);

        let mismatch = parse_oauth_callback_request(
            "GET /callback?code=auth_123&state=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert!(matches!(mismatch, Some(Err(_))));

        let denied = parse_oauth_callback_request(
            "GET /callback?error=access_denied&state=ok_state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "ok_state",
        )
        .unwrap();
        assert_eq!(
            denied,
            Some(Err("使用者已取消 Google 帳號授權".to_string()))
        );
    }

    #[test]
    fn scope_helpers_detect_drive_appdata_and_403_errors() {
        assert!(scope_contains_drive_appdata(
            "openid https://www.googleapis.com/auth/drive.appdata email"
        ));
        assert!(!scope_contains_drive_appdata("openid email"));

        assert!(is_insufficient_scope_error(
            403,
            r#"{"error":{"code":403,"message":"Request had insufficient authentication scopes."}}"#
        ));
        assert!(!is_insufficient_scope_error(
            403,
            r#"{"error":{"code":403,"message":"Rate Limit Exceeded"}}"#
        ));
        assert!(!is_insufficient_scope_error(
            401,
            "Request had insufficient authentication scopes."
        ));
    }

    #[test]
    fn multipart_body_and_drive_query_escaping_are_valid() {
        let body = build_multipart_related_body(
            "b123",
            "vault.json",
            "application/json",
            br#"{"ok":true}"#,
        );
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("--b123\r\n"));
        assert!(text.contains(r#""name":"vault.json""#));
        assert!(text.contains(r#""appDataFolder""#));
        assert!(text.contains(r#"{"ok":true}"#));
        assert!(text.ends_with("--b123--\r\n"));

        assert_eq!(escape_drive_query_literal("a'b\\c"), "a\\'b\\\\c");
    }

    #[test]
    fn content_range_and_transient_error_helpers_work() {
        assert_eq!(
            format_content_range(0, 4_194_304, 10_000_000),
            "bytes 0-4194303/10000000"
        );
        assert_eq!(
            format_content_range(4_194_304, 1_805_696, 6_000_000),
            "bytes 4194304-5999999/6000000"
        );

        let timeout_err = GoogleDriveError::Other(AppError::Internal(
            "上傳 Google Drive 檔案連線失敗: operation timed out".into(),
        ));
        assert!(is_transient_gdrive_error(&timeout_err));

        let http_503 = GoogleDriveError::Other(AppError::Internal(
            "上傳 Google Drive 檔案失敗（HTTP 503）：Service Unavailable".into(),
        ));
        assert!(is_transient_gdrive_error(&http_503));

        let unauth = GoogleDriveError::Unauthorized("invalid_grant".into());
        assert!(!is_transient_gdrive_error(&unauth));

        let invalid = GoogleDriveError::Other(AppError::InvalidInput("bad input".into()));
        assert!(!is_transient_gdrive_error(&invalid));
    }
}
