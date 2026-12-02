use rusqlite::{params, OptionalExtension, Row};

use crate::db::repo::{
    build_excerpt, new_id, now_iso, row_to_attachment, row_to_notebook, row_to_tag, upsert_note_fts,
};
use crate::db::Database;
use crate::error::AppError;
use crate::models::{Attachment, Note, Notebook, Tag};

#[derive(Debug, Clone)]
pub struct DirtyRecord<T> {
    pub data: T,
    pub server_version: i64,
}

#[derive(Debug, Clone)]
pub struct DirtyNoteRecord {
    pub note: Note,
    pub tag_ids: Vec<String>,
    pub server_version: i64,
}

pub struct RemoteNotebookUpsert<'a> {
    pub id: &'a str,
    pub parent_id: Option<&'a str>,
    pub name: &'a str,
    pub icon: Option<&'a str>,
    pub color: Option<&'a str>,
    pub sort_order: i64,
    pub created_at: &'a str,
    pub updated_at: &'a str,
    pub deleted_at: Option<&'a str>,
    pub server_version: i64,
}

pub struct RemoteTagUpsert<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub color: Option<&'a str>,
    pub created_at: &'a str,
    pub updated_at: &'a str,
    pub deleted_at: Option<&'a str>,
    pub server_version: i64,
}

pub struct RemoteNoteUpsert<'a> {
    pub id: &'a str,
    pub notebook_id: Option<&'a str>,
    pub title: &'a str,
    pub content_html: &'a str,
    pub content_plain: &'a str,
    pub editor_mode: &'a str,
    pub source_url: Option<&'a str>,
    pub is_pinned: bool,
    pub is_trashed: bool,
    pub trashed_at: Option<&'a str>,
    pub created_at: &'a str,
    pub updated_at: &'a str,
    pub deleted_at: Option<&'a str>,
    pub tag_ids: &'a [String],
    pub server_version: i64,
}

pub struct RemoteAttachmentUpsert<'a> {
    pub id: &'a str,
    pub note_id: &'a str,
    pub sha256: &'a str,
    pub filename: &'a str,
    pub mime_type: &'a str,
    pub size_bytes: i64,
    pub r2_key: Option<&'a str>,
    pub enc_key_b64: Option<&'a str>,
    pub created_at: &'a str,
    pub updated_at: &'a str,
    pub deleted_at: Option<&'a str>,
    pub server_version: i64,
    pub blob_exists_locally: bool,
    pub local_path: Option<&'a str>,
}

fn row_to_note_raw(row: &Row<'_>) -> rusqlite::Result<Note> {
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
}

impl Database {
    // -------------------------------------------------------------------------
    // sync_state KV helpers
    // -------------------------------------------------------------------------

    pub fn get_sync_state(&self, key: &str) -> Result<Option<String>, AppError> {
        self.conn
            .query_row(
                "SELECT value FROM sync_state WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(AppError::from)
    }

    pub fn set_sync_state(&mut self, key: &str, value: &str) -> Result<(), AppError> {
        self.conn.execute(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_sync_state(&mut self, key: &str) -> Result<(), AppError> {
        self.conn
            .execute("DELETE FROM sync_state WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn count_dirty_items(&self) -> Result<i64, AppError> {
        let count: i64 = self.conn.query_row(
            "SELECT
                (SELECT COUNT(*) FROM notebooks WHERE dirty = 1) +
                (SELECT COUNT(*) FROM tags WHERE dirty = 1) +
                (SELECT COUNT(*) FROM notes WHERE dirty = 1) +
                (SELECT COUNT(*) FROM attachments WHERE dirty = 1)",
            [],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    /// Resets server sync tracking metadata so all local items will be re-synced cleanly
    /// as `baseVersion = 0` against a newly initialized or switched cloud vault.
    pub fn reset_local_sync_metadata(&mut self) -> Result<(), AppError> {
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE notebooks SET server_version = 0, dirty = 1", [])?;
        tx.execute("UPDATE tags SET server_version = 0, dirty = 1", [])?;
        tx.execute("UPDATE notes SET server_version = 0, dirty = 1", [])?;
        tx.execute("UPDATE attachments SET server_version = 0, dirty = 1", [])?;
        tx.execute(
            "UPDATE attachments
             SET sync_status = 'pending'
             WHERE deleted_at IS NULL
               AND sync_status IN ('uploaded', 'downloaded')
               AND local_path IS NOT NULL",
            [],
        )?;
        tx.execute(
            "DELETE FROM sync_state
             WHERE key IN ('sync.last_server_seq', 'sync.last_sync_at', 'sync.last_error')",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Dirty item queries for Push
    // -------------------------------------------------------------------------

    pub fn list_dirty_notebooks(&self) -> Result<Vec<DirtyRecord<Notebook>>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, parent_id, name, icon, color, sort_order,
                    created_at, updated_at, deleted_at, version, dirty, server_version
             FROM notebooks
             WHERE dirty = 1
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DirtyRecord {
                data: row_to_notebook(row, false)?,
                server_version: row.get("server_version")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_dirty_tags(&self) -> Result<Vec<DirtyRecord<Tag>>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, color, created_at, updated_at, deleted_at,
                    version, dirty, server_version
             FROM tags
             WHERE dirty = 1
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DirtyRecord {
                data: row_to_tag(row, false)?,
                server_version: row.get("server_version")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_dirty_notes_with_tags(&self) -> Result<Vec<DirtyNoteRecord>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, notebook_id, title, content_html, content_plain, excerpt,
                    editor_mode, source_url, is_pinned, is_trashed, trashed_at,
                    created_at, updated_at, deleted_at, version, dirty, server_version
             FROM notes
             WHERE dirty = 1
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row_to_note_raw(row)?, row.get::<_, i64>("server_version")?))
        })?;
        let mut raw_list = Vec::new();
        for r in rows {
            raw_list.push(r?);
        }

        let mut out = Vec::with_capacity(raw_list.len());
        for (note, server_version) in raw_list {
            let tag_ids = self.get_note_tag_ids(&note.id)?;
            out.push(DirtyNoteRecord {
                note,
                tag_ids,
                server_version,
            });
        }
        Ok(out)
    }

    pub fn list_dirty_attachments(&self) -> Result<Vec<DirtyRecord<Attachment>>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                    r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                    version, dirty, server_version
             FROM attachments
             WHERE dirty = 1
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DirtyRecord {
                data: row_to_attachment(row)?,
                server_version: row.get("server_version")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_note_tag_ids(&self, note_id: &str) -> Result<Vec<String>, AppError> {
        let mut stmt = self
            .conn
            .prepare("SELECT tag_id FROM note_tags WHERE note_id = ?1 ORDER BY tag_id ASC")?;
        let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Attachment sync queue queries
    // -------------------------------------------------------------------------

    pub fn list_pending_upload_attachments(&self) -> Result<Vec<Attachment>, AppError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                    r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                    version, dirty
             FROM attachments
             WHERE deleted_at IS NULL AND sync_status = 'pending'
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_attachment)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_remote_attachments(
        &self,
        note_id: Option<&str>,
    ) -> Result<Vec<Attachment>, AppError> {
        let mut out = Vec::new();
        if let Some(nid) = note_id {
            let mut stmt = self.conn.prepare(
                "SELECT id, note_id, sha256, filename, mime_type, size_bytes, local_path,
                        r2_key, enc_key_b64, sync_status, created_at, updated_at, deleted_at,
                        version, dirty
                 FROM attachments
                 WHERE deleted_at IS NULL AND sync_status = 'remote' AND note_id = ?1
                 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map(params![nid], row_to_attachment)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT a.id, a.note_id, a.sha256, a.filename, a.mime_type, a.size_bytes,
                        a.local_path, a.r2_key, a.enc_key_b64, a.sync_status, a.created_at,
                        a.updated_at, a.deleted_at, a.version, a.dirty
                 FROM attachments a
                 INNER JOIN notes n ON n.id = a.note_id
                 WHERE a.deleted_at IS NULL AND n.deleted_at IS NULL AND a.sync_status = 'remote'
                 ORDER BY a.created_at ASC
                 LIMIT 20",
            )?;
            let rows = stmt.query_map([], row_to_attachment)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn mark_attachment_sync_status(
        &mut self,
        id: &str,
        status: &str,
        local_path: Option<&str>,
    ) -> Result<(), AppError> {
        if let Some(lp) = local_path {
            self.conn.execute(
                "UPDATE attachments SET sync_status = ?2, local_path = ?3 WHERE id = ?1",
                params![id, status, lp],
            )?;
        } else {
            self.conn.execute(
                "UPDATE attachments SET sync_status = ?2 WHERE id = ?1",
                params![id, status],
            )?;
        }
        Ok(())
    }

    /// Guarded sync completion update: clears `dirty = 0` ONLY if `version` still matches
    /// the local version snapshot that was pushed, preventing silent loss of concurrent edits.
    pub fn mark_item_synced(
        &mut self,
        item_type: &str,
        id: &str,
        pushed_local_version: i64,
        new_server_version: i64,
    ) -> Result<(), AppError> {
        let table = match item_type {
            "notebook" => "notebooks",
            "tag" => "tags",
            "note" => "notes",
            "attachment_meta" => "attachments",
            _ => {
                return Err(AppError::InvalidInput(format!(
                    "Unknown sync item_type '{item_type}'"
                )))
            }
        };
        let sql = format!(
            "UPDATE {table}
             SET server_version = ?1,
                 dirty = CASE WHEN version = ?2 THEN 0 ELSE dirty END
             WHERE id = ?3"
        );
        self.conn
            .execute(&sql, params![new_server_version, pushed_local_version, id])?;
        Ok(())
    }

    pub fn get_note_including_deleted(&self, id: &str) -> Result<Option<Note>, AppError> {
        let mut note = self
            .conn
            .query_row(
                "SELECT id, notebook_id, title, content_html, content_plain, excerpt,
                        editor_mode, source_url, is_pinned, is_trashed, trashed_at,
                        created_at, updated_at, deleted_at, version, dirty
                 FROM notes WHERE id = ?1",
                params![id],
                row_to_note_raw,
            )
            .optional()?;
        if let Some(ref mut n) = note {
            let tag_ids = self.get_note_tag_ids(&n.id)?;
            for tid in tag_ids {
                if let Ok(t) = self.get_tag(&tid) {
                    n.tags.push(t);
                }
            }
        }
        Ok(note)
    }

    pub fn is_note_dirty(&self, id: &str) -> Result<bool, AppError> {
        let dirty: Option<i64> = self
            .conn
            .query_row("SELECT dirty FROM notes WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(dirty.unwrap_or(0) != 0)
    }

    // -------------------------------------------------------------------------
    // Conflict Copy & Remote Upserts
    // -------------------------------------------------------------------------

    /// Preserves unsynced local note edits in a new dirty Conflict Copy note + revision snapshot.
    pub fn create_conflict_copy_for_note(
        &mut self,
        local_note: &Note,
        local_tag_ids: &[String],
    ) -> Result<Note, AppError> {
        let now = now_iso();
        let date_label: String = now.chars().take(16).collect();
        let base_title = if local_note.title.trim().is_empty() {
            "未命名筆記"
        } else {
            local_note.title.trim()
        };
        let conflict_title = format!("{base_title}（衝突副本 {date_label}）");
        let conflict_id = new_id();
        let rev_id = new_id();
        let excerpt = build_excerpt(&local_note.content_plain);

        let tx = self.conn.transaction()?;

        // Save snapshot on original note if it still exists
        let orig_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
            params![local_note.id],
            |r| r.get(0),
        )?;
        if orig_exists {
            tx.execute(
                "INSERT INTO note_revisions (id, note_id, title, content_html, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    rev_id,
                    local_note.id,
                    local_note.title,
                    local_note.content_html,
                    now
                ],
            )?;
        }

        let valid_notebook = match local_note.notebook_id {
            Some(ref nb_id) => {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM notebooks WHERE id = ?1 AND deleted_at IS NULL)",
                    params![nb_id],
                    |r| r.get(0),
                )?;
                if exists {
                    Some(nb_id.clone())
                } else {
                    None
                }
            }
            None => None,
        };

        tx.execute(
            "INSERT INTO notes
                (id, notebook_id, title, content_html, content_plain, excerpt, editor_mode,
                 source_url, is_pinned, is_trashed, trashed_at, created_at, updated_at, deleted_at,
                 version, dirty, server_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, NULL, ?10, ?10, NULL, 1, 1, 0)",
            params![
                conflict_id,
                valid_notebook,
                conflict_title,
                local_note.content_html,
                local_note.content_plain,
                excerpt,
                local_note.editor_mode,
                local_note.source_url,
                i64::from(local_note.is_pinned),
                now
            ],
        )?;

        upsert_note_fts(&tx, &conflict_id, &conflict_title, &local_note.content_plain)?;

        for tid in local_tag_ids {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1 AND deleted_at IS NULL)",
                params![tid],
                |r| r.get(0),
            )?;
            if exists {
                tx.execute(
                    "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
                    params![conflict_id, tid],
                )?;
            }
        }

        tx.commit()?;
        self.get_note(&conflict_id)
    }

    pub fn upsert_remote_notebook(&mut self, item: RemoteNotebookUpsert<'_>) -> Result<(), AppError> {
        let tx = self.conn.transaction()?;
        let valid_parent = match item.parent_id {
            Some(pid) => {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM notebooks WHERE id = ?1)",
                    params![pid],
                    |r| r.get(0),
                )?;
                if exists && pid != item.id {
                    Some(pid)
                } else {
                    None
                }
            }
            None => None,
        };

        tx.execute(
            "INSERT INTO notebooks
                (id, parent_id, name, icon, color, sort_order, created_at, updated_at, deleted_at,
                 version, dirty, server_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?10)
             ON CONFLICT(id) DO UPDATE SET
                parent_id = excluded.parent_id,
                name = excluded.name,
                icon = excluded.icon,
                color = excluded.color,
                sort_order = excluded.sort_order,
                updated_at = excluded.updated_at,
                deleted_at = excluded.deleted_at,
                version = excluded.version,
                dirty = 0,
                server_version = excluded.server_version",
            params![
                item.id,
                valid_parent,
                item.name,
                item.icon,
                item.color,
                item.sort_order,
                item.created_at,
                item.updated_at,
                item.deleted_at,
                item.server_version
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_remote_tag(&mut self, item: RemoteTagUpsert<'_>) -> Result<(), AppError> {
        let tx = self.conn.transaction()?;
        // Resolve case-insensitive active tag name collisions from another device cleanly
        if item.deleted_at.is_none() {
            let conflicting_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL AND id != ?2",
                    params![item.name, item.id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(cid) = conflicting_id {
                let now = now_iso();
                tx.execute(
                    "UPDATE tags SET deleted_at = ?2, updated_at = ?2, version = version + 1, dirty = 1 WHERE id = ?1",
                    params![cid, now],
                )?;
            }
        }

        tx.execute(
            "INSERT INTO tags
                (id, name, color, created_at, updated_at, deleted_at, version, dirty, server_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                color = excluded.color,
                updated_at = excluded.updated_at,
                deleted_at = excluded.deleted_at,
                version = excluded.version,
                dirty = 0,
                server_version = excluded.server_version",
            params![
                item.id,
                item.name,
                item.color,
                item.created_at,
                item.updated_at,
                item.deleted_at,
                item.server_version
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_remote_note(&mut self, item: RemoteNoteUpsert<'_>) -> Result<(), AppError> {
        let tx = self.conn.transaction()?;
        let valid_notebook = match item.notebook_id {
            Some(nb_id) => {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM notebooks WHERE id = ?1)",
                    params![nb_id],
                    |r| r.get(0),
                )?;
                if exists {
                    Some(nb_id)
                } else {
                    None
                }
            }
            None => None,
        };
        let excerpt = build_excerpt(item.content_plain);
        let editor_mode = match item.editor_mode {
            "wysiwyg" | "markdown" | "html" => item.editor_mode,
            _ => "wysiwyg",
        };

        tx.execute(
            "INSERT INTO notes
                (id, notebook_id, title, content_html, content_plain, excerpt, editor_mode,
                 source_url, is_pinned, is_trashed, trashed_at, created_at, updated_at, deleted_at,
                 version, dirty, server_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?15)
             ON CONFLICT(id) DO UPDATE SET
                notebook_id = excluded.notebook_id,
                title = excluded.title,
                content_html = excluded.content_html,
                content_plain = excluded.content_plain,
                excerpt = excluded.excerpt,
                editor_mode = excluded.editor_mode,
                source_url = excluded.source_url,
                is_pinned = excluded.is_pinned,
                is_trashed = excluded.is_trashed,
                trashed_at = excluded.trashed_at,
                updated_at = excluded.updated_at,
                deleted_at = excluded.deleted_at,
                version = excluded.version,
                dirty = 0,
                server_version = excluded.server_version",
            params![
                item.id,
                valid_notebook,
                item.title,
                item.content_html,
                item.content_plain,
                excerpt,
                editor_mode,
                item.source_url,
                i64::from(item.is_pinned),
                i64::from(item.is_trashed),
                item.trashed_at,
                item.created_at,
                item.updated_at,
                item.deleted_at,
                item.server_version
            ],
        )?;

        tx.execute("DELETE FROM note_tags WHERE note_id = ?1", params![item.id])?;
        if item.deleted_at.is_some() {
            tx.execute("DELETE FROM notes_fts WHERE note_id = ?1", params![item.id])?;
        } else {
            upsert_note_fts(&tx, item.id, item.title, item.content_plain)?;
            for tid in item.tag_ids {
                let tag_exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1 AND deleted_at IS NULL)",
                    params![tid],
                    |r| r.get(0),
                )?;
                if tag_exists {
                    tx.execute(
                        "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
                        params![item.id, tid],
                    )?;
                }
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn upsert_remote_attachment(
        &mut self,
        item: RemoteAttachmentUpsert<'_>,
    ) -> Result<(), AppError> {
        let note_exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
            params![item.note_id],
            |r| r.get(0),
        )?;
        if !note_exists {
            return Ok(());
        }

        let sync_status = if item.blob_exists_locally {
            "downloaded"
        } else {
            "remote"
        };

        self.conn.execute(
            "INSERT INTO attachments
                (id, note_id, sha256, filename, mime_type, size_bytes, local_path, r2_key,
                 enc_key_b64, sync_status, created_at, updated_at, deleted_at, version, dirty, server_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0, ?14)
             ON CONFLICT(id) DO UPDATE SET
                filename = excluded.filename,
                mime_type = excluded.mime_type,
                size_bytes = excluded.size_bytes,
                local_path = COALESCE(attachments.local_path, excluded.local_path),
                r2_key = excluded.r2_key,
                enc_key_b64 = excluded.enc_key_b64,
                sync_status = CASE
                    WHEN excluded.sync_status = 'downloaded' THEN 'downloaded'
                    ELSE attachments.sync_status
                END,
                updated_at = excluded.updated_at,
                deleted_at = excluded.deleted_at,
                version = excluded.version,
                dirty = 0,
                server_version = excluded.server_version",
            params![
                item.id,
                item.note_id,
                item.sha256.to_lowercase(),
                item.filename,
                item.mime_type,
                item.size_bytes,
                item.local_path,
                item.r2_key,
                item.enc_key_b64,
                sync_status,
                item.created_at,
                item.updated_at,
                item.deleted_at,
                item.server_version
            ],
        )?;
        Ok(())
    }
}
