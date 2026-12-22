use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    fn from_str(s: &str) -> Self {
        match s {
            "image" => ContentType::Image,
            "file" => ContentType::File,
            _ => ContentType::Text,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ClipboardEntry {
    pub id: i64,
    pub content_type: ContentType,
    pub content: String,
    pub image_data: Option<Vec<u8>>,
    pub source_app: Option<String>,
    pub created_at: DateTime<Utc>,
    pub pinned: bool,
}

impl ClipboardEntry {
    pub fn preview(&self) -> String {
        match self.content_type {
            ContentType::Text => {
                let cleaned: String = self
                    .content
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                let truncated: String = cleaned.chars().take(80).collect();
                if cleaned.len() > 80 {
                    format!("{}…", truncated)
                } else {
                    truncated
                }
            }
            ContentType::Image => {
                format!("🖼 Image ({} bytes)", self.image_data.as_ref().map(|d| d.len()).unwrap_or(0))
            }
            ContentType::File => {
                format!("📁 {}", self.content)
            }
        }
    }
}

#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
}

impl Storage {
    pub fn new() -> Result<Self> {
        let db_path = Self::db_path()?;
        let conn = Connection::open(&db_path)
            .context("Failed to open database")?;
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
                image_data BLOB,
                source_app TEXT,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                pinned BOOLEAN DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_created_at ON entries(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_pinned ON entries(pinned DESC, created_at DESC);

            CREATE TABLE IF NOT EXISTS exclusions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                app_pattern TEXT NOT NULL UNIQUE
            );
            "#,
        )?;
        Ok(())
    }

    pub fn add_entry(
        &self,
        content_type: ContentType,
        content: &str,
        image_data: Option<Vec<u8>>,
        source_app: Option<&str>,
    ) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO entries (content_type, content, image_data, source_app) VALUES (?1, ?2, ?3, ?4)",
            params![
                content_type.to_string(),
                content,
                image_data,
                source_app,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn get_recent(&self, limit: usize) -> Result<Vec<ClipboardEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content_type, content, image_data, source_app, created_at, pinned
             FROM entries
             ORDER BY pinned DESC, created_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |row| {
            Ok(ClipboardEntry {
                id: row.get(0)?,
                content_type: ContentType::from_str(&row.get::<_, String>(1)?),
                content: row.get(2)?,
                image_data: row.get(3)?,
                source_app: row.get(4)?,
                created_at: row.get::<_, String>(5)?.parse().unwrap_or_else(|_| Utc::now()),
                pinned: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<ClipboardEntry>> {
        let conn = self.conn.lock().unwrap();
        let pattern = format!("%{}%", query);
        let mut stmt = conn.prepare(
            "SELECT id, content_type, content, image_data, source_app, created_at, pinned
             FROM entries
             WHERE content LIKE ?1
             ORDER BY pinned DESC, created_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![pattern, limit], |row| {
            Ok(ClipboardEntry {
                id: row.get(0)?,
                content_type: ContentType::from_str(&row.get::<_, String>(1)?),
                content: row.get(2)?,
                image_data: row.get(3)?,
                source_app: row.get(4)?,
                created_at: row.get::<_, String>(5)?.parse().unwrap_or_else(|_| Utc::now()),
                pinned: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn toggle_pin(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE entries SET pinned = NOT pinned WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_entry(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM entries WHERE id = ?1 AND pinned = 0", params![id])?;
        Ok(())
    }

    pub fn cleanup_old(&self, max_entries: usize) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM entries WHERE pinned = 0 AND id NOT IN (
                SELECT id FROM entries WHERE pinned = 0 ORDER BY created_at DESC LIMIT ?1
            )",
            params![max_entries],
        )?;
        Ok(())
    }

    pub fn count(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count: usize = conn.query_row(
            "SELECT COUNT(*) FROM entries",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Check if the latest entry matches the given content (to avoid duplicates)
    pub fn is_duplicate(&self, content: &str, content_type: &ContentType) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let count: usize = conn.query_row(
            "SELECT COUNT(*) FROM entries WHERE content = ?1 AND content_type = ?2
             AND id = (SELECT MAX(id) FROM entries)",
            params![content, content_type.to_string()],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }
}
