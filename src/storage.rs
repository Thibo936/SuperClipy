use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const PREVIEW_MAX_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentType {
    Text,
    Image,
    File,
}

impl std::fmt::Display for ContentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContentType::Text => write!(f, "text"),
            ContentType::Image => write!(f, "image"),
            ContentType::File => write!(f, "file"),
        }
    }
}

impl ContentType {
    pub fn from_db_str(s: &str) -> Self {
        match s {
            "image" => ContentType::Image,
            "file" => ContentType::File,
            _ => ContentType::Text,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryFilter {
    All,
    Pinned,
    Text,
    Image,
    File,
}

#[derive(Debug, Clone)]
pub struct ClipboardEntry {
    pub id: i64,
    pub content_type: ContentType,
    pub content: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub content_hash: Option<String>,
    pub image_data: Option<Vec<u8>>,
    pub source_app: Option<String>,
    pub created_at: DateTime<Utc>,
    pub pinned: bool,
}

impl ClipboardEntry {
    pub fn preview(&self) -> String {
        match self.content_type {
            ContentType::Text => {
                let collapsed = collapse_whitespace(&self.content);
                truncate_chars(&collapsed, PREVIEW_MAX_CHARS)
            }
            ContentType::Image => {
                let size = self.image_data.as_ref().map(|d| d.len()).unwrap_or(0);
                if let Some(dims) = self.content.strip_prefix("image_") {
                    format!("Image {dims} ({})", human_file_size(size))
                } else {
                    format!("Image ({})", human_file_size(size))
                }
            }
            ContentType::File => {
                let paths: Vec<&str> = self
                    .content
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                match paths.len() {
                    0 => "(fichier)".to_string(),
                    1 => Path::new(paths[0])
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(paths[0])
                        .to_string(),
                    n => {
                        let first = Path::new(paths[0])
                            .file_name()
                            .and_then(|f| f.to_str())
                            .unwrap_or(paths[0]);
                        truncate_chars(&format!("{n} fichiers — {first}, …"), PREVIEW_MAX_CHARS)
                    }
                }
            }
        }
    }

    pub fn metadata_summary(&self) -> String {
        use chrono::Local;
        let type_str = match self.content_type {
            ContentType::Text => "Texte",
            ContentType::Image => "Image",
            ContentType::File => "Fichier",
        };
        let ts = self.created_at.with_timezone(&Local).format("%d/%m %H:%M");
        match &self.source_app {
            Some(app) if !app.trim().is_empty() => format!("{ts} · {type_str} · {app}"),
            _ => format!("{ts} · {type_str}"),
        }
    }
}

pub fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_ws = false;
    for ch in input.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut truncated: String = s.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    }
}

pub fn human_file_size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    if bytes < 1024 {
        format!("{bytes} o")
    } else if (bytes as f64) < MB {
        format!("{:.1} Ko", bytes as f64 / KB)
    } else {
        format!("{:.1} Mo", bytes as f64 / MB)
    }
}

/// Parse timestamps written either as RFC 3339 (current format) or SQLite's
/// legacy `CURRENT_TIMESTAMP` format (`YYYY-MM-DD HH:MM:SS`).
pub fn parse_db_timestamp(raw: &str) -> DateTime<Utc> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return dt.with_timezone(&Utc);
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S") {
        return naive.and_utc();
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f") {
        return naive.and_utc();
    }
    Utc::now()
}

fn escape_like_pattern(query: &str) -> String {
    let mut escaped = String::with_capacity(query.len() + 2);
    escaped.push('%');
    for ch in query.chars() {
        match ch {
            '%' | '_' | '\\' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped.push('%');
    escaped
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipboardEntry> {
    let raw_ts: String = row.get(6)?;
    Ok(ClipboardEntry {
        id: row.get(0)?,
        content_type: ContentType::from_db_str(&row.get::<_, String>(1)?),
        content: row.get(2)?,
        content_hash: row.get(3)?,
        image_data: row.get(4)?,
        source_app: row.get(5)?,
        created_at: parse_db_timestamp(&raw_ts),
        pinned: row.get(7)?,
    })
}

#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
}

impl Storage {
    pub fn new() -> Result<Self> {
        let db_path = Self::db_path()?;
        Self::open(&db_path)
    }

    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).context("Failed to create data directory")?;
        }
        let conn = Connection::open(db_path).context("Failed to open database")?;
        let storage = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        storage.init_schema()?;
        Ok(storage)
    }

    #[cfg(test)]
    pub fn new_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("Failed to open in-memory database")?;
        let storage = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        storage.init_schema()?;
        Ok(storage)
    }

    fn db_path() -> Result<PathBuf> {
        let dir = dirs::data_dir()
            .context("Could not determine data directory")?
            .join("superclipy");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join("history.db"))
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content_type TEXT NOT NULL DEFAULT 'text',
                content TEXT NOT NULL DEFAULT '',
                content_hash TEXT,
                image_data BLOB,
                source_app TEXT,
                created_at TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;

        // Migrate legacy MVP databases created without `content_hash`.
        let has_hash_col: bool = {
            let mut stmt = conn.prepare("PRAGMA table_info(entries)")?;
            let cols = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            cols.iter().any(|c| c == "content_hash")
        };
        if !has_hash_col {
            conn.execute("ALTER TABLE entries ADD COLUMN content_hash TEXT", [])?;
        }

        conn.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_created_at ON entries(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_pinned ON entries(pinned DESC, created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_content_hash ON entries(content_type, content_hash);
            "#,
        )?;
        Ok(())
    }

    pub fn add_entry(
        &self,
        content_type: ContentType,
        content: &str,
        content_hash: Option<&str>,
        image_data: Option<Vec<u8>>,
        source_app: Option<&str>,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO entries (content_type, content, content_hash, image_data, source_app, created_at, pinned)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            params![
                content_type.to_string(),
                content,
                content_hash,
                image_data,
                source_app,
                now,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn get_by_id(&self, id: i64) -> Result<Option<ClipboardEntry>> {
        let conn = self.conn.lock().unwrap();
        let entry = conn
            .query_row(
                "SELECT id, content_type, content, content_hash, image_data, source_app, created_at, pinned
                 FROM entries
                 WHERE id = ?1",
                params![id],
                row_to_entry,
            )
            .optional()?;
        Ok(entry)
    }

    pub fn get_recent(&self, limit: usize) -> Result<Vec<ClipboardEntry>> {
        self.query_entries("", EntryFilter::All, limit)
    }

    #[cfg(test)]
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<ClipboardEntry>> {
        self.query_entries(query, EntryFilter::All, limit)
    }

    pub fn query_entries(
        &self,
        query: &str,
        filter: EntryFilter,
        limit: usize,
    ) -> Result<Vec<ClipboardEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut conditions = Vec::<String>::new();
        let mut values = Vec::<rusqlite::types::Value>::new();

        match filter {
            EntryFilter::All => {}
            EntryFilter::Pinned => conditions.push("pinned = 1".to_string()),
            EntryFilter::Text => conditions.push("content_type = 'text'".to_string()),
            EntryFilter::Image => conditions.push("content_type = 'image'".to_string()),
            EntryFilter::File => conditions.push("content_type = 'file'".to_string()),
        }

        let trimmed = query.trim();
        if !trimmed.is_empty() {
            conditions.push("content LIKE ? ESCAPE '\\'".to_string());
            values.push(escape_like_pattern(trimmed).into());
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        values.push((limit as i64).into());

        let sql = format!(
            "SELECT id, content_type, content, content_hash, image_data, source_app, created_at, pinned
             FROM entries
             {where_clause}
             ORDER BY pinned DESC, created_at DESC, id DESC
             LIMIT ?"
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_entry)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Move an entry back to the top of the list (e.g. when re-copied from history).
    pub fn touch_entry(&self, id: i64) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE entries SET created_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    pub fn toggle_pin(&self, id: i64) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE entries SET pinned = NOT pinned WHERE id = ?1",
            params![id],
        )?;
        let pinned: bool = conn.query_row(
            "SELECT pinned FROM entries WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        Ok(pinned)
    }

    pub fn delete_entry(&self, id: i64) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM entries WHERE id = ?1 AND pinned = 0",
            params![id],
        )?;
        Ok(affected > 0)
    }

    pub fn clear_unpinned(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute("DELETE FROM entries WHERE pinned = 0", [])?;
        Ok(affected)
    }

    pub fn cleanup_old(&self, max_entries: usize) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM entries WHERE pinned = 0 AND id NOT IN (
                SELECT id FROM entries
                WHERE pinned = 0
                ORDER BY created_at DESC, id DESC
                LIMIT ?1
            )",
            params![max_entries as i64],
        )?;
        Ok(affected)
    }

    pub fn count(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count: usize = conn.query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))?;
        Ok(count)
    }

    /// Check if the latest entry matches the given content hash and type.
    #[cfg(test)]
    pub fn is_latest_duplicate(
        &self,
        content_hash: &str,
        content_type: ContentType,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let count: usize = conn.query_row(
            "SELECT COUNT(*) FROM entries
             WHERE content_hash = ?1 AND content_type = ?2
             AND id = (SELECT MAX(id) FROM entries)",
            params![content_hash, content_type.to_string()],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// Check whether a matching entry already exists anywhere in the history.
    pub fn find_by_hash(
        &self,
        content_hash: &str,
        content_type: ContentType,
    ) -> Result<Option<i64>> {
        let conn = self.conn.lock().unwrap();
        let id = conn
            .query_row(
                "SELECT id FROM entries
                 WHERE content_hash = ?1 AND content_type = ?2
                 ORDER BY created_at DESC, id DESC
                 LIMIT 1",
                params![content_hash, content_type.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    #[test]
    fn parse_rfc3339_and_legacy_sqlite_timestamps() {
        let rfc = parse_db_timestamp("2026-05-14T10:30:45+00:00");
        assert_eq!(rfc.year(), 2026);
        assert_eq!(rfc.format("%Y-%m-%d %H:%M:%S").to_string(), "2026-05-14 10:30:45");

        let legacy = parse_db_timestamp("2025-01-09 08:15:22");
        assert_eq!(legacy.year(), 2025);
        assert_eq!(
            legacy.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2025-01-09 08:15:22"
        );
    }

    #[test]
    fn preview_counts_unicode_chars_not_bytes() {
        // 75 accented chars = 150 UTF-8 bytes, must NOT be truncated with ellipsis.
        let accented = "é".repeat(75);
        let entry = ClipboardEntry {
            id: 1,
            content_type: ContentType::Text,
            content: accented.clone(),
            content_hash: None,
            image_data: None,
            source_app: None,
            created_at: Utc::now(),
            pinned: false,
        };
        assert_eq!(entry.preview(), accented);

        let long = "é".repeat(90);
        let long_entry = ClipboardEntry {
            content: long,
            ..entry
        };
        let p = long_entry.preview();
        assert!(p.ends_with('…'));
        assert_eq!(p.chars().count(), 81);
    }

    #[test]
    fn preview_formats_images_and_files() {
        let img = ClipboardEntry {
            id: 1,
            content_type: ContentType::Image,
            content: "image_1920x1080".into(),
            content_hash: None,
            image_data: Some(vec![0u8; 2048]),
            source_app: None,
            created_at: Utc::now(),
            pinned: false,
        };
        assert_eq!(img.preview(), "Image 1920x1080 (2.0 Ko)");

        let single_file = ClipboardEntry {
            content_type: ContentType::File,
            content: "/home/user/Documents/rapport.pdf".into(),
            image_data: None,
            ..img.clone()
        };
        assert_eq!(single_file.preview(), "rapport.pdf");

        let multi_file = ClipboardEntry {
            content_type: ContentType::File,
            content: "/tmp/a.png\n/tmp/b.png\n/tmp/c.png".into(),
            image_data: None,
            ..img
        };
        assert_eq!(multi_file.preview(), "3 fichiers — a.png, …");
    }

    #[test]
    fn storage_crud_search_pin_cleanup_and_dedup() {
        let storage = Storage::new_in_memory().unwrap();

        let id1 = storage
            .add_entry(ContentType::Text, "hello world", Some("h1"), None, None)
            .unwrap();
        let id2 = storage
            .add_entry(ContentType::Text, "100% rust_code", Some("h2"), None, Some("kitty"))
            .unwrap();
        let id3 = storage
            .add_entry(ContentType::Image, "image_2x2", Some("h3"), Some(vec![1, 2, 3]), None)
            .unwrap();

        assert_eq!(storage.count().unwrap(), 3);
        assert!(storage.is_latest_duplicate("h3", ContentType::Image).unwrap());
        assert!(!storage.is_latest_duplicate("h1", ContentType::Text).unwrap());
        assert_eq!(storage.find_by_hash("h2", ContentType::Text).unwrap(), Some(id2));
        assert_eq!(storage.get_by_id(id2).unwrap().unwrap().source_app.as_deref(), Some("kitty"));

        // Escaped LIKE wildcards: searching "100%" matches only entry 2.
        let found = storage.search("100%", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, id2);

        // Pin entry 1 and verify delete_entry / clear_unpinned / cleanup_old preserve it.
        assert!(storage.toggle_pin(id1).unwrap());
        assert!(!storage.delete_entry(id1).unwrap());
        assert_eq!(storage.query_entries("", EntryFilter::Pinned, 10).unwrap().len(), 1);
        assert_eq!(storage.query_entries("", EntryFilter::Image, 10).unwrap().len(), 1);

        let cleaned = storage.cleanup_old(1).unwrap();
        assert_eq!(cleaned, 1);
        assert!(storage.get_by_id(id1).unwrap().is_some());
        assert!(storage.get_by_id(id2).unwrap().is_none());
        assert!(storage.get_by_id(id3).unwrap().is_some());

        let cleared = storage.clear_unpinned().unwrap();
        assert_eq!(cleared, 1);
        assert_eq!(storage.count().unwrap(), 1);
        assert!(storage.get_by_id(id1).unwrap().is_some());
    }

    #[test]
    fn migrates_legacy_schema_without_content_hash() {
        let tmp = std::env::temp_dir().join(format!(
            "superclipy-migration-test-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        {
            let conn = Connection::open(&tmp).unwrap();
            conn.execute_batch(
                "CREATE TABLE entries (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    content_type TEXT NOT NULL DEFAULT 'text',
                    content TEXT NOT NULL DEFAULT '',
                    image_data BLOB,
                    source_app TEXT,
                    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                    pinned BOOLEAN DEFAULT 0
                );
                INSERT INTO entries (content_type, content, created_at)
                VALUES ('text', 'legacy item', '2024-06-01 12:00:00');",
            )
            .unwrap();
        }

        let storage = Storage::open(&tmp).unwrap();
        let entries = storage.get_recent(10).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "legacy item");
        assert_eq!(entries[0].created_at.year(), 2024);
        assert!(entries[0].content_hash.is_none());

        storage
            .add_entry(ContentType::Text, "new item", Some("newhash"), None, None)
            .unwrap();
        assert_eq!(storage.count().unwrap(), 2);

        let _ = std::fs::remove_file(&tmp);
    }
}
