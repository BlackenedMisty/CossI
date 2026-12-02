// SPDX-License-Identifier: MPL-2.0

//! Per-project chat history.

use rusqlite::{Connection, params};
use std::path::PathBuf;

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open() -> Option<Self> {
        let dir = dirs::data_dir()?.join("cossi");
        std::fs::create_dir_all(&dir).ok()?;
        let conn = Connection::open(dir.join("cossi.db")).ok()?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS messages (
                 id INTEGER PRIMARY KEY,
                 project TEXT NOT NULL,
                 role TEXT NOT NULL,
                 content TEXT NOT NULL,
                 created_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE INDEX IF NOT EXISTS messages_project ON messages(project, id);
             CREATE TABLE IF NOT EXISTS project (
                 path TEXT PRIMARY KEY,
                 last_opened TEXT NOT NULL DEFAULT (datetime('now'))
             );",
        )
        .ok()?;
        Some(Self { conn })
    }

    pub fn messages(&self, project: &str) -> Vec<(String, String)> {
        let Ok(mut statement) = self
            .conn
            .prepare("SELECT role, content FROM messages WHERE project = ?1 ORDER BY id")
        else {
            return Vec::new();
        };
        statement
            .query_map(params![project], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn add(&self, project: &str, role: &str, content: &str) {
        let _ = self.conn.execute(
            "INSERT INTO messages (project, role, content) VALUES (?1, ?2, ?3)",
            params![project, role, content],
        );
    }

    pub fn clear(&self, project: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM messages WHERE project = ?1", params![project]);
    }

    pub fn touch_project(&self, project: &str) {
        let _ = self.conn.execute(
            "INSERT INTO project (path) VALUES (?1)
             ON CONFLICT(path) DO UPDATE SET last_opened = datetime('now')",
            params![project],
        );
    }
}

pub fn project_key(path: &PathBuf) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.clone())
        .display()
        .to_string()
}
