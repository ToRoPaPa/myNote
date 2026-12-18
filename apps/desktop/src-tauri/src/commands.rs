use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, State};
use tokio::sync::{Mutex as AsyncMutex, Notify, Semaphore};

use crate::attachments::{
    canonical_media_url, cleanup_orphan_files, guess_mime_type, read_blob, write_blob_if_missing,
};
use crate::clipper;
use crate::crypto::sha256_hex;
use crate::db::Database;
use crate::error::AppError;
use crate::importer;
use crate::models::{
    AppPreferences, AppStatus, Attachment, AttachmentWithUrl, CleanupReport, CreateNoteInput,
    CreateNotebookInput, CreateTagInput, DetectedUpnoteBackup, EnexImportReport, FetchedWebPage,
    GoogleOAuthConfigStatus, GoogleOAuthConnectResult, LocalizedImageResult, Note, NoteFilter,
    NoteListItem, NoteRevision, Notebook, RemoteVaultCheck, SearchHit, SyncRunSummary, SyncStatus,
    Tag, UpdateAppPreferencesInput, UpdateCheckResult, UpdateNoteInput, UpdateNotebookInput,
    UpdateTagInput, UpnxImportReport, VaultSetupResult,
};
use crate::security;
use crate::sync::{self, PendingGoogleAuth, VaultSession};
use crate::updater;

pub struct AppState {
    pub db: Mutex<Database>,
    pub session: Mutex<Option<VaultSession>>,
    pub pending_google_auth: Mutex<Option<PendingGoogleAuth>>,
    pub attachments_dir: PathBuf,
    pub is_syncing: AtomicBool,
    pub is_quitting: AtomicBool,
    pub tray_ready: AtomicBool,
    pub sync_lock: AsyncMutex<()>,
    pub ocr_lock: AsyncMutex<()>,
    pub sync_notify: Arc<Notify>,
}

impl AppState {
    pub fn new(db: Database, attachments_dir: PathBuf) -> Self {
        Self {
            db: Mutex::new(db),
            session: Mutex::new(None),
            pending_google_auth: Mutex::new(None),
            attachments_dir,
            is_syncing: AtomicBool::new(false),
            is_quitting: AtomicBool::new(false),
            tray_ready: AtomicBool::new(false),
            sync_lock: AsyncMutex::new(()),
            ocr_lock: AsyncMutex::new(()),
            sync_notify: Arc::new(Notify::new()),
        }
    }

    pub fn trigger_sync_soon(&self) {
        self.sync_notify.notify_one();
    }
}

pub(crate) fn lock_db<'a>(state: &'a AppState) -> Result<std::sync::MutexGuard<'a, Database>, AppError> {
    state
        .db
        .lock()
        .map_err(|_| AppError::Internal("Database mutex poisoned".into()))
}

fn to_attachment_with_url(attachment: Attachment) -> AttachmentWithUrl {
    let media_url = canonical_media_url(&attachment.sha256);
    AttachmentWithUrl {
        attachment,
        media_url,
    }
}

fn persist_attachment_for_note(
    state: &AppState,
    note_id: &str,
    filename: &str,
    mime_hint: Option<&str>,
    data: &[u8],
) -> Result<AttachmentWithUrl, AppError> {
    if data.is_empty() {
        return Err(AppError::InvalidInput("Attachment cannot be empty".into()));
    }
    let clean_name = std::path::Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment")
        .to_string();

    let sha256 = sha256_hex(data).to_lowercase();
    let mime_type = mime_hint
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "application/octet-stream")
        .map(str::to_string)
        .unwrap_or_else(|| guess_mime_type(&clean_name, data));

    let blob_path = write_blob_if_missing(&state.attachments_dir, &sha256, data)?;
    let size_bytes = i64::try_from(data.len())
        .map_err(|_| AppError::InvalidInput("Attachment size overflows i64".into()))?;

    let attachment = {
        let mut db = lock_db(state)?;
        db.insert_or_get_attachment(
            note_id,
            &sha256,
            &clean_name,
            &mime_type,
            size_bytes,
            &blob_path.to_string_lossy(),
        )?
    };
    state.trigger_sync_soon();
    Ok(to_attachment_with_url(attachment))
}

#[tauri::command]
pub fn get_app_status(state: State<'_, AppState>) -> Result<AppStatus, AppError> {
    let vault_unlocked = state
        .session
        .lock()
        .map_err(|_| AppError::Internal("Session mutex poisoned".into()))?
        .is_some();
    let db = lock_db(&state)?;
    db.get_app_status(vault_unlocked)
}

#[tauri::command]
pub fn list_notebooks(state: State<'_, AppState>) -> Result<Vec<Notebook>, AppError> {
    let db = lock_db(&state)?;
    db.list_notebooks()
}

#[tauri::command]
pub fn create_notebook(
    state: State<'_, AppState>,
    input: CreateNotebookInput,
) -> Result<Notebook, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.create_notebook(input)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub async fn merge_notes(
    state: State<'_, AppState>,
    note_ids: Vec<String>,
    keep_originals: Option<bool>,
) -> Result<Note, AppError> {
    for id in &note_ids {
        sync::download_note_attachments(&state, id).await?;
    }
    let note = lock_db(&state)?.merge_notes(
        &note_ids,
        &state.attachments_dir,
        keep_originals.unwrap_or(true),
    )?;
    state.trigger_sync_soon();
    Ok(note)
}

#[tauri::command]
pub fn update_notebook(
    state: State<'_, AppState>,
    input: UpdateNotebookInput,
) -> Result<Notebook, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.update_notebook(input)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn delete_notebook(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.delete_notebook(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn list_notes(
    state: State<'_, AppState>,
    filter: Option<NoteFilter>,
) -> Result<Vec<NoteListItem>, AppError> {
    let db = lock_db(&state)?;
    db.list_notes(filter.unwrap_or_default())
}

#[tauri::command]
pub fn get_note(state: State<'_, AppState>, id: String) -> Result<Note, AppError> {
    let db = lock_db(&state)?;
    db.get_note(&id)
}

#[tauri::command]
pub fn create_note(
    state: State<'_, AppState>,
    input: Option<CreateNoteInput>,
) -> Result<Note, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.create_note(input.unwrap_or_default())?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn update_note(state: State<'_, AppState>, input: UpdateNoteInput) -> Result<Note, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.update_note(input)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn trash_note(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.trash_note(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn restore_note(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.restore_note(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn delete_note_permanently(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.delete_note_permanently(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> Result<Vec<Tag>, AppError> {
    let db = lock_db(&state)?;
    db.list_tags()
}

#[tauri::command]
pub fn create_tag(state: State<'_, AppState>, input: CreateTagInput) -> Result<Tag, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.create_tag(input)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn rename_tag(state: State<'_, AppState>, input: UpdateTagInput) -> Result<Tag, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.rename_tag(input)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn delete_tag(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.delete_tag(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn set_note_tags(
    state: State<'_, AppState>,
    note_id: String,
    tag_ids: Vec<String>,
) -> Result<Note, AppError> {
    let out = {
        let mut db = lock_db(&state)?;
        db.set_note_tags(&note_id, tag_ids)?
    };
    state.trigger_sync_soon();
    Ok(out)
}

#[tauri::command]
pub fn list_note_revisions(
    state: State<'_, AppState>,
    note_id: String,
) -> Result<Vec<NoteRevision>, AppError> {
    let db = lock_db(&state)?;
    db.list_note_revisions(&note_id)
}

#[tauri::command]
pub fn create_note_revision(
    state: State<'_, AppState>,
    note_id: String,
) -> Result<NoteRevision, AppError> {
    let mut db = lock_db(&state)?;
    db.create_note_revision(&note_id)
}

#[tauri::command]
pub fn search_notes(
    state: State<'_, AppState>,
    query: String,
    include_trashed: Option<bool>,
    notebook_id: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<SearchHit>, AppError> {
    let db = lock_db(&state)?;
    db.search_notes(
        &query,
        include_trashed.unwrap_or(false),
        notebook_id.as_deref(),
        limit.unwrap_or(50),
    )
}

// -----------------------------------------------------------------------------
// Attachments & Web Clipper
// -----------------------------------------------------------------------------

#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn read_clipboard_image(app: AppHandle) -> Result<tauri::ipc::Response, AppError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.request_image(move |_, image| {
            let result = match image {
                Some(image) => image.save_to_bufferv("png", &[]).map_err(|err| {
                    AppError::Internal(format!("無法讀取剪貼簿圖片：{err}"))
                }),
                None => Ok(Vec::new()),
            };
            let _ = sender.send(result);
        });
    })
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let bytes = tokio::time::timeout(std::time::Duration::from_secs(5), receiver)
        .await
        .map_err(|_| AppError::Internal("等待剪貼簿圖片逾時".into()))?
        .map_err(|err| AppError::Internal(err.to_string()))??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn save_attachment_bytes(
    state: State<'_, AppState>,
    note_id: String,
    filename: String,
    mime_type: Option<String>,
    data: Vec<u8>,
) -> Result<AttachmentWithUrl, AppError> {
    persist_attachment_for_note(&state, &note_id, &filename, mime_type.as_deref(), &data)
}

#[tauri::command]
pub fn save_attachment_from_path(
    state: State<'_, AppState>,
    note_id: String,
    file_path: String,
) -> Result<AttachmentWithUrl, AppError> {
    let path = PathBuf::from(&file_path);
    let data = std::fs::read(&path)?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment");
    persist_attachment_for_note(&state, &note_id, filename, None, &data)
}

#[tauri::command]
pub fn list_note_attachments(
    state: State<'_, AppState>,
    note_id: String,
) -> Result<Vec<AttachmentWithUrl>, AppError> {
    let db = lock_db(&state)?;
    let items = db.list_note_attachments(&note_id)?;
    Ok(items.into_iter().map(to_attachment_with_url).collect())
}

#[tauri::command]
pub fn delete_attachment(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    {
        let mut db = lock_db(&state)?;
        db.delete_attachment(&id)?;
    }
    state.trigger_sync_soon();
    Ok(())
}

#[tauri::command]
pub fn export_attachment_to_path(
    state: State<'_, AppState>,
    id: String,
    target_path: String,
) -> Result<(), AppError> {
    let sha256 = {
        let db = lock_db(&state)?;
        db.get_attachment(&id)?.sha256
    };
    let bytes = read_blob(&state.attachments_dir, &sha256)?;
    std::fs::write(target_path, bytes)?;
    Ok(())
}

#[tauri::command]
pub fn cleanup_orphan_attachments(state: State<'_, AppState>) -> Result<CleanupReport, AppError> {
    let active_hashes = {
        let db = lock_db(&state)?;
        db.list_active_attachment_hashes()?
    };
    cleanup_orphan_files(&state.attachments_dir, &active_hashes)
}

#[tauri::command]
pub async fn fetch_web_page(url: String) -> Result<FetchedWebPage, AppError> {
    clipper::fetch_web_page(&url).await
}

#[tauri::command]
pub async fn localize_remote_images(
    state: State<'_, AppState>,
    note_id: String,
    urls: Vec<String>,
    referer: Option<String>,
) -> Result<Vec<LocalizedImageResult>, AppError> {
    let sem = Arc::new(Semaphore::new(4));
    let mut handles = Vec::with_capacity(urls.len().min(60));

    for raw_url in urls.into_iter().take(60) {
        let permit = Arc::clone(&sem);
        let ref_copy = referer.clone();
        handles.push(tokio::spawn(async move {
            let _guard = permit.acquire_owned().await.ok()?;
            let (filename, mime, bytes) =
                clipper::download_remote_image(&raw_url, ref_copy.as_deref())
                    .await
                    .ok()?;
            Some((raw_url, filename, mime, bytes))
        }));
    }

    let mut downloaded = Vec::new();
    for handle in handles {
        if let Ok(Some(item)) = handle.await {
            downloaded.push(item);
        }
    }

    let mut results = Vec::new();
    for (original_url, filename, mime, bytes) in downloaded {
        if let Ok(attachment) =
            persist_attachment_for_note(&state, &note_id, &filename, Some(&mime), &bytes)
        {
            results.push(LocalizedImageResult {
                original_url,
                attachment,
            });
        }
    }

    Ok(results)
}

// -----------------------------------------------------------------------------
// Cloud E2EE Vault & Sync Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn get_sync_status(state: State<'_, AppState>) -> Result<SyncStatus, AppError> {
    sync::read_sync_status(&state)
}

#[tauri::command]
pub async fn check_remote_vault(server_url: String) -> Result<RemoteVaultCheck, AppError> {
    sync::check_remote_vault(&server_url).await
}

#[tauri::command]
pub async fn setup_cloud_vault(
    state: State<'_, AppState>,
    server_url: String,
    setup_token: String,
    master_password: String,
) -> Result<VaultSetupResult, AppError> {
    let res = sync::setup_cloud_vault(&state, &server_url, &setup_token, &master_password).await?;
    state.trigger_sync_soon();
    Ok(res)
}

#[tauri::command]
pub async fn login_cloud_vault(
    state: State<'_, AppState>,
    server_url: String,
    master_password: String,
    device_name: Option<String>,
) -> Result<SyncStatus, AppError> {
    let res = sync::login_cloud_vault(&state, &server_url, &master_password, device_name).await?;
    state.trigger_sync_soon();
    Ok(res)
}

#[tauri::command]
pub fn unlock_local_vault(
    state: State<'_, AppState>,
    master_password: String,
) -> Result<SyncStatus, AppError> {
    let res = sync::unlock_local_vault(&state, &master_password)?;
    state.trigger_sync_soon();
    Ok(res)
}

#[tauri::command]
pub fn lock_vault(state: State<'_, AppState>) -> Result<SyncStatus, AppError> {
    sync::lock_vault(&state)
}

#[tauri::command]
pub async fn disconnect_cloud_sync(state: State<'_, AppState>) -> Result<SyncStatus, AppError> {
    sync::disconnect_cloud_sync(&state).await
}

#[tauri::command]
pub fn set_auto_sync(state: State<'_, AppState>, enabled: bool) -> Result<SyncStatus, AppError> {
    let res = sync::set_auto_sync(&state, enabled)?;
    if enabled {
        state.trigger_sync_soon();
    }
    Ok(res)
}

#[tauri::command]
pub fn set_remember_unlock(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<SyncStatus, AppError> {
    sync::set_remember_unlock(&state, enabled)
}

#[tauri::command]
pub async fn sync_now(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SyncRunSummary, AppError> {
    let app_for_progress = app.clone();
    let cb: sync::SyncProgressCallback = Arc::new(move |ev| {
        let _ = app_for_progress.emit("sync-progress", &ev);
    });
    let summary = sync::run_sync_once_with_progress(&state, Some(cb)).await?;
    let _ = app.emit("sync-updated", &summary);
    Ok(summary)
}

#[tauri::command]
pub async fn download_note_attachments(
    state: State<'_, AppState>,
    note_id: String,
) -> Result<usize, AppError> {
    sync::download_note_attachments(&state, &note_id).await
}

#[tauri::command]
pub fn get_pdf_ocr(state: State<'_, AppState>, attachment_id: String, page: u32) -> Result<Option<Note>, AppError> {
    let db = lock_db(&state)?;
    sync::ocr::cached_note(&db, &attachment_id, page)
}

#[tauri::command]
pub async fn google_ocr_pdf_page(
    app: AppHandle,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<sync::ocr::OcrResult, AppError> {
    let id = request.headers().get("x-pdf-attachment").and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::InvalidInput("缺少 PDF 附件 ID".into()))?;
    let page = request.headers().get("x-pdf-page").and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok()).ok_or_else(|| AppError::InvalidInput("無效的 PDF 頁碼".into()))?;
    let tauri::ipc::InvokeBody::Raw(jpeg) = request.body() else {
        return Err(AppError::InvalidInput("缺少 OCR 頁面影像".into()));
    };
    sync::ocr::recognize_page(&app, &state, id, page, jpeg).await
}

#[tauri::command]
pub fn get_google_oauth_config(
    state: State<'_, AppState>,
) -> Result<GoogleOAuthConfigStatus, AppError> {
    sync::get_google_oauth_config(&state)
}

#[tauri::command]
pub async fn reauthorize_google_drive(app: AppHandle, state: State<'_, AppState>) -> Result<(), AppError> {
    sync::reauthorize_google_drive(&app, &state).await
}

#[tauri::command]
pub async fn google_oauth_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    custom_client_id: Option<String>,
    custom_client_secret: Option<String>,
) -> Result<GoogleOAuthConnectResult, AppError> {
    sync::google_oauth_connect(&app, &state, custom_client_id, custom_client_secret).await
}

#[tauri::command]
pub async fn setup_google_drive_vault(
    state: State<'_, AppState>,
    master_password: String,
) -> Result<VaultSetupResult, AppError> {
    let res = sync::setup_google_drive_vault(&state, &master_password).await?;
    state.trigger_sync_soon();
    Ok(res)
}

#[tauri::command]
pub async fn login_google_drive_vault(
    state: State<'_, AppState>,
    master_password: String,
) -> Result<SyncStatus, AppError> {
    let res = sync::login_google_drive_vault(&state, &master_password).await?;
    state.trigger_sync_soon();
    Ok(res)
}

// -----------------------------------------------------------------------------
// App Preferences & Local App Lock
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn get_app_preferences(state: State<'_, AppState>) -> Result<AppPreferences, AppError> {
    let db = lock_db(&state)?;
    security::read_app_preferences(&db)
}

#[tauri::command]
pub fn update_app_preferences(
    state: State<'_, AppState>,
    input: UpdateAppPreferencesInput,
) -> Result<AppPreferences, AppError> {
    let mut db = lock_db(&state)?;
    security::write_app_preferences(&mut db, input)
}

#[tauri::command]
pub fn set_app_lock_passcode(
    state: State<'_, AppState>,
    current_passcode: Option<String>,
    new_passcode: String,
) -> Result<AppPreferences, AppError> {
    let mut db = lock_db(&state)?;
    security::set_app_lock_passcode(&mut db, current_passcode.as_deref(), &new_passcode)
}

#[tauri::command]
pub fn clear_app_lock_passcode(
    state: State<'_, AppState>,
    current_passcode: String,
) -> Result<AppPreferences, AppError> {
    let mut db = lock_db(&state)?;
    security::clear_app_lock_passcode(&mut db, &current_passcode)
}

#[tauri::command]
pub fn verify_app_lock_passcode(
    state: State<'_, AppState>,
    passcode: String,
) -> Result<bool, AppError> {
    let db = lock_db(&state)?;
    security::verify_app_lock_passcode(&db, &passcode)
}

#[tauri::command]
pub async fn import_upnx_backup(
    app: AppHandle,
    file_path: String,
) -> Result<UpnxImportReport, AppError> {
    importer::import_upnx_backup(app, file_path).await
}

#[tauri::command]
pub async fn import_enex_file(
    app: AppHandle,
    file_path: String,
    default_notebook_id: Option<String>,
    use_filename_as_notebook: bool,
) -> Result<EnexImportReport, AppError> {
    importer::import_enex_file(app, file_path, default_notebook_id, use_filename_as_notebook).await
}

#[tauri::command]
pub fn detect_upnote_backups() -> Result<Vec<DetectedUpnoteBackup>, AppError> {
    Ok(importer::detect_upnote_backups())
}

#[tauri::command]
pub fn read_import_text_file(file_path: String) -> Result<String, AppError> {
    importer::read_import_text_file(&file_path)
}

#[tauri::command]
pub fn read_import_pdf_bytes(file_path: String) -> Result<tauri::ipc::Response, AppError> {
    let bytes = importer::read_import_pdf_bytes(&file_path)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn import_pdf_note(
    state: State<'_, AppState>,
    file_path: String,
    mut input: CreateNoteInput,
) -> Result<Note, AppError> {
    let data = importer::read_import_pdf_bytes(&file_path)?;
    if !data[..data.len().min(1024)].windows(5).any(|s| s == b"%PDF-") {
        return Err(AppError::InvalidInput("檔案缺少有效的 PDF 標頭".into()));
    }
    let hash = sha256_hex(&data);
    let filename = std::path::Path::new(importer::unquote_import_path(&file_path))
        .file_name().and_then(|s| s.to_str()).unwrap_or("document.pdf");
    if input.content_html.is_none() {
        input.content_html = Some(format!("<p><a href=\"{}\">PDF 原檔</a></p>", canonical_media_url(&hash)));
        input.content_plain = Some("PDF 原檔".into());
    }
    let mut db = lock_db(&state)?;
    let path = write_blob_if_missing(&state.attachments_dir, &hash, &data)?;
    let note = db.create_note_with_pdf(input, Some(crate::db::repo::NewPdfAttachment {
        sha256: &hash,
        filename,
        size_bytes: data.len() as i64,
        local_path: &path.to_string_lossy(),
    }))?;
    drop(db);
    state.trigger_sync_soon();
    Ok(note)
}

#[tauri::command]
pub fn read_pdf_attachment(state: State<'_, AppState>, id: String) -> Result<tauri::ipc::Response, AppError> {
    let att = lock_db(&state)?.get_attachment(&id)?;
    if att.mime_type != "application/pdf" {
        return Err(AppError::InvalidInput("此附件不是 PDF".into()));
    }
    Ok(tauri::ipc::Response::new(read_blob(&state.attachments_dir, &att.sha256)?))
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<UpdateCheckResult, AppError> {
    updater::check_for_update(&app).await
}

#[tauri::command]
pub async fn install_available_update(app: AppHandle) -> Result<(), AppError> {
    updater::install_available_update(&app).await
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), AppError> {
    updater::open_external_url(&app, &url)
}
