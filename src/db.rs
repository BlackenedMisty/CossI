// SPDX-License-Identifier: MPL-2.0

//! Per-project chat history.

use rusqlite::{Connection, params};
use std::path::PathBuf;

pub struct Db {
    conn: Connection,
}

impl Db {
    /// Open the database, returning the underlying error instead of silently
    /// falling back to `None`.
    pub fn open_result() -> Result<Self, String> {
        let dir = dirs::data_dir()
            .ok_or_else(|| "no data directory available".to_string())?
            .join("cossi");
        std::fs::create_dir_all(&dir)
            .map_err(|why| format!("could not create data dir {}: {why}", dir.display()))?;
        let conn = Connection::open(dir.join("cossi.db")).map_err(|why| {
            format!(
                "could not open database {}: {why}",
                dir.join("cossi.db").display()
            )
        })?;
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
             CREATE TABLE IF NOT EXISTS assistants (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 model TEXT NOT NULL,
                 lane INTEGER NOT NULL DEFAULT 0,
                 num_ctx INTEGER NOT NULL DEFAULT 32768,
                 temperature REAL NOT NULL DEFAULT 0.2,
                 top_p REAL NOT NULL DEFAULT 0.9,
                 system_prompt TEXT NOT NULL DEFAULT '',
                 skills TEXT NOT NULL DEFAULT '',
                 tools TEXT NOT NULL DEFAULT 'read',
                 voice INTEGER NOT NULL DEFAULT 0,
                 kokoro_voice TEXT NOT NULL DEFAULT 'af_heart'
             );
             CREATE TABLE IF NOT EXISTS project (
                 path TEXT PRIMARY KEY,
                 last_opened TEXT NOT NULL DEFAULT (datetime('now'))
             );",
        )
        .map_err(|why| format!("could not initialise database: {why}"))?;
        // Migrations for existing databases (ignore "duplicate column" errors).
        let _ = conn.execute(
            "ALTER TABLE assistants ADD COLUMN fallback_lane INTEGER",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE assistants ADD COLUMN model_locked INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE assistants ADD COLUMN knowledge_paths TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE assistants ADD COLUMN init_files TEXT NOT NULL DEFAULT ''",
            [],
        );
        Ok(Self { conn })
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
        if let Err(why) = self.conn.execute(
            "INSERT INTO messages (project, role, content) VALUES (?1, ?2, ?3)",
            params![project, role, content],
        ) {
            eprintln!("failed to save message: {why}");
        }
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

#[derive(Clone, Debug)]
pub struct Assistant {
    pub id: String,
    pub name: String,
    pub model: String,
    pub lane: usize,
    pub num_ctx: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub system_prompt: String,
    pub skills: String,
    pub tools: String,
    pub voice: bool,
    pub kokoro_voice: String,
    /// Lane to fall back to (e.g. NAS->local) when the primary lane is busy.
    pub fallback_lane: Option<usize>,
    /// Model is locked at creation; only `lane`/`fallback_lane` may change.
    pub model_locked: bool,
    /// Knowledge sources to embed for this assistant (e.g. plans.md, NAS runbook, ~/dev/playground).
    pub knowledge_paths: Vec<String>,
    /// Init files pulled on start (plans.md, AGENTS.md, SKILL.md, DAZ_LINE.md...).
    pub init_files: Vec<String>,
}

impl Db {
    pub fn assistants(&self) -> Vec<Assistant> {
        let Ok(mut statement) = self.conn.prepare(
            "SELECT id, name, model, lane, num_ctx, temperature, top_p, system_prompt,
                    skills, tools, voice, kokoro_voice,
                    fallback_lane, model_locked, knowledge_paths, init_files
             FROM assistants ORDER BY name",
        ) else {
            return Vec::new();
        };
        statement
            .query_map([], |row| {
                Ok(Assistant {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    model: row.get(2)?,
                    lane: row.get::<_, i64>(3)? as usize,
                    num_ctx: row.get::<_, i64>(4)? as u32,
                    temperature: row.get::<_, f64>(5)? as f32,
                    top_p: row.get::<_, f64>(6)? as f32,
                    system_prompt: row.get(7)?,
                    skills: row.get(8)?,
                    tools: row.get(9)?,
                    voice: row.get::<_, i64>(10)? != 0,
                    kokoro_voice: row.get(11)?,
                    fallback_lane: row.get::<_, Option<i64>>(12)?.map(|v| v as usize),
                    model_locked: row.get::<_, i64>(13)? != 0,
                    knowledge_paths: parse_csv(row.get::<_, String>(14)?),
                    init_files: parse_csv(row.get::<_, String>(15)?),
                })
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn save_assistant(&self, assistant: &Assistant) {
        let _ = self.conn.execute(
            "INSERT INTO assistants
                (id, name, model, lane, num_ctx, temperature, top_p, system_prompt,
                 skills, tools, voice, kokoro_voice, fallback_lane, model_locked, knowledge_paths, init_files)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
             ON CONFLICT(id) DO UPDATE SET
                name=?2, model=?3, lane=?4, num_ctx=?5, temperature=?6, top_p=?7,
                system_prompt=?8, skills=?9, tools=?10, voice=?11, kokoro_voice=?12,
                fallback_lane=?13, model_locked=?14, knowledge_paths=?15, init_files=?16",
            params![
                assistant.id,
                assistant.name,
                assistant.model,
                assistant.lane as i64,
                assistant.num_ctx as i64,
                assistant.temperature as f64,
                assistant.top_p as f64,
                assistant.system_prompt,
                assistant.skills,
                assistant.tools,
                if assistant.voice { 1 } else { 0 },
                assistant.kokoro_voice,
                assistant.fallback_lane.map(|v| v as i64),
                if assistant.model_locked { 1 } else { 0 },
                assistant.knowledge_paths.join(","),
                assistant.init_files.join(","),
            ],
        );
    }

    pub fn delete_assistant(&self, id: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM assistants WHERE id = ?1", params![id]);
    }
}

pub fn project_key(path: &PathBuf) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.clone())
        .display()
        .to_string()
}

fn parse_csv(s: String) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}
