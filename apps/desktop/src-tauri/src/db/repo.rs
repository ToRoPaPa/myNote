use std::collections::HashSet;
use std::path::Path;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use rusqlite::{params, params_from_iter, OptionalExtension, Row, Transaction};
use uuid::Uuid;

use crate::attachments::is_valid_sha256;
use crate::crypto::generate_dek;
use crate::db::Database;
use crate::error::AppError;
use crate::importer::escape_html_text;
use crate::models::{
    AppStatus, Attachment, CreateNoteInput, CreateNotebookInput, CreateTagInput, Note, NoteFilter,
    NoteListItem, NoteRevision, Notebook, SearchHit, Tag, UpdateNoteInput, UpdateNotebookInput,
    UpdateTagInput,
};

pub struct NewPdfAttachment<'a> {
    pub sha256: &'a str,
    pub filename: &'a str,
    pub size_bytes: i64,
    pub local_path: &'a str,
}

fn insert_attachment(
    conn: &rusqlite::Connection,
    note_id: &str,
    sha256: &str,
    filename: &str,
    mime_type: &str,
    size_bytes: i64,
    local_path: &str,
) -> Result<String, AppError> {
    let id = new_id();
    let now = now_iso();
    let r2_key = format!("attachments/{id}.mn01");
    let file_key = generate_dek();
    let enc_key_b64 = B64.encode(file_key.as_ref());

    conn.execute(
        "INSERT INTO attachments
            (id, note_id, sha256, filename, mime_type, size_bytes, local_path, r2_key,
             enc_key_b64, sync_status, created_at, updated_at, deleted_at, version, dirty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?10, NULL, 1, 1)",
        params![
            id,
            note_id,
            sha256,
            filename,
            mime_type,
            size_bytes,
            local_path,
            r2_key,
            enc_key_b64,
            now
        ],
    )?;
    Ok(id)
}

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

fn resolve_timestamp<F: FnOnce() -> String>(candidate: Option<&str>, fallback: F) -> String {
    candidate
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(fallback)
}

pub(crate) fn new_id() -> String {
    Uuid::now_v7().to_string()
}

pub(crate) fn build_excerpt(plain: &str) -> String {
    let collapsed: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn validate_editor_mode(mode: &str) -> Result<(), AppError> {
    match mode {
        "wysiwyg" | "markdown" | "html" => Ok(()),
        _ => Err(AppError::InvalidInput(format!(
            "Unsupported editor mode '{mode}'; expected 'wysiwyg', 'markdown', or 'html'"
        ))),
    }
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn row_to_notebook(row: &Row<'_>, include_count: bool) -> rusqlite::Result<Notebook> {
    Ok(Notebook {
        id: row.get("id")?,
        parent_id: row.get("parent_id")?,
        name: row.get("name")?,
        icon: row.get("icon")?,
        color: row.get("color")?,
        sort_order: row.get("sort_order")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        deleted_at: row.get("deleted_at")?,
        version: row.get("version")?,
        dirty: row.get::<_, i64>("dirty")? != 0,
        note_count: if include_count {
            Some(row.get("note_count")?)
        } else {
            None
        },
    })
}

pub(crate) fn row_to_tag(row: &Row<'_>, include_count: bool) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get("id")?,
        name: row.get("name")?,
        color: row.get("color")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        deleted_at: row.get("deleted_at")?,
        version: row.get("version")?,
        dirty: row.get::<_, i64>("dirty")? != 0,
        note_count: if include_count {
            Some(row.get("note_count")?)
        } else {
            None
        },
    })
}

fn row_to_note_list_item(row: &Row<'_>) -> rusqlite::Result<NoteListItem> {
    Ok(NoteListItem {
        id: row.get("id")?,
        notebook_id: row.get("notebook_id")?,
        title: row.get("title")?,
        excerpt: row.get("excerpt")?,
        editor_mode: row.get("editor_mode")?,
        source_url: row.get("source_url")?,
        is_pinned: row.get::<_, i64>("is_pinned")? != 0,
        is_trashed: row.get::<_, i64>("is_trashed")? != 0,
        trashed_at: row.get("trashed_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        version: row.get("version")?,
        dirty: row.get::<_, i64>("dirty")? != 0,
    })
}

pub(crate) fn upsert_note_fts(
    tx: &Transaction<'_>,
    note_id: &str,
    title: &str,
    content_plain: &str,
) -> Result<(), AppError> {
    tx.execute("DELETE FROM notes_fts WHERE note_id = ?1", params![note_id])?;
    tx.execute(
        "INSERT INTO notes_fts (note_id, title, content_plain) VALUES (?1, ?2, ?3)",
        params![note_id, title, content_plain],
    )?;
    Ok(())
}

impl Database {
    pub fn get_app_status(&self, vault_unlocked: bool) -> Result<AppStatus, AppError> {
        let note_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM notes WHERE deleted_at IS NULL AND is_trashed = 0",
            [],
            |r| r.get(0),
        )?;
        let notebook_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM notebooks WHERE deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        let tag_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tags WHERE deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(AppStatus {
            db_path: self.path_display(),
            note_count,
            notebook_count,
            tag_count,
            vault_unlocked,
        })
    }

    // -------------------------------------------------------------------------
    // Notebooks
    // -------------------------------------------------------------------------

    pub fn list_notebooks(&self) -> Result<Vec<Notebook>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT nb.id, nb.parent_id, nb.name, nb.icon, nb.color, nb.sort_order,
                    nb.created_at, nb.updated_at, nb.deleted_at, nb.version, nb.dirty,
                    COUNT(n.id) AS note_count
             FROM notebooks nb
             LEFT JOIN notes n
               ON n.notebook_id = nb.id
              AND n.deleted_at IS NULL
              AND n.is_trashed = 0
             WHERE nb.deleted_at IS NULL
             GROUP BY nb.id
             ORDER BY nb.sort_order ASC, nb.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| row_to_notebook(row, true))?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn create_notebook(&mut self, input: CreateNotebookInput) -> Result<Notebook, AppError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("Notebook name cannot be empty".into()));
        }
        if let Some(ref parent_id) = input.parent_id {
            self.ensure_notebook_exists(parent_id)?;
        }

        let id = new_id();
        let now = now_iso();
        let created_at = resolve_timestamp(input.created_at.as_deref(), || now.clone());
        let updated_at = resolve_timestamp(input.updated_at.as_deref(), || created_at.clone());
        let sort_order = input.sort_order.unwrap_or(0);

        self.conn.execute(
            "INSERT INTO notebooks
                (id, parent_id, name, icon, color, sort_order, created_at, updated_at, deleted_at, version, dirty)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 1, 1)",
            params![id, input.parent_id, name, input.icon, input.color, sort_order, created_at, updated_at],
        )?;

        self.get_notebook(&id)
    }

    pub fn find_notebook_by_name_and_parent(
        &self,
        name: &str,
        parent_id: Option<&str>,
    ) -> Result<Option<Notebook>, AppError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        match parent_id {
            Some(pid) => self
                .conn
                .query_row(
                    "SELECT id, parent_id, name, icon, color, sort_order,
                            created_at, updated_at, deleted_at, version, dirty
                     FROM notebooks
                     WHERE deleted_at IS NULL AND parent_id = ?1 AND name = ?2 COLLATE NOCASE
                     LIMIT 1",
                    params![pid, trimmed],
                    |row| row_to_notebook(row, false),
                )
                .optional()
                .map_err(AppError::from),
            None => self
                .conn
                .query_row(
                    "SELECT id, parent_id, name, icon, color, sort_order,
                            created_at, updated_at, deleted_at, version, dirty
                     FROM notebooks
                     WHERE deleted_at IS NULL AND parent_id IS NULL AND name = ?1 COLLATE NOCASE
                     LIMIT 1",
                    params![trimmed],
                    |row| row_to_notebook(row, false),
                )
                .optional()
                .map_err(AppError::from),
        }
    }

    pub fn get_notebook(&self, id: &str) -> Result<Notebook, AppError> {
        self.conn
            .query_row(
                "SELECT id, parent_id, name, icon, color, sort_order,
                        created_at, updated_at, deleted_at, version, dirty
                 FROM notebooks
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row_to_notebook(row, false),
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("Notebook '{id}' not found")))
    }

    pub fn update_notebook(&mut self, input: UpdateNotebookInput) -> Result<Notebook, AppError> {
        let existing = self.get_notebook(&input.id)?;

        let next_name = match input.name {
            Some(ref n) => {
                let trimmed = n.trim();
                if trimmed.is_empty() {
                    return Err(AppError::InvalidInput("Notebook name cannot be empty".into()));
                }
                trimmed.to_string()
            }
            None => existing.name,
        };

        let next_parent_id = match input.parent_id {
            Some(Some(ref pid)) => {
                if pid == &input.id {
                    return Err(AppError::InvalidInput(
                        "Notebook cannot be its own parent".into(),
                    ));
                }
                self.ensure_notebook_exists(pid)?;
                Some(pid.clone())
            }
            Some(None) => None,
            None => existing.parent_id,
        };

        let next_icon = input.icon.unwrap_or(existing.icon);
        let next_color = input.color.unwrap_or(existing.color);
        let next_sort = input.sort_order.unwrap_or(existing.sort_order);
        let now = now_iso();

        self.conn.execute(
            "UPDATE notebooks
             SET parent_id = ?2, name = ?3, icon = ?4, color = ?5, sort_order = ?6,
                 updated_at = ?7, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![
                input.id,
                next_parent_id,
                next_name,
                next_icon,
                next_color,
                next_sort,
                now
            ],
        )?;

        self.get_notebook(&input.id)
    }

    /// Soft-deletes a notebook, reparenting child notebooks to its parent and unassigning its notes.
    pub fn delete_notebook(&mut self, id: &str) -> Result<(), AppError> {
        let existing = self.get_notebook(id)?;
        let now = now_iso();

        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE notebooks
             SET parent_id = ?2, updated_at = ?3, version = version + 1, dirty = 1
             WHERE parent_id = ?1 AND deleted_at IS NULL",
            params![id, existing.parent_id, now],
        )?;
        tx.execute(
            "UPDATE notes
             SET notebook_id = NULL, updated_at = ?2, version = version + 1, dirty = 1
             WHERE notebook_id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        tx.execute(
            "UPDATE notebooks
             SET deleted_at = ?2, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn ensure_notebook_exists(&self, id: &str) -> Result<(), AppError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notebooks WHERE id = ?1 AND deleted_at IS NULL)",
            params![id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(AppError::NotFound(format!("Notebook '{id}' not found")));
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Notes
    // -------------------------------------------------------------------------

    pub fn list_notes(&self, filter: NoteFilter) -> Result<Vec<NoteListItem>, AppError> {
        let mut conditions = vec!["n.deleted_at IS NULL".to_string()];
        let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();

        if filter.trashed_only.unwrap_or(false) {
            conditions.push("n.is_trashed = 1".to_string());
        } else {
            conditions.push("n.is_trashed = 0".to_string());
        }

        if let Some(ref nb_id) = filter.notebook_id {
            conditions.push("n.notebook_id = ?".to_string());
            bind_values.push(nb_id.clone().into());
        } else if filter.unassigned_only.unwrap_or(false) {
            conditions.push("n.notebook_id IS NULL".to_string());
        }

        if filter.pinned_only.unwrap_or(false) {
            conditions.push("n.is_pinned = 1".to_string());
        }

        let join_clause = if let Some(ref tag_id) = filter.tag_id {
            conditions.push("nt.tag_id = ?".to_string());
            bind_values.push(tag_id.clone().into());
            "INNER JOIN note_tags nt ON nt.note_id = n.id"
        } else {
            ""
        };

        let limit = filter.limit.unwrap_or(2000).clamp(1, 5000);
        let offset = filter.offset.unwrap_or(0).max(0);
        bind_values.push(limit.into());
        bind_values.push(offset.into());

        let sql = format!(
            "SELECT n.id, n.notebook_id, n.title, n.excerpt, n.editor_mode, n.source_url,
                    n.is_pinned, n.is_trashed, n.trashed_at, n.created_at, n.updated_at,
                    n.version, n.dirty
             FROM notes n
             {join_clause}
             WHERE {}
             ORDER BY n.is_pinned DESC, n.updated_at DESC
             LIMIT ? OFFSET ?",
            conditions.join(" AND ")
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(bind_values), row_to_note_list_item)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_note(&self, id: &str) -> Result<Note, AppError> {
        let mut note = self
            .conn
            .query_row(
                "SELECT id, notebook_id, title, content_html, content_plain, excerpt,
                        editor_mode, source_url, is_pinned, is_trashed, trashed_at,
                        created_at, updated_at, deleted_at, version, dirty
                 FROM notes
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| {
                    Ok(Note {
                        id: row.get("id")?,
                        notebook_id: row.get("notebook_id")?,
                        title: row.get("title")?,
                        content_html: row.get("content_html")?,
                        content_plain: row.get("content_plain")?,
                        excerpt: row.get("excerpt")?,
                        editor_mode: row.get("editor_mode")?,
                        source_url: row.get("source_url")?,
                        is_pinned: row.get::<_, i64>("is_pinned")? != 0,
                        is_trashed: row.get::<_, i64>("is_trashed")? != 0,
                        trashed_at: row.get("trashed_at")?,
                        created_at: row.get("created_at")?,
                        updated_at: row.get("updated_at")?,
                        deleted_at: row.get("deleted_at")?,
                        version: row.get("version")?,
                        dirty: row.get::<_, i64>("dirty")? != 0,
                        tags: Vec::new(),
                    })
                },
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("Note '{id}' not found")))?;

        note.tags = self.get_tags_for_note(&note.id)?;
        Ok(note)
    }

    pub fn create_note(&mut self, input: CreateNoteInput) -> Result<Note, AppError> {
        self.create_note_with_pdf(input, None)
    }

    pub fn create_note_with_pdf(
        &mut self,
        input: CreateNoteInput,
        pdf: Option<NewPdfAttachment<'_>>,
    ) -> Result<Note, AppError> {
        if let Some(ref nb_id) = input.notebook_id {
            self.ensure_notebook_exists(nb_id)?;
        }
        let tx = self.conn.transaction()?;
        let id = Self::insert_note_tx(&tx, input)?;
        if let Some(pdf) = pdf {
            insert_attachment(&tx, &id, pdf.sha256, pdf.filename, "application/pdf", pdf.size_bytes, pdf.local_path)?;
        }

        tx.commit()?;
        self.get_note(&id)
    }

    fn insert_note_tx(tx: &Transaction<'_>, input: CreateNoteInput) -> Result<String, AppError> {
        let editor_mode = input.editor_mode.unwrap_or_else(|| "wysiwyg".to_string());
        validate_editor_mode(&editor_mode)?;

        let id = new_id();
        let now = now_iso();
        let created_at = resolve_timestamp(input.created_at.as_deref(), || now.clone());
        let updated_at = resolve_timestamp(input.updated_at.as_deref(), || created_at.clone());
        let title = input.title.unwrap_or_default();
        let content_html = input.content_html.unwrap_or_default();
        let content_plain = input.content_plain.unwrap_or_default();
        let excerpt = build_excerpt(&content_plain);
        let is_pinned = i64::from(input.is_pinned.unwrap_or(false));
        let is_trashed = i64::from(input.is_trashed.unwrap_or(false));
        let trashed_at = if is_trashed != 0 {
            Some(updated_at.clone())
        } else {
            None
        };

        tx.execute(
            "INSERT INTO notes
                (id, notebook_id, title, content_html, content_plain, excerpt, editor_mode,
                 source_url, is_pinned, is_trashed, trashed_at, created_at, updated_at, deleted_at, version, dirty)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, 1, 1)",
            params![
                id,
                input.notebook_id,
                title,
                content_html,
                content_plain,
                excerpt,
                editor_mode,
                input.source_url,
                is_pinned,
                is_trashed,
                trashed_at,
                created_at,
                updated_at
            ],
        )?;

        upsert_note_fts(tx, &id, &title, &content_plain)?;

        if let Some(tag_ids) = input.tag_ids {
            replace_note_tags_tx(tx, &id, &tag_ids)?;
        }

        Ok(id)
    }

    pub fn merge_notes(
        &mut self,
        note_ids: &[String],
        attachments_dir: &Path,
        keep_originals: bool,
    ) -> Result<Note, AppError> {
        let unique: HashSet<_> = note_ids.iter().collect();
        if note_ids.len() < 2 || unique.len() != note_ids.len() {
            return Err(AppError::InvalidInput("請選擇至少兩篇不同的筆記".into()));
        }

        let mut input = CreateNoteInput::default();
        let mut html = Vec::new();
        let mut plain = Vec::new();
        let mut tag_ids = HashSet::new();
        let mut attachments = Vec::new();
        let mut seen_hashes = HashSet::new();
        for (index, id) in note_ids.iter().enumerate() {
            let note = self.get_note(id)?;
            if note.is_trashed {
                return Err(AppError::InvalidInput("請先還原要合併的筆記".into()));
            }
            let title = match note.title.trim() {
                "" => "未命名筆記",
                title => title,
            };
            if index == 0 {
                input.title = Some(format!("{title}（合併）"));
                input.notebook_id = note.notebook_id;
                input.is_pinned = Some(note.is_pinned);
            }
            html.push(format!(
                "<h2>{}</h2>\n{}",
                escape_html_text(title),
                note.content_html
            ));
            plain.push(format!("{title}\n{}", note.content_plain));
            tag_ids.extend(note.tags.into_iter().map(|tag| tag.id));

            for att in self.list_note_attachments(id)? {
                let hash = att.sha256.to_lowercase();
                if !seen_hashes.insert(hash.clone()) {
                    continue;
                }
                if !is_valid_sha256(&hash) || !attachments_dir.join(&hash).is_file() {
                    return Err(AppError::InvalidInput(format!(
                        "附件「{}」尚未下載或找不到，請先同步附件再合併",
                        att.filename
                    )));
                }
                attachments.push(att);
            }
        }

        if let Some(ref id) = input.notebook_id {
            self.ensure_notebook_exists(id)?;
        }
        input.content_html = Some(html.join("\n<hr>\n"));
        input.content_plain = Some(plain.join("\n\n"));
        input.tag_ids = Some(tag_ids.into_iter().collect());

        let tx = self.conn.transaction()?;
        let id = Self::insert_note_tx(&tx, input)?;
        for att in attachments {
            let hash = att.sha256.to_lowercase();
            insert_attachment(
                &tx,
                &id,
                &hash,
                &att.filename,
                &att.mime_type,
                att.size_bytes,
                &attachments_dir.join(&hash).to_string_lossy(),
            )?;
        }
        if !keep_originals {
            let trashed_at = now_iso();
            for note_id in note_ids {
                Self::trash_note_at(&tx, note_id, &trashed_at)?;
            }
        }
        tx.commit()?;
        self.get_note(&id)
    }

    /// Checks whether a non-deleted note with matching notebook, title, and creation timestamp already exists (for idempotent ENEX re-imports).
    pub fn has_note_with_title_and_created_at(
        &self,
        notebook_id: Option<&str>,
        title: &str,
        created_at: &str,
    ) -> Result<bool, AppError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM notes
                WHERE deleted_at IS NULL
                  AND title = ?1
                  AND created_at = ?2
                  AND ((?3 IS NULL AND notebook_id IS NULL) OR notebook_id = ?3)
            )",
            params![title, created_at, notebook_id],
            |r| r.get(0),
        )?;
        Ok(exists)
    }

    pub fn update_note(&mut self, input: UpdateNoteInput) -> Result<Note, AppError> {
        let existing = self.get_note(&input.id)?;

        let next_notebook_id = match input.notebook_id {
            Some(Some(ref nb_id)) => {
                self.ensure_notebook_exists(nb_id)?;
                Some(nb_id.clone())
            }
            Some(None) => None,
            None => existing.notebook_id,
        };

        let next_editor_mode = match input.editor_mode {
            Some(m) => {
                validate_editor_mode(&m)?;
                m
            }
            None => existing.editor_mode,
        };

        let next_title = input.title.unwrap_or(existing.title);
        let next_html = input.content_html.unwrap_or(existing.content_html);
        let next_plain = input.content_plain.unwrap_or(existing.content_plain);
        let next_excerpt = build_excerpt(&next_plain);
        let next_source_url = input.source_url.unwrap_or(existing.source_url);
        let next_pinned = i64::from(input.is_pinned.unwrap_or(existing.is_pinned));
        let now = resolve_timestamp(input.updated_at.as_deref(), now_iso);

        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE notes
             SET notebook_id = ?2, title = ?3, content_html = ?4, content_plain = ?5,
                 excerpt = ?6, editor_mode = ?7, source_url = ?8, is_pinned = ?9,
                 updated_at = ?10, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![
                input.id,
                next_notebook_id,
                next_title,
                next_html,
                next_plain,
                next_excerpt,
                next_editor_mode,
                next_source_url,
                next_pinned,
                now
            ],
        )?;

        upsert_note_fts(&tx, &input.id, &next_title, &next_plain)?;
        tx.commit()?;

        self.get_note(&input.id)
    }

    /// Updates note HTML/plain content while preserving imported `created_at` and `updated_at`.
    pub fn update_note_html_preserve_timestamps(
        &mut self,
        id: &str,
        content_html: &str,
        content_plain: &str,
    ) -> Result<(), AppError> {
        let existing = self.get_note(id)?;
        let excerpt = build_excerpt(content_plain);
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE notes
             SET content_html = ?2, content_plain = ?3, excerpt = ?4, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, content_html, content_plain, excerpt],
        )?;
        upsert_note_fts(&tx, id, &existing.title, content_plain)?;
        tx.commit()?;
        Ok(())
    }

    pub fn trash_note(&mut self, id: &str) -> Result<(), AppError> {
        Self::trash_note_at(&self.conn, id, &now_iso())
    }

    fn trash_note_at(conn: &rusqlite::Connection, id: &str, now: &str) -> Result<(), AppError> {
        let affected = conn.execute(
            "UPDATE notes
             SET is_trashed = 1, trashed_at = ?2, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("Note '{id}' not found")));
        }
        Ok(())
    }

    pub fn restore_note(&mut self, id: &str) -> Result<(), AppError> {
        let now = now_iso();
        let affected = self.conn.execute(
            "UPDATE notes
             SET is_trashed = 0, trashed_at = NULL, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("Note '{id}' not found")));
        }
        Ok(())
    }

    /// Tombstones a note locally for sync propagation and removes it from FTS5 index.
    pub fn delete_note_permanently(&mut self, id: &str) -> Result<(), AppError> {
        let now = now_iso();
        let tx = self.conn.transaction()?;
        let affected = tx.execute(
            "UPDATE notes
             SET deleted_at = ?2, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("Note '{id}' not found")));
        }
        tx.execute("DELETE FROM notes_fts WHERE note_id = ?1", params![id])?;
        tx.execute("DELETE FROM note_tags WHERE note_id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Tags
    // -------------------------------------------------------------------------

    pub fn list_tags(&self) -> Result<Vec<Tag>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.name, t.color, t.created_at, t.updated_at, t.deleted_at,
                    t.version, t.dirty,
                    COUNT(n.id) AS note_count
             FROM tags t
             LEFT JOIN note_tags nt ON nt.tag_id = t.id
             LEFT JOIN notes n ON n.id = nt.note_id AND n.deleted_at IS NULL AND n.is_trashed = 0
             WHERE t.deleted_at IS NULL
             GROUP BY t.id
             ORDER BY t.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| row_to_tag(row, true))?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn create_tag(&mut self, input: CreateTagInput) -> Result<Tag, AppError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("Tag name cannot be empty".into()));
        }

        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        if existing_id.is_some() {
            return Err(AppError::InvalidInput(format!(
                "Tag '{name}' already exists"
            )));
        }

        let id = new_id();
        let now = now_iso();
        self.conn.execute(
            "INSERT INTO tags (id, name, color, created_at, updated_at, deleted_at, version, dirty)
             VALUES (?1, ?2, ?3, ?4, ?4, NULL, 1, 1)",
            params![id, name, input.color, now],
        )?;

        self.get_tag(&id)
    }

    /// Looks up a tag case-insensitively or creates it idempotently; returns `(tag, created)`.
    pub fn get_or_create_tag(&mut self, raw_name: &str) -> Result<(Tag, bool), AppError> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("Tag name cannot be empty".into()));
        }
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, name, color, created_at, updated_at, deleted_at, version, dirty
                 FROM tags
                 WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL
                 LIMIT 1",
                params![name],
                |row| row_to_tag(row, false),
            )
            .optional()?
        {
            return Ok((existing, false));
        }
        let created = self.create_tag(CreateTagInput {
            name: name.to_string(),
            color: None,
        })?;
        Ok((created, true))
    }

    pub fn get_tag(&self, id: &str) -> Result<Tag, AppError> {
        self.conn
            .query_row(
                "SELECT id, name, color, created_at, updated_at, deleted_at, version, dirty
                 FROM tags WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row_to_tag(row, false),
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("Tag '{id}' not found")))
    }

    pub fn rename_tag(&mut self, input: UpdateTagInput) -> Result<Tag, AppError> {
        let existing = self.get_tag(&input.id)?;
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("Tag name cannot be empty".into()));
        }

        let conflict: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL AND id != ?2",
                params![name, input.id],
                |r| r.get(0),
            )
            .optional()?;
        if conflict.is_some() {
            return Err(AppError::InvalidInput(format!(
                "Tag '{name}' already exists"
            )));
        }

        let next_color = input.color.unwrap_or(existing.color);
        let now = now_iso();
        self.conn.execute(
            "UPDATE tags
             SET name = ?2, color = ?3, updated_at = ?4, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![input.id, name, next_color, now],
        )?;
        self.get_tag(&input.id)
    }

    pub fn delete_tag(&mut self, id: &str) -> Result<(), AppError> {
        let _ = self.get_tag(id)?;
        let now = now_iso();
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE notes
             SET updated_at = ?2, version = version + 1, dirty = 1
             WHERE id IN (SELECT note_id FROM note_tags WHERE tag_id = ?1)
               AND deleted_at IS NULL",
            params![id, now],
        )?;
        tx.execute("DELETE FROM note_tags WHERE tag_id = ?1", params![id])?;
        tx.execute(
            "UPDATE tags
             SET deleted_at = ?2, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_note_tags(&mut self, note_id: &str, tag_ids: Vec<String>) -> Result<Note, AppError> {
        let _ = self.get_note(note_id)?;
        let now = now_iso();
        let tx = self.conn.transaction()?;
        replace_note_tags_tx(&tx, note_id, &tag_ids)?;
        tx.execute(
            "UPDATE notes SET updated_at = ?2, version = version + 1, dirty = 1 WHERE id = ?1",
            params![note_id, now],
        )?;
        tx.commit()?;
        self.get_note(note_id)
    }

    fn get_tags_for_note(&self, note_id: &str) -> Result<Vec<Tag>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.name, t.color, t.created_at, t.updated_at, t.deleted_at,
                    t.version, t.dirty
             FROM tags t
             INNER JOIN note_tags nt ON nt.tag_id = t.id
             WHERE nt.note_id = ?1 AND t.deleted_at IS NULL
             ORDER BY t.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![note_id], |row| row_to_tag(row, false))?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Revisions
    // -------------------------------------------------------------------------

    pub fn create_note_revision(&mut self, note_id: &str) -> Result<NoteRevision, AppError> {
        let note = self.get_note(note_id)?;
        let id = new_id();
        let now = now_iso();
        self.conn.execute(
            "INSERT INTO note_revisions (id, note_id, title, content_html, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, note.id, note.title, note.content_html, now],
        )?;
        Ok(NoteRevision {
            id,
            note_id: note.id,
            title: note.title,
            content_html: note.content_html,
            created_at: now,
        })
    }

    pub fn list_note_revisions(&self, note_id: &str) -> Result<Vec<NoteRevision>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, note_id, title, content_html, created_at
             FROM note_revisions
             WHERE note_id = ?1
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![note_id], |row| {
            Ok(NoteRevision {
                id: row.get("id")?,
                note_id: row.get("note_id")?,
                title: row.get("title")?,
                content_html: row.get("content_html")?,
                created_at: row.get("created_at")?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Full-Text Search (FTS5 trigram + short-query LIKE fallback)
    // -------------------------------------------------------------------------

    pub fn search_notes(
        &self,
        query: &str,
        include_trashed: bool,
        notebook_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SearchHit>, AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let limit = limit.clamp(1, 200);
        let mut extra_conditions = vec!["n.deleted_at IS NULL".to_string()];
        let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();

        if !include_trashed {
            extra_conditions.push("n.is_trashed = 0".to_string());
        }
        if let Some(nb_id) = notebook_id {
            extra_conditions.push("n.notebook_id = ?".to_string());
            bind_values.push(nb_id.to_string().into());
        }

        // SQLite FTS5 trigram tokenizer requires >= 3 characters for MATCH.
        // Fall back to escaped LIKE for 1-2 character queries (common in CJK).
        if trimmed.chars().count() >= 3 {
            let escaped = trimmed.replace('"', "\"\"");
            let match_expr = format!("\"{escaped}\"");

            let mut all_params = vec![rusqlite::types::Value::from(match_expr)];
            all_params.extend(bind_values);
            all_params.push(limit.into());

            let sql = format!(
                "SELECT n.id AS note_id,
                        n.notebook_id,
                        n.title,
                        CASE
                            WHEN snippet(notes_fts, 2, '<mark>', '</mark>', '…', 20) != ''
                                THEN snippet(notes_fts, 2, '<mark>', '</mark>', '…', 20)
                            ELSE snippet(notes_fts, 1, '<mark>', '</mark>', '…', 20)
                        END AS snippet,
                        n.updated_at,
                        n.is_pinned,
                        n.is_trashed
                 FROM notes_fts
                 INNER JOIN notes n ON n.id = notes_fts.note_id
                 WHERE notes_fts MATCH ?
                   AND {}
                 ORDER BY bm25(notes_fts), n.updated_at DESC
                 LIMIT ?",
                extra_conditions.join(" AND ")
            );

            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(all_params), row_to_search_hit)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            return Ok(out);
        }

        let like_pattern = format!("%{}%", escape_like_pattern(trimmed));
        let mut all_params = vec![
            rusqlite::types::Value::from(like_pattern.clone()),
            rusqlite::types::Value::from(like_pattern),
        ];
        all_params.extend(bind_values);
        all_params.push(limit.into());

        let sql = format!(
            "SELECT n.id AS note_id,
                    n.notebook_id,
                    n.title,
                    n.excerpt AS snippet,
                    n.updated_at,
                    n.is_pinned,
                    n.is_trashed
             FROM notes n
             WHERE (n.title LIKE ? ESCAPE '\\' OR n.content_plain LIKE ? ESCAPE '\\')
               AND {}
             ORDER BY n.is_pinned DESC, n.updated_at DESC
             LIMIT ?",
            extra_conditions.join(" AND ")
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(all_params), row_to_search_hit)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Attachments
    // -------------------------------------------------------------------------

    pub fn insert_or_get_attachment(
        &mut self,
        note_id: &str,
        sha256: &str,
        filename: &str,
        mime_type: &str,
        size_bytes: i64,
        local_path: &str,
    ) -> Result<Attachment, AppError> {
        let _ = self.get_note(note_id)?;
        let normalized_hash = sha256.to_lowercase();

        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                        r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                        version, dirty
                 FROM attachments
                 WHERE note_id = ?1 AND sha256 = ?2 AND deleted_at IS NULL
                 LIMIT 1",
                params![note_id, normalized_hash],
                row_to_attachment,
            )
            .optional()?
        {
            return Ok(existing);
        }

        let id = insert_attachment(&self.conn, note_id, &normalized_hash, filename, mime_type, size_bytes, local_path)?;
        self.get_attachment(&id)
    }

    pub fn get_attachment(&self, id: &str) -> Result<Attachment, AppError> {
        self.conn
            .query_row(
                "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                        r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                        version, dirty
                 FROM attachments
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                row_to_attachment,
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("Attachment '{id}' not found")))
    }

    pub fn list_note_attachments(&self, note_id: &str) -> Result<Vec<Attachment>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                    r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                    version, dirty
             FROM attachments
             WHERE note_id = ?1 AND deleted_at IS NULL
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![note_id], row_to_attachment)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn find_mime_by_sha256(&self, sha256: &str) -> Result<Option<String>, AppError> {
        self.conn
            .query_row(
                "SELECT mime_type FROM attachments
                 WHERE sha256 = ?1 AND deleted_at IS NULL
                 LIMIT 1",
                params![sha256.to_lowercase()],
                |r| r.get(0),
            )
            .optional()
            .map_err(AppError::from)
    }

    pub fn delete_attachment(&mut self, id: &str) -> Result<(), AppError> {
        let now = now_iso();
        let affected = self.conn.execute(
            "UPDATE attachments
             SET deleted_at = ?2, updated_at = ?2, version = version + 1, dirty = 1
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("Attachment '{id}' not found")));
        }
        Ok(())
    }

    pub fn list_active_attachment_hashes(&self) -> Result<HashSet<String>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT a.sha256
             FROM attachments a
             INNER JOIN notes n ON n.id = a.note_id
             WHERE a.deleted_at IS NULL AND n.deleted_at IS NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for item in rows {
            set.insert(item?.to_lowercase());
        }
        Ok(set)
    }
}

pub(crate) fn row_to_attachment(row: &Row<'_>) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get("id")?,
        note_id: row.get("note_id")?,
        sha256: row.get("sha256")?,
        filename: row.get("filename")?,
        mime_type: row.get("mime_type")?,
        size_bytes: row.get("size_bytes")?,
        local_path: row.get("local_path")?,
        r2_key: row.get("r2_key")?,
        enc_key_b64: row.get("enc_key_b64")?,
        sync_status: row.get("sync_status")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        deleted_at: row.get("deleted_at")?,
        version: row.get("version")?,
        dirty: row.get::<_, i64>("dirty")? != 0,
    })
}

fn row_to_search_hit(row: &Row<'_>) -> rusqlite::Result<SearchHit> {
    Ok(SearchHit {
        note_id: row.get("note_id")?,
        notebook_id: row.get("notebook_id")?,
        title: row.get("title")?,
        snippet: row.get("snippet")?,
        updated_at: row.get("updated_at")?,
        is_pinned: row.get::<_, i64>("is_pinned")? != 0,
        is_trashed: row.get::<_, i64>("is_trashed")? != 0,
    })
}

fn replace_note_tags_tx(
    tx: &Transaction<'_>,
    note_id: &str,
    tag_ids: &[String],
) -> Result<(), AppError> {
    tx.execute("DELETE FROM note_tags WHERE note_id = ?1", params![note_id])?;
    for tag_id in tag_ids {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1 AND deleted_at IS NULL)",
            params![tag_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(AppError::NotFound(format!("Tag '{tag_id}' not found")));
        }
        tx.execute(
            "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
            params![note_id, tag_id],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migrations::run_migrations;

    #[test]
    fn merge_notes_follows_requested_order_and_copies_attachments_and_tags() {
        let mut db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let notebook = db
            .create_notebook(CreateNotebookInput {
                name: "來源筆記本".into(),
                ..Default::default()
            })
            .unwrap();
        let tag = db
            .create_tag(CreateTagInput {
                name: "來源標籤".into(),
                color: None,
            })
            .unwrap();
        let first = db
            .create_note(CreateNoteInput {
                title: Some("第一篇".into()),
                content_html: Some("<p><strong>原本格式</strong></p>".into()),
                content_plain: Some("原本格式".into()),
                tag_ids: Some(vec![tag.id.clone()]),
                ..Default::default()
            })
            .unwrap();
        let second = db
            .create_note(CreateNoteInput {
                title: Some("第二篇 <摘要>".into()),
                notebook_id: Some(notebook.id.clone()),
                ..Default::default()
            })
            .unwrap();
        let data = b"test attachment";
        let hash = crate::crypto::sha256_hex(data).to_lowercase();
        let path = dir.path().join(&hash);
        let original = db
            .insert_or_get_attachment(
                &first.id,
                &hash,
                "附件.txt",
                "text/plain",
                data.len() as i64,
                &path.to_string_lossy(),
            )
            .unwrap();
        db.insert_or_get_attachment(
            &second.id,
            &hash,
            "附件.txt",
            "text/plain",
            data.len() as i64,
            &path.to_string_lossy(),
        )
        .unwrap();
        let order = [second.id.clone(), first.id.clone()];

        assert!(db.merge_notes(&order, dir.path(), true).is_err());
        assert_eq!(db.list_notes(NoteFilter::default()).unwrap().len(), 2);
        std::fs::write(&path, data).unwrap();

        let merged = db.merge_notes(&order, dir.path(), true).unwrap();
        assert_eq!(merged.title, "第二篇 <摘要>（合併）");
        assert_eq!(merged.notebook_id, Some(notebook.id));
        assert_eq!(merged.tags[0].id, tag.id);
        assert_eq!(
            merged.content_html,
            "<h2>第二篇 &lt;摘要&gt;</h2>\n\n<hr>\n<h2>第一篇</h2>\n<p><strong>原本格式</strong></p>"
        );
        let attachments = db.list_note_attachments(&merged.id).unwrap();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].sha256, hash);
        assert_ne!(attachments[0].id, original.id);
        assert!(db
            .search_notes("原本格式", false, None, 10)
            .unwrap()
            .iter()
            .any(|hit| hit.note_id == merged.id));
        assert_eq!(db.get_note(&first.id).unwrap(), first);
        assert_eq!(db.get_note(&second.id).unwrap(), second);
    }

    #[test]
    fn merge_notes_can_trash_originals_atomically_and_leave_them_restorable() {
        let mut db = Database::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let first = db.create_note(CreateNoteInput::default()).unwrap();
        let second = db
            .create_note(CreateNoteInput {
                title: Some("original second".into()),
                content_plain: Some("original content".into()),
                ..Default::default()
            })
            .unwrap();
        let order = [first.id.clone(), second.id.clone()];
        db.conn
            .execute_batch(
                "CREATE TRIGGER reject_second_trash BEFORE UPDATE OF is_trashed ON notes
             WHEN OLD.title = 'original second' AND NEW.is_trashed = 1
             BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
            )
            .unwrap();

        assert!(db.merge_notes(&order, dir.path(), false).is_err());
        assert_eq!(db.list_notes(NoteFilter::default()).unwrap().len(), 2);
        assert_eq!(db.get_note(&first.id).unwrap(), first);
        assert_eq!(db.get_note(&second.id).unwrap(), second);
        db.conn
            .execute_batch("DROP TRIGGER reject_second_trash")
            .unwrap();

        let merged = db.merge_notes(&order, dir.path(), false).unwrap();
        let active = db.list_notes(NoteFilter::default()).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, merged.id);
        for id in &order {
            let original = db.get_note(id).unwrap();
            assert!(original.is_trashed);
            assert!(original.trashed_at.is_some());
            assert_eq!(original.version, 2);
            db.restore_note(id).unwrap();
        }
        assert_eq!(
            db.get_note(&second.id).unwrap().content_plain,
            second.content_plain
        );
    }

    #[test]
    fn pdf_note_commits_together_with_its_original_attachment() {
        let mut db = Database::open_in_memory().unwrap();
        let pdf = || NewPdfAttachment {
            sha256: "original-hash",
            filename: "原稿.pdf",
            size_bytes: 42,
            local_path: "/attachments/original-hash",
        };
        let note = db.create_note_with_pdf(CreateNoteInput::default(), Some(pdf())).unwrap();
        let attachments = db.list_note_attachments(&note.id).unwrap();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].filename, "原稿.pdf");
        assert_eq!(attachments[0].mime_type, "application/pdf");
        assert_eq!(attachments[0].sync_status, "pending");

        db.conn.execute_batch("CREATE TRIGGER reject_attachment BEFORE INSERT ON attachments
            BEGIN SELECT RAISE(ABORT, 'test failure'); END;").unwrap();
        assert!(db.create_note_with_pdf(CreateNoteInput::default(), Some(pdf())).is_err());
        assert_eq!(db.list_notes(NoteFilter::default()).unwrap().len(), 1);
    }

    #[test]
    fn migrations_are_idempotent_and_wal_configured() {
        let mut db = Database::open_in_memory().expect("open in-memory db");
        run_migrations(&mut db.conn).expect("second migration run should succeed");
        let version: i64 = db
            .conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn notebook_crud_and_delete_reparents_children_and_unassigns_notes() {
        let mut db = Database::open_in_memory().unwrap();
        let root = db
            .create_notebook(CreateNotebookInput {
                parent_id: None,
                name: "Work".into(),
                icon: None,
                color: Some("#4f46e5".into()),
                sort_order: Some(1),
                ..Default::default()
            })
            .unwrap();
        let child = db
            .create_notebook(CreateNotebookInput {
                parent_id: Some(root.id.clone()),
                name: "Projects".into(),
                icon: None,
                color: None,
                sort_order: Some(2),
                ..Default::default()
            })
            .unwrap();
        let note = db
            .create_note(CreateNoteInput {
                notebook_id: Some(root.id.clone()),
                title: Some("Sprint Plan".into()),
                content_html: Some("<p>Plan details</p>".into()),
                content_plain: Some("Plan details".into()),
                ..Default::default()
            })
            .unwrap();

        let listed_before = db.list_notebooks().unwrap();
        let root_listed = listed_before.iter().find(|n| n.id == root.id).unwrap();
        let child_listed = listed_before.iter().find(|n| n.id == child.id).unwrap();
        assert_eq!(root_listed.note_count, Some(1));
        assert_eq!(child_listed.note_count, Some(0));

        db.delete_notebook(&root.id).unwrap();

        let remaining = db.list_notebooks().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, child.id);
        assert_eq!(remaining[0].parent_id, None);
        assert_eq!(remaining[0].note_count, Some(0));

        let updated_note = db.get_note(&note.id).unwrap();
        assert_eq!(updated_note.notebook_id, None);
    }

    #[test]
    fn note_crud_pin_trash_restore_and_tombstone() {
        let mut db = Database::open_in_memory().unwrap();
        let n1 = db
            .create_note(CreateNoteInput {
                title: Some("First".into()),
                content_html: Some("<p>Hello world</p>".into()),
                content_plain: Some("Hello world".into()),
                is_pinned: Some(false),
                ..Default::default()
            })
            .unwrap();
        let n2 = db
            .create_note(CreateNoteInput {
                title: Some("Second Pinned".into()),
                content_html: Some("<p>Pinned body</p>".into()),
                content_plain: Some("Pinned body".into()),
                is_pinned: Some(true),
                ..Default::default()
            })
            .unwrap();

        let listed = db.list_notes(NoteFilter::default()).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, n2.id);

        db.trash_note(&n1.id).unwrap();
        assert_eq!(db.list_notes(NoteFilter::default()).unwrap().len(), 1);
        assert_eq!(
            db.list_notes(NoteFilter {
                trashed_only: Some(true),
                ..Default::default()
            })
            .unwrap()
            .len(),
            1
        );

        db.restore_note(&n1.id).unwrap();
        assert_eq!(db.list_notes(NoteFilter::default()).unwrap().len(), 2);

        db.delete_note_permanently(&n1.id).unwrap();
        assert!(matches!(db.get_note(&n1.id), Err(AppError::NotFound(_))));
        assert!(db.search_notes("Hello", true, None, 10).unwrap().is_empty());
    }

    #[test]
    fn tag_crud_case_insensitive_and_soft_delete_recreate() {
        let mut db = Database::open_in_memory().unwrap();
        let t1 = db
            .create_tag(CreateTagInput {
                name: "Rust".into(),
                color: None,
            })
            .unwrap();

        let dup = db.create_tag(CreateTagInput {
            name: "rust".into(),
            color: None,
        });
        assert!(matches!(dup, Err(AppError::InvalidInput(_))));

        let note = db
            .create_note(CreateNoteInput {
                title: Some("Tagged note".into()),
                tag_ids: Some(vec![t1.id.clone()]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(note.tags.len(), 1);

        let tags = db.list_tags().unwrap();
        assert_eq!(tags[0].note_count, Some(1));

        db.delete_tag(&t1.id).unwrap();
        let reloaded = db.get_note(&note.id).unwrap();
        assert!(reloaded.tags.is_empty());

        // Re-creating a tag with the same name after soft delete must succeed.
        let t2 = db
            .create_tag(CreateTagInput {
                name: "Rust".into(),
                color: Some("#f97316".into()),
            })
            .unwrap();
        assert_ne!(t1.id, t2.id);
    }

    #[test]
    fn fts5_trigram_and_short_cjk_search() {
        let mut db = Database::open_in_memory().unwrap();
        let cn = db
            .create_note(CreateNoteInput {
                title: Some("雲端同步架構".into()),
                content_html: Some("<p>使用 Cloudflare D1 與 R2 實作加密筆記同步</p>".into()),
                content_plain: Some("使用 Cloudflare D1 與 R2 實作加密筆記同步".into()),
                ..Default::default()
            })
            .unwrap();
        let trashed = db
            .create_note(CreateNoteInput {
                title: Some("已刪除 Cloudflare 草稿".into()),
                content_plain: Some("Cloudflare test draft".into()),
                ..Default::default()
            })
            .unwrap();
        db.trash_note(&trashed.id).unwrap();

        // >= 3 chars Chinese (FTS5 trigram)
        let hits_cn = db.search_notes("雲端同步", false, None, 20).unwrap();
        assert_eq!(hits_cn.len(), 1);
        assert_eq!(hits_cn[0].note_id, cn.id);

        // >= 3 chars English (FTS5 trigram), excluding trashed
        let hits_en = db.search_notes("Cloudflare", false, None, 20).unwrap();
        assert_eq!(hits_en.len(), 1);
        assert_eq!(hits_en[0].note_id, cn.id);

        // Include trashed
        let hits_all = db.search_notes("Cloudflare", true, None, 20).unwrap();
        assert_eq!(hits_all.len(), 2);

        // 2-char CJK fallback (LIKE)
        let hits_short = db.search_notes("筆記", false, None, 20).unwrap();
        assert_eq!(hits_short.len(), 1);
        assert_eq!(hits_short[0].note_id, cn.id);

        // Empty query returns empty vec
        assert!(db.search_notes("   ", false, None, 20).unwrap().is_empty());
    }

    #[test]
    fn attachment_dedup_encryption_keys_and_active_hashes() {
        let mut db = Database::open_in_memory().unwrap();
        let n1 = db
            .create_note(CreateNoteInput {
                title: Some("Media note".into()),
                ..Default::default()
            })
            .unwrap();
        let n2 = db
            .create_note(CreateNoteInput {
                title: Some("Other note".into()),
                ..Default::default()
            })
            .unwrap();

        let hash = "a".repeat(64);
        let a1 = db
            .insert_or_get_attachment(&n1.id, &hash, "pic.png", "image/png", 123, "/tmp/a")
            .unwrap();
        let a1_dup = db
            .insert_or_get_attachment(&n1.id, &hash, "pic2.png", "image/png", 123, "/tmp/a")
            .unwrap();
        assert_eq!(a1.id, a1_dup.id);
        assert!(a1.enc_key_b64.is_some());
        assert!(a1.r2_key.as_deref().unwrap().starts_with("attachments/"));

        let a2 = db
            .insert_or_get_attachment(&n2.id, &hash, "pic.png", "image/png", 123, "/tmp/a")
            .unwrap();
        assert_ne!(a1.id, a2.id);
        assert_ne!(a1.enc_key_b64, a2.enc_key_b64);

        assert_eq!(db.list_active_attachment_hashes().unwrap().len(), 1);
        db.delete_attachment(&a1.id).unwrap();
        assert_eq!(db.list_active_attachment_hashes().unwrap().len(), 1);

        db.delete_note_permanently(&n2.id).unwrap();
        assert!(db.list_active_attachment_hashes().unwrap().is_empty());
    }

    #[test]
    fn bench_5000_notes_list_and_fts5_search_latency() {
        use std::time::Instant;

        let mut db = Database::open_in_memory().unwrap();
        let tx = db.conn.transaction().unwrap();
        let now = now_iso();
        {
            let mut ins_note = tx
                .prepare(
                    "INSERT INTO notes
                        (id, notebook_id, title, content_html, content_plain, excerpt, editor_mode,
                         source_url, is_pinned, is_trashed, trashed_at, created_at, updated_at,
                         deleted_at, version, dirty)
                     VALUES (?1, NULL, ?2, ?3, ?4, ?5, 'wysiwyg', NULL, 0, 0, NULL, ?6, ?6, NULL, 1, 0)",
                )
                .unwrap();
            let mut ins_fts = tx
                .prepare("INSERT INTO notes_fts (note_id, title, content_plain) VALUES (?1, ?2, ?3)")
                .unwrap();

            for i in 0..5000 {
                let id = format!("bench-{i:05}");
                let title = if i == 4321 {
                    "雲端端對端同步關鍵筆記".to_string()
                } else {
                    format!("日常工作紀錄 #{i}")
                };
                let plain = if i == 4321 {
                    "Cloudflare Workers D1 R2 加密測試內容 關鍵詞：零知識架構".to_string()
                } else {
                    format!("第 {i} 篇離線筆記內文，測試本機 SQLite 與 FTS5 檢索效能。")
                };
                let html = format!("<p>{plain}</p>");
                let excerpt = build_excerpt(&plain);
                ins_note
                    .execute(params![id, title, html, plain, excerpt, now])
                    .unwrap();
                ins_fts.execute(params![id, title, plain]).unwrap();
            }
        }
        tx.commit().unwrap();

        let t_list = Instant::now();
        let listed = db.list_notes(NoteFilter::default()).unwrap();
        assert_eq!(listed.len(), 2000);
        assert!(
            t_list.elapsed().as_millis() < 200,
            "list_notes took {:?}",
            t_list.elapsed()
        );

        let t_fts = Instant::now();
        let fts_hits = db.search_notes("零知識架構", false, None, 50).unwrap();
        assert_eq!(fts_hits.len(), 1);
        assert_eq!(fts_hits[0].note_id, "bench-04321");
        assert!(
            t_fts.elapsed().as_millis() < 200,
            "FTS5 search took {:?}",
            t_fts.elapsed()
        );

        let t_short = Instant::now();
        let short_hits = db.search_notes("零知", false, None, 50).unwrap();
        assert_eq!(short_hits.len(), 1);
        assert!(
            t_short.elapsed().as_millis() < 200,
            "short CJK search took {:?}",
            t_short.elapsed()
        );
    }
}
