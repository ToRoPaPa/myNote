//! User-initiated OCR of one rendered PDF page via Drive's Docs conversion.
use super::gdrive::{self, GoogleDriveClient, GoogleDriveError};
use super::payload::{decrypt_secret_string, encrypt_secret_string};
use super::{
    current_session, get_or_create_device_id, map_gdrive_err, request_google_tokens,
    with_google_auth, SyncProvider, VaultSession,
};
use crate::commands::{lock_db, AppState};
use crate::db::Database;
use crate::error::AppError;
use crate::models::{CreateNoteInput, Note};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) const KEY_OCR_REFRESH: &str = "ocr.google.refresh_enc";
const AAD: &[u8] = b"mynote-google-ocr-refresh-v1";
const FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

#[derive(Serialize)]
pub struct OcrResult {
    note: Note,
    warning: Option<String>,
}

fn source_url(note_id: &str, attachment_id: &str, page: u32) -> String {
    format!("mynote://pdf/{note_id}/{attachment_id}/{page}")
}

pub fn cached_note(
    db: &Database,
    attachment_id: &str,
    page: u32,
) -> Result<Option<Note>, AppError> {
    let att = db.get_attachment(attachment_id)?;
    if att.mime_type != "application/pdf" || page == 0 {
        return Err(AppError::InvalidInput("請選取有效的 PDF 頁面".into()));
    }
    let id: Option<String> = db.conn.query_row(
        "SELECT id FROM notes WHERE source_url=?1 AND deleted_at IS NULL AND is_trashed=0 ORDER BY created_at,id LIMIT 1",
        [source_url(&att.note_id, attachment_id, page)], |r| r.get(0),
    ).optional()?;
    id.map(|id| db.get_note(&id)).transpose()
}

fn session_matches(state: &AppState, original: &VaultSession) -> Result<(), AppError> {
    let current = current_session(state)?;
    if current.provider != SyncProvider::GoogleDrive
        || current.dek != original.dek
        || current.google_client_id != original.google_client_id
        || current.account_email != original.account_email
    {
        return Err(AppError::InvalidInput(
            "Google 同步帳號已變更，請重新辨識".into(),
        ));
    }
    Ok(())
}

fn network_error(e: reqwest::Error) -> AppError {
    AppError::Internal(format!("Google OCR 連線失敗：{}", e.without_url()))
}

#[derive(Deserialize)]
struct About {
    user: DriveUser,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveUser {
    permission_id: String,
}

async fn account_id(client: &GoogleDriveClient, token: &str) -> Result<String, GoogleDriveError> {
    let res = client
        .http
        .get(format!("{}/about", gdrive::GDRIVE_API_BASE))
        .query(&[("fields", "user(permissionId)")])
        .bearer_auth(token)
        .send()
        .await
        .map_err(network_error)?;
    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(GoogleDriveError::Unauthorized("Google 授權已過期".into()));
    }
    let body = res
        .error_for_status()
        .map_err(network_error)?
        .text()
        .await
        .map_err(network_error)?;
    let about: About = serde_json::from_str(&body)
        .map_err(|_| AppError::Internal("無法確認 Google 帳號".into()))?;
    Ok(about.user.permission_id)
}

async fn ocr_token(
    app: &tauri::AppHandle,
    state: &AppState,
    client: &GoogleDriveClient,
    sess: &VaultSession,
) -> Result<String, AppError> {
    let cid = sess
        .google_client_id
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("請先設定 Google Drive 同步帳號".into()))?;
    let secret = sess.google_client_secret.as_deref();
    let expected = with_google_auth(state, client, |c, token| async move {
        account_id(c, &token).await
    })
    .await
    .map_err(map_gdrive_err)?;
    let cached = lock_db(state)?.get_sync_state(KEY_OCR_REFRESH)?;
    if let Some(rt) = cached.and_then(|s| decrypt_secret_string(&sess.dek, AAD, &s).ok()) {
        match client.refresh_access_token(cid, secret, &rt).await {
            Ok(t)
                if t.scope
                    .as_deref()
                    .is_none_or(|s| s.split_whitespace().any(|w| w == FILE_SCOPE)) =>
            {
                if account_id(client, &t.access_token)
                    .await
                    .map_err(map_gdrive_err)?
                    == expected
                {
                    if let Some(rotated) = t.refresh_token {
                        session_matches(state, sess)?;
                        lock_db(state)?.set_sync_state(
                            KEY_OCR_REFRESH,
                            &encrypt_secret_string(&sess.dek, AAD, &rotated)?,
                        )?;
                    }
                    return Ok(t.access_token);
                }
            }
            Err(GoogleDriveError::Unauthorized(_)) | Ok(_) => {}
            Err(e) => return Err(map_gdrive_err(e)),
        }
    }
    let scopes = format!("{} {FILE_SCOPE}", gdrive::GOOGLE_DRIVE_APPDATA_SCOPE);
    let tokens = request_google_tokens(
        app,
        client,
        cid,
        secret,
        &scopes,
        sess.account_email.as_deref().filter(|s| s.contains('@')),
    )
    .await?;
    if !tokens
        .scope
        .as_deref()
        .is_some_and(|s| s.split_whitespace().any(|w| w == FILE_SCOPE))
    {
        return Err(AppError::InvalidInput(
            "需要授權 myNote 建立及刪除自己的暫存 Google 文件才能辨識".into(),
        ));
    }
    if account_id(client, &tokens.access_token)
        .await
        .map_err(map_gdrive_err)?
        != expected
    {
        return Err(AppError::InvalidInput(
            "請使用目前連結 myNote 的同一個 Google 帳號".into(),
        ));
    }
    session_matches(state, sess)?;
    if let Some(rt) = tokens.refresh_token {
        lock_db(state)?.set_sync_state(
            KEY_OCR_REFRESH,
            &encrypt_secret_string(&sess.dek, AAD, &rt)?,
        )?;
    }
    Ok(tokens.access_token)
}

#[derive(Deserialize)]
struct FileId {
    id: String,
}

async fn delete_temp(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    id: &str,
) -> Result<(), AppError> {
    let res = http
        .delete(format!("{api}/files/{id}"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(network_error)?;
    if res.status() != reqwest::StatusCode::NOT_FOUND {
        res.error_for_status().map_err(network_error)?;
    }
    Ok(())
}

// Also recovers a temporary document left by a crash or a lost upload response.
// Only this installation's private marker is selected, never a filename match.
async fn cleanup_previous(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    device: &str,
) -> Result<(), AppError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FileList {
        files: Vec<FileId>,
        next_page_token: Option<String>,
    }
    let query = format!(
        "trashed = false and appProperties has {{ key='mynoteOcrDevice' and value='{}' }}",
        gdrive::escape_drive_query_literal(device)
    );
    let mut page_token = None;
    let mut files = Vec::new();
    loop {
        let mut request = http.get(format!("{api}/files")).bearer_auth(token).query(&[
            ("q", query.as_str()),
            ("fields", "files(id),nextPageToken"),
            ("spaces", "drive"),
        ]);
        if let Some(cursor) = page_token {
            request = request.query(&[("pageToken", cursor)]);
        }
        let res = request
            .send()
            .await
            .map_err(network_error)?
            .error_for_status()
            .map_err(network_error)?;
        let list: FileList = serde_json::from_slice(&res.bytes().await.map_err(network_error)?)
            .map_err(|_| AppError::Internal("無法讀取 Google OCR 暫存文件清單".into()))?;
        files.extend(list.files);
        page_token = list.next_page_token;
        if page_token.is_none() {
            break;
        }
    }
    for file in files {
        delete_temp(http, api, token, &file.id).await?;
    }
    Ok(())
}

async fn convert_page(
    http: &reqwest::Client,
    api: &str,
    upload: &str,
    token: &str,
    device: &str,
    jpeg: &[u8],
) -> Result<(String, Option<String>), AppError> {
    cleanup_previous(http, api, token, device).await?;
    let boundary = uuid::Uuid::now_v7().simple().to_string();
    let name = format!("myNote OCR {boundary}");
    let meta = json!({"name":name,"mimeType":"application/vnd.google-apps.document","appProperties":{"mynoteOcrDevice":device}});
    let body = gdrive::multipart_with_metadata(&boundary, &meta, "image/jpeg", jpeg);
    let res = http
        .post(format!("{upload}/files"))
        .query(&[("uploadType", "multipart"), ("fields", "id")])
        .bearer_auth(token)
        .header(
            "Content-Type",
            format!("multipart/related; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .map_err(network_error)?
        .error_for_status()
        .map_err(network_error)?;
    let file: FileId = serde_json::from_slice(&res.bytes().await.map_err(network_error)?)
        .map_err(|_| AppError::Internal("Google 未回傳暫存文件 ID".into()))?;
    let exported = async {
        http.get(format!("{api}/files/{}/export", file.id))
            .query(&[("mimeType", "text/plain")])
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    }
    .await
    .map_err(network_error);
    let warning = delete_temp(http, api, token, &file.id)
        .await
        .err()
        .map(|_| format!("暫存文件「{name}」尚未刪除，下次使用 Google 辨識時會再清理。"));
    let text = exported
        .map_err(|e| AppError::Internal(format!("{e} {}", warning.as_deref().unwrap_or(""))))?;
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "Google 未辨識到文字。{}",
            warning.as_deref().unwrap_or("")
        )));
    }
    Ok((text.into(), warning))
}

fn save_result(db: &mut Database, id: &str, page: u32, text: &str) -> Result<Note, AppError> {
    if let Some(existing) = cached_note(db, id, page)? {
        return Ok(existing);
    }
    let att = db.get_attachment(id)?;
    let parent = db.get_note(&att.note_id)?;
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    db.create_note(CreateNoteInput {
        notebook_id: parent.notebook_id,
        title: Some(format!("{} · 第 {page} 頁 OCR", att.filename)),
        content_html: Some(format!(
            "<p>{}</p>",
            escaped.lines().collect::<Vec<_>>().join("<br>")
        )),
        content_plain: Some(text.into()),
        source_url: Some(source_url(&att.note_id, id, page)),
        ..Default::default()
    })
}

pub async fn recognize_page(
    app: &tauri::AppHandle,
    state: &AppState,
    id: &str,
    page: u32,
    jpeg: &[u8],
) -> Result<OcrResult, AppError> {
    let _guard = state.ocr_lock.lock().await;
    if let Some(note) = cached_note(&*lock_db(state)?, id, page)? {
        return Ok(OcrResult {
            note,
            warning: None,
        });
    }
    if !jpeg.starts_with(&[0xff, 0xd8, 0xff]) || jpeg.len() > 2_000_000 {
        return Err(AppError::InvalidInput(
            "OCR 頁面影像須為 2 MB 以內的 JPEG".into(),
        ));
    }
    let sess = current_session(state).map_err(|_| {
        AppError::InvalidInput("請先在雲端同步設定連結並解鎖 Google Drive 帳號".into())
    })?;
    if sess.provider != SyncProvider::GoogleDrive {
        return Err(AppError::InvalidInput(
            "此功能需要已連結的 Google Drive 同步帳號".into(),
        ));
    }
    session_matches(state, &sess)?;
    let client = GoogleDriveClient::new()?;
    let token = ocr_token(app, state, &client, &sess).await?;
    session_matches(state, &sess)?;
    let device = get_or_create_device_id(&mut *lock_db(state)?)?;
    let (text, warning) = convert_page(
        &client.http,
        gdrive::GDRIVE_API_BASE,
        gdrive::GDRIVE_UPLOAD_BASE,
        &token,
        &device,
        jpeg,
    )
    .await?;
    let note = save_result(&mut *lock_db(state)?, id, page, &text)?;
    state.trigger_sync_soon();
    Ok(OcrResult { note, warning })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    #[test]
    fn cached_page_is_searchable_and_preserves_user_edits() {
        let mut db = Database::open_in_memory().unwrap();
        let parent = db.create_note(CreateNoteInput::default()).unwrap();
        let pdf = db
            .insert_or_get_attachment(
                &parent.id,
                &"a".repeat(64),
                "文獻.pdf",
                "application/pdf",
                3,
                "file",
            )
            .unwrap();
        let note = save_result(&mut db, &pdf.id, 2, "辨識測試 <A&B>\nEnglish text").unwrap();
        assert!(note.content_html.contains("&lt;A&amp;B&gt;<br>English"));
        assert_eq!(note.source_url, Some(source_url(&parent.id, &pdf.id, 2)));
        assert_eq!(
            db.search_notes("辨識測試", false, None, 5).unwrap()[0].note_id,
            note.id
        );
        assert_eq!(save_result(&mut db, &pdf.id, 2, "other").unwrap(), note);
        assert!(cached_note(&db, &pdf.id, 1).unwrap().is_none());
    }

    async fn mock_conversion(
        export_status: u16,
        delete_status: u16,
    ) -> Result<(String, Option<String>), AppError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for (method, path, status, response) in [
                ("GET", "/files?", 200, r#"{"files":[{"id":"previous"}]}"#),
                ("DELETE", "/files/previous ", 204, ""),
                (
                    "POST",
                    "/files?uploadType=multipart",
                    200,
                    r#"{"id":"created"}"#,
                ),
                (
                    "GET",
                    "/files/created/export?",
                    export_status,
                    "繁中 English",
                ),
                ("DELETE", "/files/created ", delete_status, ""),
            ] {
                let (socket, _) = listener.accept().await.unwrap();
                let mut request = BufReader::new(socket);
                let mut line = String::new();
                request.read_line(&mut line).await.unwrap();
                assert!(line.starts_with(&format!("{method} {path}")), "{line}");
                let mut length = 0;
                loop {
                    line.clear();
                    request.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                request.read_exact(&mut body).await.unwrap();
                if method == "POST" {
                    let data = String::from_utf8_lossy(&body);
                    assert!(data.contains("application/vnd.google-apps.document"));
                    assert!(data.contains("mynoteOcrDevice"));
                    assert!(data.contains("image/jpeg"));
                    assert!(data.contains("page pixels"));
                    assert!(!data.contains("appDataFolder"));
                }
                let reply = format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len());
                request.get_mut().write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let result = convert_page(
            &client,
            &base,
            &base,
            "mock-token",
            "device",
            b"page pixels",
        )
        .await;
        server.await.unwrap();
        result
    }

    #[tokio::test]
    async fn conversion_exports_text_and_deletes_owned_temp_docs() {
        let (text, warning) = mock_conversion(200, 204).await.unwrap();
        assert_eq!(text, "繁中 English");
        assert!(warning.is_none());
    }

    #[tokio::test]
    async fn cleanup_runs_on_export_failure_and_reports_deletion_failure() {
        assert!(mock_conversion(503, 204).await.is_err());
        let (text, warning) = mock_conversion(200, 503).await.unwrap();
        assert_eq!(text, "繁中 English");
        assert!(warning.unwrap().contains("尚未刪除"));
    }
}
