use chrono::{DateTime, Utc};
use oxide_protocol::{
    DriverKind, McpServerConfig, McpTransport, MemoryEntry, SearchHit, Session, TimelineEntry,
    VoiceConfig, Workspace,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

use crate::error::{OxideError, OxideResult};

/// A chat was written or removed; chat sync listens to these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreChange {
    Saved(Uuid),
    Deleted(Uuid),
}

/// Thread-safe bundled SQLite persistence for sessions, cross-driver project memory,
/// MCP server configs, voice settings, and spend telemetry.
pub struct OxideStore {
    conn: Mutex<Connection>,
    persistent: bool,
    changes: tokio::sync::broadcast::Sender<StoreChange>,
}

impl OxideStore {
    pub fn open_file(path: impl AsRef<Path>) -> OxideResult<Self> {
        if let Some(parent) = path.as_ref().parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let store = Self {
            conn: Mutex::new(conn),
            persistent: true,
            changes: tokio::sync::broadcast::channel(1024).0,
        };
        store.migrate()?;
        Ok(store)
    }

    /// False for the in-memory store used by tests.
    pub fn is_persistent(&self) -> bool {
        self.persistent
    }

    pub fn open_in_memory() -> OxideResult<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Mutex::new(conn),
            persistent: false,
            changes: tokio::sync::broadcast::channel(1024).0,
        };
        store.migrate()?;
        Ok(store)
    }

    fn lock(&self) -> OxideResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| OxideError::InvalidInput("storage mutex poisoned".into()))
    }

    fn migrate(&self) -> OxideResult<()> {
        let conn = self.lock()?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS project_memory (
                id TEXT PRIMARY KEY,
                repo_path TEXT NOT NULL,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                source_driver TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(repo_path, key)
            );

            CREATE TABLE IF NOT EXISTS mcp_servers (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS session_tombstones (
                id TEXT PRIMARY KEY,
                deleted_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS workspaces (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                path TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS sessions_fts USING fts5(
                session_id UNINDEXED,
                title,
                repo_path,
                body
            );
            "#,
        )?;
        // Backfill FTS5 index once for any pre-existing sessions.
        let missing: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE id NOT IN (SELECT session_id FROM sessions_fts)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if missing > 0 {
            let mut stmt = conn.prepare("SELECT payload FROM sessions")?;
            let payloads: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .filter_map(|r| r.ok())
                .collect();
            drop(stmt);
            for raw in payloads {
                if let Ok(sess) = serde_json::from_str::<Session>(&raw) {
                    let _ = Self::upsert_fts(&conn, &sess);
                }
            }
        }
        Ok(())
    }

    fn session_fts_body(session: &Session) -> String {
        let mut body = String::new();
        if let Some(src) = &session.source {
            body.push_str(&src.app);
            body.push(' ');
            body.push_str(&src.project_dir);
            body.push('\n');
        }
        if let Some(g) = &session.group {
            body.push_str(g);
            body.push('\n');
        }
        for entry in &session.timeline {
            match entry {
                TimelineEntry::UserPrompt { text, .. }
                | TimelineEntry::AssistantMessage { text, .. } => {
                    body.push_str(text);
                    body.push('\n');
                }
                TimelineEntry::ToolCall { tool_name, detail, .. } => {
                    body.push_str(tool_name);
                    body.push(' ');
                    body.push_str(detail);
                    body.push('\n');
                }
                _ => {}
            }
        }
        body
    }

    fn upsert_fts(conn: &Connection, session: &Session) -> OxideResult<()> {
        let sid = session.id.to_string();
        let body = Self::session_fts_body(session);
        conn.execute("DELETE FROM sessions_fts WHERE session_id = ?1", params![&sid])?;
        conn.execute(
            "INSERT INTO sessions_fts (session_id, title, repo_path, body) VALUES (?1, ?2, ?3, ?4)",
            params![&sid, &session.name, &session.repo_path, &body],
        )?;
        Ok(())
    }

    pub fn save_session(&self, session: &Session) -> OxideResult<()> {
        let conn = self.lock()?;
        let payload = serde_json::to_string(session)?;
        conn.execute(
            "INSERT INTO sessions (id, payload, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at",
            params![session.id.to_string(), payload, session.updated_at.to_rfc3339()],
        )?;
        let _ = Self::upsert_fts(&conn, session);
        drop(conn);
        let _ = self.changes.send(StoreChange::Saved(session.id));
        Ok(())
    }

    /// Removes a chat and remembers when, so a sync never brings an older copy back.
    pub fn delete_session(&self, id: Uuid) -> OxideResult<()> {
        self.delete_session_at(id, Utc::now())
    }

    /// [`Self::delete_session`] with the deletion time the other machine reported.
    pub fn delete_session_at(&self, id: Uuid, deleted_at: DateTime<Utc>) -> OxideResult<()> {
        let conn = self.lock()?;
        let sid = id.to_string();
        conn.execute("DELETE FROM sessions WHERE id = ?1", params![&sid])?;
        let _ = conn.execute("DELETE FROM sessions_fts WHERE session_id = ?1", params![&sid]);
        drop(conn);
        self.add_tombstone(id, deleted_at)?;
        let _ = self.changes.send(StoreChange::Deleted(id));
        Ok(())
    }

    /// Every `save_session` and `delete_session` from now on.
    pub fn subscribe_changes(&self) -> tokio::sync::broadcast::Receiver<StoreChange> {
        self.changes.subscribe()
    }

    /// Records a deletion (keeps the later time if one exists).
    pub fn add_tombstone(&self, id: Uuid, at: DateTime<Utc>) -> OxideResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO session_tombstones (id, deleted_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET deleted_at = max(deleted_at, excluded.deleted_at)",
            params![id.to_string(), at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn tombstones(&self) -> OxideResult<Vec<(Uuid, DateTime<Utc>)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT id, deleted_at FROM session_tombstones")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows.flatten() {
            if let (Ok(id), Ok(at)) = (Uuid::parse_str(&row.0), DateTime::parse_from_rfc3339(&row.1)) {
                out.push((id, at.with_timezone(&Utc)));
            }
        }
        Ok(out)
    }

    /// Full-text search across all native and imported sessions using SQLite FTS5.
    pub fn search_sessions(&self, raw_query: &str, limit: usize) -> OxideResult<Vec<SearchHit>> {
        let terms: Vec<String> = raw_query
            .split_whitespace()
            .filter_map(|t| {
                let clean: String = t.chars().filter(|c| *c != '"').collect();
                (!clean.is_empty()).then(|| format!("\"{clean}\"*"))
            })
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let match_expr = terms.join(" AND ");
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT session_id, title, snippet(sessions_fts, 3, '[', ']', '…', 18)
             FROM sessions_fts
             WHERE sessions_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![match_expr, limit.clamp(1, 100) as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows.flatten() {
            if let Ok(session_id) = Uuid::parse_str(&row.0) {
                hits.push(SearchHit {
                    session_id,
                    title: row.1,
                    snippet: row.2,
                });
            }
        }
        Ok(hits)
    }

    pub fn load_sessions(&self) -> OxideResult<Vec<Session>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT payload FROM sessions ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row?;
            if let Ok(sess) = serde_json::from_str::<Session>(&raw) {
                out.push(sess);
            }
        }
        Ok(out)
    }

    pub fn upsert_memory(
        &self,
        repo_path: &str,
        key: &str,
        value: &str,
        source_driver: DriverKind,
    ) -> OxideResult<MemoryEntry> {
        let conn = self.lock()?;
        let id = Uuid::new_v4();
        let now = Utc::now();
        let drv_json = serde_json::to_string(&source_driver)?;
        conn.execute(
            "INSERT INTO project_memory (id, repo_path, key, value, source_driver, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(repo_path, key) DO UPDATE SET
               value = excluded.value,
               source_driver = excluded.source_driver,
               updated_at = excluded.updated_at",
            params![id.to_string(), repo_path, key, value, drv_json, now.to_rfc3339()],
        )?;
        Ok(MemoryEntry {
            id,
            repo_path: repo_path.to_string(),
            key: key.to_string(),
            value: value.to_string(),
            source_driver,
            updated_at: now,
        })
    }

    pub fn list_memory(&self, repo_path: Option<&str>) -> OxideResult<Vec<MemoryEntry>> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        let query = if repo_path.is_some() {
            "SELECT id, repo_path, key, value, source_driver, updated_at FROM project_memory WHERE repo_path = ?1 ORDER BY updated_at DESC"
        } else {
            "SELECT id, repo_path, key, value, source_driver, updated_at FROM project_memory ORDER BY updated_at DESC"
        };
        let mut stmt = conn.prepare(query)?;
        let mapper = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, String, String, String, String)> {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        };

        let iter: Vec<_> = if let Some(rp) = repo_path {
            stmt.query_map(params![rp], mapper)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], mapper)?
                .collect::<Result<Vec<_>, _>>()?
        };

        for (id_s, rp, key, val, drv_s, ts_s) in iter {
            let id = Uuid::parse_str(&id_s).unwrap_or_else(|_| Uuid::new_v4());
            let source_driver = serde_json::from_str(&drv_s).unwrap_or(DriverKind::Mock);
            let updated_at = DateTime::parse_from_rfc3339(&ts_s)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            out.push(MemoryEntry {
                id,
                repo_path: rp,
                key,
                value: val,
                source_driver,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn save_mcp(&self, cfg: &McpServerConfig) -> OxideResult<()> {
        let conn = self.lock()?;
        let payload = serde_json::to_string(cfg)?;
        conn.execute(
            "INSERT INTO mcp_servers (id, payload) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![cfg.id, payload],
        )?;
        Ok(())
    }

    pub fn load_mcps(&self) -> OxideResult<Vec<McpServerConfig>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT payload FROM mcp_servers ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(cfg) = serde_json::from_str::<McpServerConfig>(&row?) {
                out.push(cfg);
            }
        }
        drop(stmt);
        drop(conn);

        if out.is_empty() {
            let defaults = default_mcps();
            for m in &defaults {
                self.save_mcp(m)?;
            }
            return Ok(defaults);
        }
        Ok(out)
    }

    pub fn save_voice_config(&self, cfg: &VoiceConfig) -> OxideResult<()> {
        let conn = self.lock()?;
        let raw = serde_json::to_string(cfg)?;
        conn.execute(
            "INSERT INTO kv_settings (key, value) VALUES ('voice_config', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![raw],
        )?;
        Ok(())
    }

    pub fn load_voice_config(&self) -> OxideResult<VoiceConfig> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = 'voice_config'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(serde_json::from_str(&s).unwrap_or_default()),
            None => Ok(VoiceConfig::default()),
        }
    }

    pub fn save_kv_json(&self, key: &str, value: &serde_json::Value) -> OxideResult<()> {
        let conn = self.lock()?;
        let raw = serde_json::to_string(value)?;
        conn.execute(
            "INSERT INTO kv_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, raw],
        )?;
        Ok(())
    }

    pub fn load_kv_json(&self, key: &str) -> OxideResult<Option<serde_json::Value>> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn add_workspace(&self, path: &str, name: Option<&str>) -> OxideResult<Workspace> {
        let conn = self.lock()?;
        let normalized = std::fs::canonicalize(path)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| path.to_string());
        let ws_name = name
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                std::path::Path::new(&normalized)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "workspace".into())
            });
        let id = Uuid::new_v4();
        let now = Utc::now();
        conn.execute(
            "INSERT INTO workspaces (id, name, path, created_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET name = excluded.name",
            params![id.to_string(), ws_name, normalized, now.to_rfc3339()],
        )?;
        Ok(Workspace {
            id,
            name: ws_name,
            path: normalized,
            created_at: now,
        })
    }

    pub fn list_workspaces(&self) -> OxideResult<Vec<Workspace>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT id, name, path, created_at FROM workspaces ORDER BY created_at ASC")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for (id_s, name, path, ts_s) in rows {
            out.push(Workspace {
                id: Uuid::parse_str(&id_s).unwrap_or_else(|_| Uuid::new_v4()),
                name,
                path,
                created_at: DateTime::parse_from_rfc3339(&ts_s)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
            });
        }
        Ok(out)
    }

    pub fn delete_workspace(&self, id: Uuid) -> OxideResult<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM workspaces WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }
}

fn default_mcps() -> Vec<McpServerConfig> {
    vec![
        McpServerConfig {
            id: "github-mcp".into(),
            name: "github-mcp".into(),
            transport: McpTransport::Stdio,
            endpoint: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-github".into()],
            enabled: true,
            description: "PR creation, Actions logs, and issue tracking".into(),
            tool_count: 14,
        },
        McpServerConfig {
            id: "browser-mcp".into(),
            name: "browser-mcp".into(),
            transport: McpTransport::Http,
            endpoint: "http://127.0.0.1:9222".into(),
            args: vec![],
            enabled: true,
            description: "Embedded Chromium DevTools automation & DOM verification".into(),
            tool_count: 9,
        },
        McpServerConfig {
            id: "pc-control".into(),
            name: "pc-control-skill".into(),
            transport: McpTransport::Stdio,
            endpoint: "oxide-pc-skill".into(),
            args: vec!["--window-scoped".into()],
            enabled: false,
            description: "Opt-in gated desktop control with global kill switch".into(),
            tool_count: 5,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_protocol::{AutonomyMode, SessionStatus, SessionUsage};

    #[test]
    fn store_roundtrips_sessions_and_cross_driver_memory() {
        let store = OxideStore::open_in_memory().expect("in-memory sqlite");
        let sess = Session {
            id: Uuid::new_v4(),
            name: "test-session".into(),
            repo_path: "/repo".into(),
            branch: "wt/test".into(),
            worktree_path: None,
            driver: DriverKind::ClaudeCli,
            model: "sonnet".into(),
            autonomy: AutonomyMode::Ask,
            status: SessionStatus::Idle,
            archived: false,
            pinned: false,
            forked_from: None,
            source: None,
            group: None,
            title_generated: false,
            cli_session_id: None,
            thinking_text: None,
            tasks: vec![],
            timeline: vec![],
            usage: SessionUsage::default(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            home: None,
            history_epoch: None,
            parked_location: None,
        };
        store.save_session(&sess).expect("save session");
        let loaded = store.load_sessions().expect("load sessions");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "test-session");

        store
            .upsert_memory("/repo", "test_cmd", "cargo test --workspace", DriverKind::CodexCli)
            .expect("upsert memory");
        let mem = store.list_memory(Some("/repo")).expect("list memory");
        assert_eq!(mem.len(), 1);
        assert_eq!(mem[0].value, "cargo test --workspace");

        // Full-text search (FTS5) finds terms inside timeline entries (including imported chats).
        let mut imported = sess.clone();
        imported.id = Uuid::new_v4();
        imported.name = "Imported Codex thread".into();
        imported.timeline.push(TimelineEntry::UserPrompt {
            id: Uuid::new_v4(),
            turn: 1,
            text: "How do we fix the hyperion telemetry pipeline?".into(),
            attachments: vec![],
            created_at: Utc::now(),
            origin: None,
        });
        store.save_session(&imported).expect("save imported");

        let hits = store.search_sessions("hyperion telemetry", 10).expect("fts5 search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, imported.id);
        assert!(hits[0].snippet.contains("hyperion"));
    }
}
