pub mod enex;
pub use enex::import_enex_file;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Semaphore;

use crate::attachments::{canonical_media_url, guess_mime_type, write_blob_if_missing};
use crate::clipper;
use crate::commands::AppState;
use crate::crypto::sha256_hex;
use crate::db::Database;
use crate::error::AppError;
use crate::models::{
    CreateNoteInput, CreateNotebookInput, DetectedUpnoteBackup, ImportProgressEvent,
    UpnxImportReport,
};

const LOCAL_UPNOTE_IMG_PREFIX: &str = "http://localhost:9425/images/";
const LOCAL_UPNOTE_IMG_HTTPS_PREFIX: &str = "https://localhost:9425/images/";

#[derive(Debug, Deserialize)]
struct UpnxEnvelope {
    #[serde(rename = "type")]
    record_type: String,
    data: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpnxNotebookRaw {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    created_at: Option<i64>,
    #[serde(default)]
    updated_at: Option<i64>,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    notes: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpnxTagRaw {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    notes: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpnxListRaw {
    id: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    deleted: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpnxFileRaw {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "downloadURL")]
    download_url: String,
    #[serde(default)]
    deleted: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpnxNoteRaw {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    html: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    created_at: Option<i64>,
    #[serde(default)]
    updated_at: Option<i64>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    trashed: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    notebook_links: Value,
    #[serde(default)]
    tag_links: Value,
}

#[derive(Debug, Clone)]
struct UpnxFileMeta {
    name: String,
    download_url: String,
}

#[derive(Debug, Default)]
struct ParsedUpnx {
    notebooks: Vec<UpnxNotebookRaw>,
    tags: Vec<UpnxTagRaw>,
    notes: Vec<UpnxNoteRaw>,
    notebook_order: Vec<String>,
    note_to_notebook: HashMap<String, String>,
    files: HashMap<String, UpnxFileMeta>,
}

#[derive(Debug, Clone)]
struct PendingRemoteImage {
    note_id: String,
    original_src: String,
    filename: String,
    download_url: String,
}

/// Converts UpNote Set (`{"__type__":"Set","__value__":[...]}`) or plain JSON arrays into string IDs.
fn extract_upnote_set(val: &Value) -> Vec<String> {
    if let Some(arr) = val.as_array() {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
    }
    if let Some(arr) = val.get("__value__").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
    }
    Vec::new()
}

/// Converts a Unix timestamp (milliseconds, or seconds when small) to RFC 3339 UTC string.
fn epoch_to_iso(raw: Option<i64>) -> Option<String> {
    let val = raw?;
    if val <= 0 {
        return None;
    }
    let dt: Option<DateTime<Utc>> = if val < 10_000_000_000 {
        Utc.timestamp_opt(val, 0).single()
    } else {
        Utc.timestamp_millis_opt(val).single()
    };
    dt.map(|d| d.to_rfc3339())
}

fn strip_script_tags(html: &str) -> String {
    let mut out = html.to_string();
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(start) = lower.find("<script") else {
            break;
        };
        if let Some(rel_end) = lower[start..].find("</script>") {
            let end = start + rel_end + "</script>".len();
            out.replace_range(start..end, "");
        } else if let Some(rel_gt) = lower[start..].find('>') {
            let end = start + rel_gt + 1;
            out.replace_range(start..end, "");
        } else {
            break;
        }
    }
    out
}

pub(crate) fn escape_html_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_to_plain_fallback(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_upnx_bytes(bytes: &[u8]) -> Result<ParsedUpnx, AppError> {
    let text = if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes);
        let mut decoded = String::new();
        decoder
            .read_to_string(&mut decoded)
            .map_err(|e| AppError::InvalidInput(format!("解壓縮 .upnx 失敗：{e}")))?;
        decoded
    } else {
        String::from_utf8(bytes.to_vec())
            .map_err(|e| AppError::InvalidInput(format!(".upnx 編碼格式無效：{e}")))?
    };

    let mut parsed = ParsedUpnx::default();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(env) = serde_json::from_str::<UpnxEnvelope>(trimmed) else {
            continue;
        };

        match env.record_type.as_str() {
            "notebooks" => {
                if let Ok(nb) = serde_json::from_value::<UpnxNotebookRaw>(env.data) {
                    if !nb.deleted {
                        parsed.notebooks.push(nb);
                    }
                }
            }
            "tags" => {
                if let Ok(tag) = serde_json::from_value::<UpnxTagRaw>(env.data) {
                    if !tag.deleted {
                        parsed.tags.push(tag);
                    }
                }
            }
            "lists" => {
                if let Ok(list) = serde_json::from_value::<UpnxListRaw>(env.data) {
                    if list.deleted {
                        continue;
                    }
                    if list.id == "activeNotebooks" {
                        if let Ok(ids) = serde_json::from_str::<Vec<String>>(&list.content) {
                            parsed.notebook_order = ids;
                        }
                    } else if let Some(nb_id) = list.id.strip_prefix("notebooks_") {
                        if let Ok(note_ids) = serde_json::from_str::<Vec<String>>(&list.content) {
                            for note_id in note_ids {
                                parsed
                                    .note_to_notebook
                                    .entry(note_id)
                                    .or_insert_with(|| nb_id.to_string());
                            }
                        }
                    }
                }
            }
            "files" => {
                if let Ok(file) = serde_json::from_value::<UpnxFileRaw>(env.data) {
                    if file.deleted || file.download_url.trim().is_empty() {
                        continue;
                    }
                    let meta = UpnxFileMeta {
                        name: if file.name.trim().is_empty() {
                            file.id.clone()
                        } else {
                            file.name.clone()
                        },
                        download_url: file.download_url.clone(),
                    };
                    parsed.files.insert(file.id.clone(), meta.clone());
                    if let Some((stem, ext)) = file.id.rsplit_once("__") {
                        parsed.files.insert(format!("{stem}.{ext}"), meta);
                    }
                }
            }
            "notes" => {
                if let Ok(note) = serde_json::from_value::<UpnxNoteRaw>(env.data) {
                    if !note.deleted {
                        parsed.notes.push(note);
                    }
                }
            }
            _ => {}
        }
    }

    if parsed.notes.is_empty() && parsed.notebooks.is_empty() && parsed.tags.is_empty() {
        return Err(AppError::InvalidInput(
            "無法從此 .upnx 檔案讀取任何 UpNote 筆記或筆記本資料".into(),
        ));
    }

    Ok(parsed)
}

fn discover_upnote_images_dirs(upnx_path: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = upnx_path.parent();
    for _ in 0..4 {
        let Some(base) = cur else { break };
        let candidate = base.join("images");
        if candidate.is_dir() && seen.insert(candidate.clone()) {
            dirs.push(candidate);
        }
        cur = base.parent();
    }
    dirs
}

fn extract_localhost_image_refs(html: &str) -> Vec<(String, String)> {
    let mut refs = Vec::new();
    let mut seen = HashSet::new();
    for prefix in [LOCAL_UPNOTE_IMG_PREFIX, LOCAL_UPNOTE_IMG_HTTPS_PREFIX] {
        let mut cursor = 0usize;
        while let Some(rel) = html[cursor..].find(prefix) {
            let start = cursor + rel;
            let after_prefix = start + prefix.len();
            let end = html[after_prefix..]
                .find(['"', '\'', ' ', '>'])
                .map(|i| after_prefix + i)
                .unwrap_or(html.len());
            let full_url = html[start..end].to_string();
            let raw_name = html[after_prefix..end]
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .trim();
            if !raw_name.is_empty() && seen.insert(full_url.clone()) {
                refs.push((full_url, raw_name.to_string()));
            }
            cursor = end;
        }
    }
    refs
}

fn resolve_local_image_bytes(images_dirs: &[PathBuf], raw_name: &str) -> Option<(String, Vec<u8>)> {
    // Reject path traversal segments cleanly
    if raw_name.contains('/') || raw_name.contains('\\') || raw_name.contains("..") {
        return None;
    }
    let decoded = raw_name.replace("%20", " ");
    for dir in images_dirs {
        for candidate_name in [raw_name, decoded.as_str()] {
            let p = dir.join(candidate_name);
            if p.is_file() {
                if let Ok(bytes) = fs::read(&p) {
                    if !bytes.is_empty() {
                        return Some((candidate_name.to_string(), bytes));
                    }
                }
            }
        }
    }
    None
}

fn store_blob_and_attachment(
    db: &mut Database,
    attachments_dir: &Path,
    note_id: &str,
    filename: &str,
    mime_hint: Option<&str>,
    bytes: &[u8],
) -> Result<String, AppError> {
    let hash = sha256_hex(bytes).to_lowercase();
    let blob_path = write_blob_if_missing(attachments_dir, &hash, bytes)?;
    let mime = mime_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| guess_mime_type(filename, bytes));
    let local_path = blob_path.to_string_lossy().to_string();
    let size_bytes = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    db.insert_or_get_attachment(note_id, &hash, filename, &mime, size_bytes, &local_path)?;
    Ok(canonical_media_url(&hash))
}

fn import_parsed_upnx_into_db(
    db: &mut Database,
    attachments_dir: &Path,
    images_dirs: &[PathBuf],
    mut parsed: ParsedUpnx,
) -> Result<(UpnxImportReport, Vec<PendingRemoteImage>), AppError> {
    let mut report = UpnxImportReport::default();

    // Index existing note_to_notebook fallbacks from notebook.notes & note.notebookLinks
    for nb in &parsed.notebooks {
        if let Some(ref nb_notes) = nb.notes {
            for nid in nb_notes {
                parsed
                    .note_to_notebook
                    .entry(nid.clone())
                    .or_insert_with(|| nb.id.clone());
            }
        }
    }
    for note in &parsed.notes {
        for nb_id in extract_upnote_set(&note.notebook_links) {
            parsed
                .note_to_notebook
                .entry(note.id.clone())
                .or_insert(nb_id);
        }
    }

    // 1. Import notebooks parent-first
    let order_map: HashMap<String, i64> = parsed
        .notebook_order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i as i64))
        .collect();
    let nb_by_upnx_id: HashMap<String, &UpnxNotebookRaw> = parsed
        .notebooks
        .iter()
        .map(|nb| (nb.id.clone(), nb))
        .collect();
    let mut upnx_nb_to_local: HashMap<String, String> = HashMap::new();

    fn ensure_upnx_notebook(
        upnx_id: &str,
        nb_by_upnx_id: &HashMap<String, &UpnxNotebookRaw>,
        order_map: &HashMap<String, i64>,
        upnx_nb_to_local: &mut HashMap<String, String>,
        visiting: &mut HashSet<String>,
        db: &mut Database,
        report: &mut UpnxImportReport,
    ) -> Result<Option<String>, AppError> {
        if let Some(existing_local) = upnx_nb_to_local.get(upnx_id) {
            return Ok(Some(existing_local.clone()));
        }
        let Some(nb) = nb_by_upnx_id.get(upnx_id) else {
            return Ok(None);
        };
        if !visiting.insert(upnx_id.to_string()) {
            return Ok(None);
        }

        let parent_local = match nb
            .parent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != upnx_id)
        {
            Some(pid) => ensure_upnx_notebook(
                pid,
                nb_by_upnx_id,
                order_map,
                upnx_nb_to_local,
                visiting,
                db,
                report,
            )?,
            None => None,
        };
        visiting.remove(upnx_id);

        let name = if nb.title.trim().is_empty() {
            "未命名筆記本"
        } else {
            nb.title.trim()
        };

        let local_id = if let Some(found) =
            db.find_notebook_by_name_and_parent(name, parent_local.as_deref())?
        {
            found.id
        } else {
            let created = db.create_notebook(CreateNotebookInput {
                parent_id: parent_local,
                name: name.to_string(),
                sort_order: Some(order_map.get(upnx_id).copied().unwrap_or(0)),
                created_at: epoch_to_iso(nb.created_at),
                updated_at: epoch_to_iso(nb.updated_at),
                ..Default::default()
            })?;
            report.notebooks_imported += 1;
            created.id
        };

        upnx_nb_to_local.insert(upnx_id.to_string(), local_id.clone());
        Ok(Some(local_id))
    }

    for nb in &parsed.notebooks {
        let mut visiting = HashSet::new();
        let _ = ensure_upnx_notebook(
            &nb.id,
            &nb_by_upnx_id,
            &order_map,
            &mut upnx_nb_to_local,
            &mut visiting,
            db,
            &mut report,
        )?;
    }

    // 2. Import tags and build fast lookup
    let mut tag_name_to_local: HashMap<String, String> = HashMap::new();
    for t in db.list_tags()? {
        tag_name_to_local.insert(t.name.trim().to_lowercase(), t.id);
    }

    let mut upnx_tag_to_local: HashMap<String, String> = HashMap::new();
    let mut note_to_tag_ids: HashMap<String, Vec<String>> = HashMap::new();

    for t in &parsed.tags {
        let name = t.title.trim().trim_start_matches('#').trim();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        let local_id = if let Some(id) = tag_name_to_local.get(&lower) {
            id.clone()
        } else {
            let (tag_row, was_created) = db.get_or_create_tag(name)?;
            tag_name_to_local.insert(lower, tag_row.id.clone());
            if was_created {
                report.tags_imported += 1;
            }
            tag_row.id
        };
        upnx_tag_to_local.insert(t.id.clone(), local_id.clone());
        if let Some(ref tag_notes) = t.notes {
            for nid in tag_notes {
                note_to_tag_ids
                    .entry(nid.clone())
                    .or_default()
                    .push(local_id.clone());
            }
        }
    }

    // 3. Import notes + resolve any locally available cached UpNote images
    let mut pending_remote_images = Vec::new();

    for note in &parsed.notes {
        let notebook_id = parsed
            .note_to_notebook
            .get(&note.id)
            .and_then(|upnx_nb| upnx_nb_to_local.get(upnx_nb))
            .cloned();

        let mut tag_ids = note_to_tag_ids.remove(&note.id).unwrap_or_default();
        for raw_tag in extract_upnote_set(&note.tag_links) {
            if let Some(id) = upnx_tag_to_local.get(&raw_tag) {
                tag_ids.push(id.clone());
            } else {
                let clean_name = raw_tag.trim().trim_start_matches('#').trim();
                if !clean_name.is_empty() {
                    let lower = clean_name.to_lowercase();
                    let local_id = if let Some(id) = tag_name_to_local.get(&lower) {
                        id.clone()
                    } else {
                        let (tag_row, was_created) = db.get_or_create_tag(clean_name)?;
                        tag_name_to_local.insert(lower, tag_row.id.clone());
                        if was_created {
                            report.tags_imported += 1;
                        }
                        tag_row.id
                    };
                    tag_ids.push(local_id);
                }
            }
        }
        // Deduplicate preserving order
        let mut seen_tags = HashSet::new();
        tag_ids.retain(|id| seen_tags.insert(id.clone()));

        let mut html = if note.html.trim().is_empty() {
            if note.text.trim().is_empty() {
                "<p></p>".to_string()
            } else {
                format!(
                    "<p>{}</p>",
                    escape_html_text(&note.text).replace('\n', "<br>")
                )
            }
        } else {
            strip_script_tags(&note.html)
        };

        let plain = if note.text.trim().is_empty() {
            html_to_plain_fallback(&html)
        } else {
            note.text.clone()
        };

        let created_at = epoch_to_iso(note.created_at);
        let updated_at = epoch_to_iso(note.updated_at);

        let created_note = db.create_note(CreateNoteInput {
            notebook_id,
            title: Some(note.title.clone()),
            content_html: Some(html.clone()),
            content_plain: Some(plain.clone()),
            editor_mode: Some("wysiwyg".into()),
            source_url: None,
            is_pinned: Some(note.pinned),
            is_trashed: Some(note.trashed),
            created_at,
            updated_at,
            tag_ids: Some(tag_ids),
        })?;

        if note.trashed {
            report.trashed_notes_imported += 1;
        }
        report.notes_imported += 1;

        let mut html_changed = false;
        for (original_src, raw_fname) in extract_localhost_image_refs(&html) {
            if let Some((filename, bytes)) = resolve_local_image_bytes(images_dirs, &raw_fname) {
                if let Ok(media_url) = store_blob_and_attachment(
                    db,
                    attachments_dir,
                    &created_note.id,
                    &filename,
                    None,
                    &bytes,
                ) {
                    html = html.replace(&original_src, &media_url);
                    html_changed = true;
                    report.attachments_imported += 1;
                    continue;
                }
            }

            if let Some(meta) = parsed.files.get(&raw_fname) {
                pending_remote_images.push(PendingRemoteImage {
                    note_id: created_note.id.clone(),
                    original_src,
                    filename: meta.name.clone(),
                    download_url: meta.download_url.clone(),
                });
            }
        }

        if html_changed {
            db.update_note_html_preserve_timestamps(&created_note.id, &html, &plain)?;
        }
    }

    Ok((report, pending_remote_images))
}

pub async fn import_upnx_backup(
    app: AppHandle,
    file_path: String,
) -> Result<UpnxImportReport, AppError> {
    let filename = Path::new(&file_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("backup.upnx")
        .to_string();

    let _ = app.emit(
        "import-progress",
        ImportProgressEvent {
            filename: filename.clone(),
            notes_imported: 0,
            attachments_imported: 0,
            percent: 5,
            stage: "parsing".into(),
        },
    );

    let app_bg = app.clone();
    let (mut report, pending_remote) = tokio::task::spawn_blocking(move || {
        let path = PathBuf::from(&file_path);
        let bytes = fs::read(&path)
            .map_err(|e| AppError::InvalidInput(format!("無法讀取 .upnx 檔案：{e}")))?;
        let parsed = parse_upnx_bytes(&bytes)?;
        let images_dirs = discover_upnote_images_dirs(&path);
        let state = app_bg.state::<AppState>();
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
        import_parsed_upnx_into_db(&mut db, &state.attachments_dir, &images_dirs, parsed)
    })
    .await
    .map_err(|e| AppError::Internal(format!("背景匯入工作失敗：{e}")))??;

    let _ = app.emit(
        "import-progress",
        ImportProgressEvent {
            filename: filename.clone(),
            notes_imported: report.notes_imported,
            attachments_imported: report.attachments_imported,
            percent: if pending_remote.is_empty() { 100 } else { 75 },
            stage: "importing".into(),
        },
    );

    let state = app.state::<AppState>();

    // Best-effort bounded concurrent download for any images not found in UpNote's local cache
    if !pending_remote.is_empty() {
        let mut unique_urls = HashSet::new();
        let mut urls_to_fetch = Vec::new();
        for item in &pending_remote {
            if unique_urls.insert(item.download_url.clone()) {
                urls_to_fetch.push(item.download_url.clone());
            }
        }

        let sem = Arc::new(Semaphore::new(4));
        let mut handles = Vec::with_capacity(urls_to_fetch.len());
        for url in urls_to_fetch {
            let permit = Arc::clone(&sem);
            handles.push(tokio::spawn(async move {
                let _guard = permit.acquire_owned().await.ok()?;
                let (filename, mime, data) =
                    clipper::download_remote_image(&url, None).await.ok()?;
                Some((url, filename, mime, data))
            }));
        }

        let mut downloaded_by_url = HashMap::new();
        for handle in handles {
            if let Ok(Some((url, filename, mime, data))) = handle.await {
                downloaded_by_url.insert(url, (filename, mime, data));
            }
        }

        if !downloaded_by_url.is_empty() {
            let mut by_note: HashMap<String, Vec<PendingRemoteImage>> = HashMap::new();
            for item in pending_remote {
                by_note.entry(item.note_id.clone()).or_default().push(item);
            }

            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

            for (note_id, items) in by_note {
                let Ok(note) = db.get_note(&note_id) else {
                    continue;
                };
                let mut html = note.content_html.clone();
                let mut changed = false;
                for item in items {
                    let Some((dl_name, mime, bytes)) = downloaded_by_url.get(&item.download_url)
                    else {
                        continue;
                    };
                    let filename = if item.filename.trim().is_empty() {
                        dl_name.as_str()
                    } else {
                        item.filename.as_str()
                    };
                    if let Ok(media_url) = store_blob_and_attachment(
                        &mut db,
                        &state.attachments_dir,
                        &note_id,
                        filename,
                        Some(mime),
                        bytes,
                    ) {
                        html = html.replace(&item.original_src, &media_url);
                        changed = true;
                        report.attachments_imported += 1;
                    }
                }
                if changed {
                    db.update_note_html_preserve_timestamps(
                        &note_id,
                        &html,
                        &note.content_plain,
                    )?;
                }
            }
        }

        let _ = app.emit(
            "import-progress",
            ImportProgressEvent {
                filename,
                notes_imported: report.notes_imported,
                attachments_imported: report.attachments_imported,
                percent: 100,
                stage: "done".into(),
            },
        );
    }

    state.trigger_sync_soon();
    Ok(report)
}

fn default_upnote_backup_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(target_os = "linux")]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            roots.push(PathBuf::from(xdg).join("UpNote").join("UpNote Backup"));
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            roots.push(
                PathBuf::from(home)
                    .join(".config")
                    .join("UpNote")
                    .join("UpNote Backup"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let h = PathBuf::from(home);
            roots.push(
                h.join("Library")
                    .join("Application Support")
                    .join("UpNote")
                    .join("UpNote Backup"),
            );
            roots.push(
                h.join("Library")
                    .join("Containers")
                    .join("com.getupnote.desktop")
                    .join("Data")
                    .join("Library")
                    .join("Application Support")
                    .join("UpNote")
                    .join("UpNote Backup"),
            );
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            roots.push(PathBuf::from(appdata).join("UpNote").join("UpNote Backup"));
        }
    }
    roots
}

fn collect_upnx_in_dir(
    dir: &Path,
    account_id: &str,
    seen_paths: &mut HashSet<PathBuf>,
    out: &mut Vec<(i64, DetectedUpnoteBackup)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_upnx = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("upnx"))
            .unwrap_or(false);
        if !is_upnx || !path.is_file() {
            continue;
        }
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_paths.insert(canon) {
            continue;
        }
        let Some(filename) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let meta = fs::metadata(&path).ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_dt: Option<DateTime<Utc>> = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .map(DateTime::<Utc>::from);

        let stem_ms = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<i64>().ok());

        let (sort_ms, modified_at) = match modified_dt {
            Some(dt) => (dt.timestamp_millis(), dt.to_rfc3339()),
            None => match epoch_to_iso(stem_ms) {
                Some(iso) => (stem_ms.unwrap_or(0), iso),
                None => (0, Utc::now().to_rfc3339()),
            },
        };

        out.push((
            sort_ms,
            DetectedUpnoteBackup {
                file_path: path.to_string_lossy().to_string(),
                filename,
                modified_at,
                size_bytes,
                account_id: account_id.to_string(),
            },
        ));
    }
}

pub fn scan_upnote_backup_roots(roots: &[PathBuf]) -> Vec<DetectedUpnoteBackup> {
    let mut seen_paths = HashSet::new();
    let mut found = Vec::new();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        // Check root directly and `<root>/<account>/data`
        collect_upnx_in_dir(root, "", &mut seen_paths, &mut found);
        let Ok(children) = fs::read_dir(root) else {
            continue;
        };
        for child in children.flatten() {
            let child_path = child.path();
            if !child_path.is_dir() {
                continue;
            }
            let account_id = child_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            let data_dir = child_path.join("data");
            if data_dir.is_dir() {
                collect_upnx_in_dir(&data_dir, &account_id, &mut seen_paths, &mut found);
            }
        }
    }

    found.sort_by(|(ms_a, a), (ms_b, b)| {
        ms_b.cmp(ms_a).then_with(|| b.filename.cmp(&a.filename))
    });
    found.truncate(10);
    found.into_iter().map(|(_, item)| item).collect()
}

/// Discovers local UpNote automatic `.upnx` snapshots (newest first, up to 10 entries).
pub fn detect_upnote_backups() -> Vec<DetectedUpnoteBackup> {
    scan_upnote_backup_roots(&default_upnote_backup_roots())
}

pub(super) fn unquote_import_path(raw: &str) -> &str {
    let trimmed = raw.trim();
    if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    }
}

/// Reads an explicitly supplied text-based note import file (`.enex`, `.md`, `.html`, `.txt`)
/// directly on the Rust side so manually pasted paths work across platforms without `@tauri-apps/plugin-fs` scope rejections.
pub fn read_import_text_file(raw_path: &str) -> Result<String, AppError> {
    let unquoted = unquote_import_path(raw_path);

    if unquoted.is_empty() {
        return Err(AppError::InvalidInput("請輸入有效的檔案路徑".into()));
    }

    let path = Path::new(unquoted);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    if !matches!(
        ext.as_str(),
        "enex" | "md" | "markdown" | "html" | "htm" | "txt"
    ) {
        return Err(AppError::InvalidInput(
            "不支援的文字匯入格式（僅支援 .enex / .md / .html / .txt）".into(),
        ));
    }

    if !path.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到檔案：{}",
            path.display()
        )));
    }

    let bytes = fs::read(path)?;
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

const MAX_IMPORT_PDF_BYTES: u64 = 200 * 1024 * 1024;

/// Reads a `.pdf` file path explicitly supplied for import and validates size and extension.
pub fn read_import_pdf_bytes(raw_path: &str) -> Result<Vec<u8>, AppError> {
    let unquoted = unquote_import_path(raw_path);

    if unquoted.is_empty() {
        return Err(AppError::InvalidInput("請輸入有效的檔案路徑".into()));
    }

    let path = Path::new(unquoted);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    if ext != "pdf" {
        return Err(AppError::InvalidInput(
            "不支援的 PDF 匯入格式（僅支援 .pdf）".into(),
        ));
    }

    if !path.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到檔案：{}",
            path.display()
        )));
    }

    let meta = fs::metadata(path)?;
    if meta.len() > MAX_IMPORT_PDF_BYTES {
        return Err(AppError::InvalidInput(format!(
            "PDF 檔案超過上限 200 MiB（{} bytes）",
            meta.len()
        )));
    }

    Ok(fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn import_upnx_v2_preserves_notebooks_tags_timestamps_and_local_images() {
        let mut db = Database::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let attachments_dir = tmp.path().join("attachments");
        let upnote_images_dir = tmp.path().join("images");
        fs::create_dir_all(&attachments_dir).unwrap();
        fs::create_dir_all(&upnote_images_dir).unwrap();

        let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];
        fs::write(upnote_images_dir.join("sample.png"), png_bytes).unwrap();
        let expected_hash = sha256_hex(png_bytes).to_lowercase();

        let lines = [
            "version:2".to_string(),
            r#"{"type":"user","data":{"id":"u1","email":"u@example.com"}}"#.to_string(),
            r#"{"type":"notebooks","data":{"id":"nb-parent","title":"工作區","parent":"","createdAt":1700000000000,"updatedAt":1700000100000,"deleted":false,"notes":[]}}"#.to_string(),
            r#"{"type":"notebooks","data":{"id":"nb-child","title":"會議紀錄","parent":"nb-parent","createdAt":1700000200000,"updatedAt":1700000300000,"deleted":false,"notes":[]}}"#.to_string(),
            r#"{"type":"lists","data":{"id":"activeNotebooks","content":"[\"nb-child\",\"nb-parent\"]","deleted":false}}"#.to_string(),
            r#"{"type":"lists","data":{"id":"notebooks_nb-child","content":"[\"note-1\"]","deleted":false}}"#.to_string(),
            r#"{"type":"tags","data":{"id":"tag-1","title":"重要","deleted":false,"notes":[]}}"#.to_string(),
            r#"{"type":"notes","data":{"id":"note-1","title":"第一季規劃","html":"<p>如圖：<img src=\"http://localhost:9425/images/sample.png\" /></p><script>alert(1)</script>","text":"如圖：","createdAt":1732414020000,"updatedAt":1732500420000,"pinned":true,"trashed":false,"deleted":false,"notebookLinks":{"__type__":"Set","__value__":[]},"tagLinks":{"__type__":"Set","__value__":["tag-1","臨時標籤"]}}}"#.to_string(),
            r#"{"type":"notes","data":{"id":"note-2","title":"回收桶筆記","html":"<p>舊草稿</p>","text":"舊草稿","createdAt":1732000000000,"updatedAt":1732000500000,"pinned":false,"trashed":true,"deleted":false,"notebookLinks":{"__type__":"Set","__value__":[]},"tagLinks":{"__type__":"Set","__value__":[]}}}"#.to_string(),
            r#"{"type":"notes","data":{"id":"note-3","title":"已永久刪除","html":"<p>ignore</p>","text":"ignore","createdAt":1732000000000,"updatedAt":1732000500000,"pinned":false,"trashed":false,"deleted":true,"notebookLinks":{"__type__":"Set","__value__":[]},"tagLinks":{"__type__":"Set","__value__":[]}}}"#.to_string(),
        ]
        .join("\n");

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(lines.as_bytes()).unwrap();
        let compressed = gz.finish().unwrap();

        let parsed = parse_upnx_bytes(&compressed).unwrap();
        let (report, pending_remote) = import_parsed_upnx_into_db(
            &mut db,
            &attachments_dir,
            &[upnote_images_dir],
            parsed,
        )
        .unwrap();

        assert!(pending_remote.is_empty());
        assert_eq!(report.notebooks_imported, 2);
        assert_eq!(report.tags_imported, 2);
        assert_eq!(report.notes_imported, 2);
        assert_eq!(report.trashed_notes_imported, 1);
        assert_eq!(report.attachments_imported, 1);

        let nbs = db.list_notebooks().unwrap();
        assert_eq!(nbs.len(), 2);
        let parent_nb = nbs.iter().find(|n| n.name == "工作區").unwrap();
        let child_nb = nbs.iter().find(|n| n.name == "會議紀錄").unwrap();
        assert_eq!(parent_nb.parent_id, None);
        assert_eq!(child_nb.parent_id.as_deref(), Some(parent_nb.id.as_str()));
        assert_eq!(child_nb.sort_order, 0);
        assert_eq!(parent_nb.sort_order, 1);

        let active_notes = db.list_notes(Default::default()).unwrap();
        assert_eq!(active_notes.len(), 1);
        let full_note = db.get_note(&active_notes[0].id).unwrap();
        assert_eq!(full_note.title, "第一季規劃");
        assert!(full_note.is_pinned);
        assert!(!full_note.is_trashed);
        assert_eq!(full_note.notebook_id.as_deref(), Some(child_nb.id.as_str()));
        assert_eq!(
            full_note.created_at,
            epoch_to_iso(Some(1732414020000)).unwrap()
        );
        assert_eq!(
            full_note.updated_at,
            epoch_to_iso(Some(1732500420000)).unwrap()
        );
        assert!(!full_note.content_html.contains("<script"));
        assert!(full_note
            .content_html
            .contains(&format!("mynote-media://localhost/{expected_hash}")));

        let tag_names: Vec<&str> = full_note.tags.iter().map(|t| t.name.as_str()).collect();
        assert!(tag_names.contains(&"重要"));
        assert!(tag_names.contains(&"臨時標籤"));

        let atts = db.list_note_attachments(&full_note.id).unwrap();
        assert_eq!(atts.len(), 1);
        assert_eq!(atts[0].filename, "sample.png");
    }

    #[test]
    fn scan_upnote_backup_roots_finds_and_sorts_latest_backups_first() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("acc123").join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let older = data_dir.join("1700000000000.upnx");
        let newer = data_dir.join("1796089089546.upnx");
        let ignored = data_dir.join("notes.txt");

        fs::write(&older, b"older").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&newer, b"newer-content").unwrap();
        fs::write(&ignored, b"ignore").unwrap();

        let detected = scan_upnote_backup_roots(&[tmp.path().to_path_buf()]);
        assert_eq!(detected.len(), 2);
        assert_eq!(detected[0].filename, "1796089089546.upnx");
        assert_eq!(detected[0].account_id, "acc123");
        assert_eq!(detected[0].size_bytes, "newer-content".len() as u64);
        assert_eq!(detected[1].filename, "1700000000000.upnx");
    }

    #[test]
    fn read_import_text_file_handles_quotes_bom_and_extension_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let enex_path = tmp.path().join("BL文章 (97 則記事).enex");
        fs::write(&enex_path, "\u{feff}<en-export><note/></en-export>").unwrap();

        let quoted = format!("\"{}\"", enex_path.display());
        let content = read_import_text_file(&quoted).unwrap();
        assert_eq!(content, "<en-export><note/></en-export>");

        let bad_ext = tmp.path().join("evil.exe");
        fs::write(&bad_ext, b"mz").unwrap();
        assert!(matches!(
            read_import_text_file(&bad_ext.to_string_lossy()),
            Err(AppError::InvalidInput(_))
        ));

        let missing = tmp.path().join("missing.enex");
        assert!(matches!(
            read_import_text_file(&missing.to_string_lossy()),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn read_import_pdf_bytes_validates_extension_quotes_and_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let pdf_path = tmp.path().join("講義.pdf");
        fs::write(&pdf_path, b"%PDF-1.4\n%test").unwrap();

        let quoted = format!("\"{}\"", pdf_path.display());
        let bytes = read_import_pdf_bytes(&quoted).unwrap();
        assert_eq!(bytes, b"%PDF-1.4\n%test");

        let bad_ext = tmp.path().join("note.txt");
        fs::write(&bad_ext, b"hello").unwrap();
        assert!(matches!(
            read_import_pdf_bytes(&bad_ext.to_string_lossy()),
            Err(AppError::InvalidInput(_))
        ));

        let missing = tmp.path().join("missing.pdf");
        assert!(matches!(
            read_import_pdf_bytes(&missing.to_string_lossy()),
            Err(AppError::NotFound(_))
        ));
    }
}
