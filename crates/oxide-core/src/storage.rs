use chrono::{DateTime, Utc};
use oxide_protocol::{
    DriverKind, McpServerConfig, McpTransport, MemoryEntry, Session, VoiceConfig, Workspace,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

use crate::error::{OxideError, OxideResult};

/// Thread-safe bundled SQLite persistence for sessions, cross-driver project memory,
/// MCP server configs, voice settings, and spend telemetry.
pub struct OxideStore {
    conn: Mutex<Connection>,
    persistent: bool,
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
            "#,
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
        Ok(())
    }

    pub fn delete_session(&self, id: Uuid) -> OxideResult<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", params![id.to_string()])?;
        Ok(())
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
    }
}
