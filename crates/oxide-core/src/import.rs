//! Reads chats that other AI coding apps saved on this machine, so they can be imported
//! into OXIDE and continued on any driver.
//!
//! Every parser is read-only and tolerant: records it does not understand are skipped,
//! and a file that cannot be read is skipped rather than failing the whole scan.
//!
//! | app           | where                                                        | format          |
//! |---------------|--------------------------------------------------------------|-----------------|
//! | `claude_code` | `~/.claude/projects/<dir>/<session>.jsonl`                   | JSONL           |
//! | `codex`       | `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl[.zst]`         | JSONL (zstd)    |
//! | `antigravity` | `~/.gemini/antigravity/conversation_summaries.db`            | SQLite (FTS)    |
//! | `gemini_cli`  | `~/.gemini/tmp/<project>/chats/session-*.json`               | JSON            |
//! | `opencode`    | `~/.local/share/opencode/opencode.db`                        | SQLite          |

use chrono::{DateTime, TimeZone, Utc};
use oxide_protocol::{
    AutonomyMode, DriverKind, ImportSource, Session, SessionStatus, SessionUsage, TimelineEntry,
};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

pub const APP_CLAUDE: &str = "claude_code";
pub const APP_CODEX: &str = "codex";
pub const APP_ANTIGRAVITY: &str = "antigravity";
pub const APP_GEMINI: &str = "gemini_cli";
pub const APP_OPENCODE: &str = "opencode";

/// Tool call details are kept short: the imported chat is for reading and continuing,
/// not for replaying tool output.
const TOOL_DETAIL_MAX: usize = 200;

/// Longest single imported message; pasted logs and documents beyond this are cut.
const MESSAGE_MAX: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub enum MsgKind {
    User,
    Assistant,
    Tool { name: String },
}

#[derive(Debug, Clone)]
pub struct ParsedMsg {
    pub kind: MsgKind,
    pub text: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ParsedChat {
    pub app: &'static str,
    pub external_id: String,
    pub title: String,
    pub project_dir: String,
    pub path: String,
    /// Source change time in Unix ms (file mtime, or the chat's own update time).
    pub mtime_ms: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub model: Option<String>,
    pub messages: Vec<ParsedMsg>,
}

impl ParsedChat {
    fn new(app: &'static str, external_id: String, path: &Path, mtime_ms: i64) -> Self {
        let at = ms_to_dt(mtime_ms);
        Self {
            app,
            external_id,
            title: String::new(),
            project_dir: String::new(),
            path: path.display().to_string(),
            mtime_ms,
            created_at: at,
            updated_at: at,
            model: None,
            messages: Vec::new(),
        }
    }

    /// Adds a message, merging consecutive assistant text (apps often store one reply
    /// as several records).
    fn push(&mut self, kind: MsgKind, text: String, at: DateTime<Utc>) {
        let text = cap_message(text.trim());
        if text.is_empty() && !matches!(kind, MsgKind::Tool { .. }) {
            return;
        }
        if kind == MsgKind::Assistant
            && let Some(last) = self.messages.last_mut()
            && last.kind == MsgKind::Assistant
        {
            last.text.push_str("\n\n");
            last.text.push_str(&text);
            return;
        }
        self.messages.push(ParsedMsg { kind, text, at });
    }

    fn user_turns(&self) -> usize {
        self.messages.iter().filter(|m| m.kind == MsgKind::User).count()
    }

    /// Fills title and timestamps from the messages where the source did not.
    fn finish(mut self) -> Option<Self> {
        if self.user_turns() == 0 {
            return None;
        }
        if let Some(first) = self.messages.first() {
            self.created_at = self.created_at.min(first.at);
        }
        if let Some(last) = self.messages.last() {
            self.updated_at = self.updated_at.max(last.at);
        }
        if self.title.trim().is_empty() {
            let first = self
                .messages
                .iter()
                .find(|m| m.kind == MsgKind::User)
                .map(|m| m.text.as_str())
                .unwrap_or("Imported chat");
            self.title = first_line_title(first);
        }
        self.title = self.title.trim().to_string();
        Some(self)
    }
}

/// Reads every supported app's chats under `home`.
pub fn scan_all(home: &Path) -> Vec<ParsedChat> {
    let mut out = Vec::new();
    out.extend(scan_claude(home));
    out.extend(scan_codex(home));
    out.extend(scan_antigravity(home));
    out.extend(scan_gemini_cli(home));
    out.extend(scan_opencode(home));
    out.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
    out
}

pub fn app_label(app: &str) -> &'static str {
    match app {
        APP_CLAUDE => "Claude Code",
        APP_CODEX => "Codex",
        APP_ANTIGRAVITY => "Antigravity",
        APP_GEMINI => "Gemini CLI",
        APP_OPENCODE => "OpenCode",
        _ => "another app",
    }
}

/// The OXIDE driver that continues a chat from `app` by default.
pub fn app_driver(app: &str) -> DriverKind {
    match app {
        APP_CLAUDE => DriverKind::ClaudeCli,
        APP_CODEX => DriverKind::CodexCli,
        APP_ANTIGRAVITY => DriverKind::AntigravityCli,
        APP_GEMINI => DriverKind::GeminiCli,
        APP_OPENCODE => DriverKind::OpenCodeCli,
        _ => DriverKind::Mock,
    }
}

/// Builds an OXIDE session holding the imported chat.
pub fn to_session(chat: &ParsedChat) -> Session {
    let driver = app_driver(chat.app);
    // Continue in the chat's own folder when it still exists, else in the home folder.
    let repo_path = Some(chat.project_dir.clone())
        .filter(|d| !d.is_empty() && Path::new(d).is_dir())
        .or_else(|| crate::usage::user_home().map(|h| h.display().to_string()))
        .unwrap_or_else(|| ".".into());
    let mut turn = 0u32;
    let timeline: Vec<TimelineEntry> = chat
        .messages
        .iter()
        .map(|m| match &m.kind {
            MsgKind::User => {
                turn += 1;
                TimelineEntry::UserPrompt {
                    id: Uuid::new_v4(),
                    turn,
                    text: m.text.clone(),
                    attachments: Vec::new(),
                    created_at: m.at,
                    origin: None,
                }
            }
            MsgKind::Assistant => TimelineEntry::AssistantMessage {
                id: Uuid::new_v4(),
                turn: turn.max(1),
                text: m.text.clone(),
                checkpoint_id: None,
                created_at: m.at,
                // Written by the source app, not by an OXIDE driver: the UI labels it with
                // the app name (see `ImportSource::entries`).
                driver: None,
                model: chat.model.clone(),
                origin: None,
            },
            MsgKind::Tool { name } => TimelineEntry::ToolCall {
                id: Uuid::new_v4(),
                tool_name: name.clone(),
                detail: m.text.clone(),
                output: String::new(),
                duration_ms: 0,
                ok: true,
                created_at: m.at,
            },
        })
        .collect();
    Session {
        id: Uuid::new_v4(),
        name: chat.title.clone(),
        repo_path,
        branch: "main".into(),
        worktree_path: None,
        driver,
        model: chat.model.clone().unwrap_or_default(),
        autonomy: AutonomyMode::Ask,
        status: SessionStatus::Idle,
        archived: false,
        pinned: false,
        forked_from: None,
        source: Some(ImportSource {
            app: chat.app.to_string(),
            external_id: chat.external_id.clone(),
            path: chat.path.clone(),
            project_dir: chat.project_dir.clone(),
            source_mtime: chat.mtime_ms,
            imported_at: Utc::now(),
            entries: timeline.len(),
        }),
        group: None,
        title_generated: true,
        cli_session_id: None,
        thinking_text: None,
        tasks: Vec::new(),
        timeline,
        usage: SessionUsage::default(),
        created_at: chat.created_at,
        updated_at: chat.updated_at,
        home: None,
        history_epoch: None,
        parked_location: None,
    }
}

// ---------------------------------------------------------------------------------------
// File-based sources share one cache: a file is parsed again only when its mtime changes.

type FileCache = Mutex<HashMap<PathBuf, (i64, Option<ParsedChat>)>>;

fn file_cache() -> &'static FileCache {
    static CACHE: OnceLock<FileCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Parses files in parallel, reusing cached results for unchanged files.
fn parse_files(files: Vec<PathBuf>, parse: fn(&Path, i64) -> Option<ParsedChat>) -> Vec<ParsedChat> {
    let mut out = Vec::new();
    let mut todo = Vec::new();
    {
        let cache = file_cache().lock().unwrap_or_else(|e| e.into_inner());
        for path in files {
            let mtime = file_mtime_ms(&path);
            match cache.get(&path) {
                Some((m, chat)) if *m == mtime => out.extend(chat.clone()),
                _ => todo.push((path, mtime)),
            }
        }
    }
    if todo.is_empty() {
        return out;
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let chunk = todo.len().div_ceil(threads).max(1);
    let parsed: Vec<(PathBuf, i64, Option<ParsedChat>)> = std::thread::scope(|s| {
        let handles: Vec<_> = todo
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|(p, m)| (p.clone(), *m, parse(p, *m)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut cache = file_cache().lock().unwrap_or_else(|e| e.into_inner());
    for (path, mtime, chat) in parsed {
        out.extend(chat.clone());
        cache.insert(path, (mtime, chat));
    }
    out
}

// ---------------------------------------------------------------------------------------
// Claude Code

fn scan_claude(home: &Path) -> Vec<ParsedChat> {
    let root = home.join(".claude").join("projects");
    let mut files = Vec::new();
    for dir in read_dir_paths(&root) {
        // Only top-level session files; `subagents/` and other nested folders are sidechains.
        files.extend(
            read_dir_paths(&dir)
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "jsonl")),
        );
    }
    parse_files(files, |p, m| parse_claude_text(p, m, &std::fs::read_to_string(p).ok()?))
}

pub fn parse_claude_text(path: &Path, mtime_ms: i64, text: &str) -> Option<ParsedChat> {
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let mut chat = ParsedChat::new(APP_CLAUDE, stem, path, mtime_ms);
    let (mut custom_title, mut ai_title, mut summary) = (None, None, None);

    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "custom-title" => custom_title = str_field(&v, "customTitle"),
            "ai-title" => ai_title = str_field(&v, "aiTitle"),
            "summary" => summary = summary.or_else(|| str_field(&v, "summary")),
            "user" | "assistant" => {}
            _ => continue,
        }
        if kind != "user" && kind != "assistant" {
            continue;
        }
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        if let Some(id) = str_field(&v, "sessionId") {
            chat.external_id = id;
        }
        if chat.project_dir.is_empty()
            && let Some(cwd) = str_field(&v, "cwd")
        {
            chat.project_dir = cwd;
        }
        let at = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .unwrap_or(chat.updated_at);
        let msg = v.get("message").cloned().unwrap_or(Value::Null);
        if kind == "assistant"
            && let Some(m) = msg.get("model").and_then(Value::as_str)
            && !m.starts_with('<')
        {
            chat.model = Some(m.to_string());
        }
        match msg.get("content") {
            Some(Value::String(s)) if kind == "user" => {
                if !is_harness_noise(s) {
                    chat.push(MsgKind::User, s.clone(), at);
                }
            }
            Some(Value::Array(parts)) => {
                for part in parts {
                    match part.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let t = str_field(part, "text").unwrap_or_default();
                            if kind == "user" {
                                if !is_harness_noise(&t) {
                                    chat.push(MsgKind::User, t, at);
                                }
                            } else {
                                chat.push(MsgKind::Assistant, t, at);
                            }
                        }
                        Some("tool_use") => {
                            let name = str_field(part, "name").unwrap_or_else(|| "tool".into());
                            let detail = part.get("input").map(summarize_json).unwrap_or_default();
                            chat.push(MsgKind::Tool { name }, detail, at);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    chat.title = custom_title.or(ai_title).or(summary).unwrap_or_default();
    chat.finish()
}

// ---------------------------------------------------------------------------------------
// Codex

fn scan_codex(home: &Path) -> Vec<ParsedChat> {
    let root = home.join(".codex");
    let mut files = Vec::new();
    collect_files(&root.join("sessions"), 4, &mut files, &|n| {
        n.starts_with("rollout-") && (n.ends_with(".jsonl") || n.ends_with(".jsonl.zst"))
    });
    let names = codex_thread_names(&root);
    let mut chats = parse_files(files, |p, m| parse_codex_text(p, m, &read_maybe_zstd(p)?));
    for chat in &mut chats {
        if let Some(name) = names.get(&chat.external_id) {
            chat.title = name.clone();
        }
    }
    chats
}

/// `~/.codex/session_index.jsonl`: `{"id", "thread_name", "updated_at"}` per line, newest last.
fn codex_thread_names(codex_home: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(codex_home.join("session_index.jsonl")) else {
        return out;
    };
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if let (Some(id), Some(name)) = (str_field(&v, "id"), str_field(&v, "thread_name"))
            && !name.trim().is_empty()
        {
            out.insert(id, name);
        }
    }
    out
}

pub fn parse_codex_text(path: &Path, mtime_ms: i64, text: &str) -> Option<ParsedChat> {
    let name = path.file_name()?.to_string_lossy().to_string();
    // rollout-2026-12-07T21-04-39-<uuid>.jsonl[.zst]: the id is the trailing uuid.
    let base = name.trim_end_matches(".zst").trim_end_matches(".jsonl");
    let fallback_id = base.get(base.len().saturating_sub(36)..).unwrap_or(base).to_string();
    let mut chat = ParsedChat::new(APP_CODEX, fallback_id, path, mtime_ms);

    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let at = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .unwrap_or(chat.updated_at);
        let Some(p) = v.get("payload") else { continue };
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "session_meta" => {
                // Subagent threads (reviewers, spawned helpers) are not conversations.
                if p.pointer("/source/subagent").is_some() {
                    return None;
                }
                if let Some(id) = str_field(p, "id") {
                    chat.external_id = id;
                }
                if let Some(cwd) = str_field(p, "cwd") {
                    chat.project_dir = cwd;
                }
                if let Some(t) = p.get("timestamp").and_then(Value::as_str).and_then(parse_ts) {
                    chat.created_at = t;
                }
            }
            "turn_context" => {
                if let Some(m) = str_field(p, "model") {
                    chat.model = Some(m);
                }
            }
            "response_item" => match p.get("type").and_then(Value::as_str).unwrap_or("") {
                "message" => {
                    let role = p.get("role").and_then(Value::as_str).unwrap_or("");
                    let text = content_text(p.get("content"));
                    match role {
                        "user" => {
                            if text.starts_with("The following is the Codex agent history") {
                                return None; // Guardian approval review
                            }
                            if let Some(t) = codex_user_text(&text) {
                                chat.push(MsgKind::User, t, at);
                            }
                        }
                        "assistant" => chat.push(MsgKind::Assistant, text, at),
                        _ => {}
                    }
                }
                "function_call" | "custom_tool_call" | "local_shell_call" => {
                    let name = str_field(p, "name").unwrap_or_else(|| "shell".into());
                    let detail = p
                        .get("arguments")
                        .or_else(|| p.get("input"))
                        .or_else(|| p.get("action"))
                        .map(summarize_json)
                        .unwrap_or_default();
                    chat.push(MsgKind::Tool { name }, detail, at);
                }
                _ => {}
            },
            _ => {}
        }
    }
    chat.finish()
}

/// Codex wraps the real request in harness context. Returns `None` for pure context
/// messages and the user's own words otherwise.
fn codex_user_text(text: &str) -> Option<String> {
    const MARKER: &str = "## My request for Codex:";
    if let Some(i) = text.find(MARKER) {
        return Some(text[i + MARKER.len()..].trim().to_string());
    }
    let t = text.trim();
    if t.starts_with("# AGENTS.md") || t.starts_with("<INSTRUCTIONS>") || is_harness_noise(t) {
        return None;
    }
    Some(t.to_string())
}

// ---------------------------------------------------------------------------------------
// Antigravity: its step blobs are protobuf, but the search index keeps each conversation's
// user and agent text with per-step byte offsets, which is all an import needs.

fn scan_antigravity(home: &Path) -> Vec<ParsedChat> {
    let db = home.join(".gemini").join("antigravity").join("conversation_summaries.db");
    if !db.exists() {
        return Vec::new();
    }
    cached_db(&db, read_antigravity)
}

/// A database is read again only when it or its write-ahead log changed.
fn cached_db(db: &Path, read: fn(&Path) -> rusqlite::Result<Vec<ParsedChat>>) -> Vec<ParsedChat> {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let stamp = file_mtime_ms(db).max(file_mtime_ms(Path::new(&wal)));
    let key = db.to_path_buf();
    {
        let cache = db_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((m, chats)) = cache.get(&key)
            && *m == stamp
        {
            return chats.clone();
        }
    }
    let chats = read(db).unwrap_or_default();
    db_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (stamp, chats.clone()));
    chats
}

type DbCache = Mutex<HashMap<PathBuf, (i64, Vec<ParsedChat>)>>;

fn db_cache() -> &'static DbCache {
    static CACHE: OnceLock<DbCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn read_antigravity(db: &Path) -> rusqlite::Result<Vec<ParsedChat>> {
    let conn = open_ro(db)?;
    let mut summaries = conn.prepare(
        "SELECT conversation_id, title, workspace_uris, last_modified_time, nesting_depth
         FROM conversation_summaries",
    )?;
    let rows: Vec<(String, String, String, String, i64)> = summaries
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .filter_map(Result::ok)
        .collect();
    let mut chunks = conn.prepare(
        "SELECT c8, c9, c13, c14 FROM conversations_fts_content WHERE c0 = ?1 ORDER BY c1",
    )?;
    let mut out = Vec::new();
    for (id, title, uris, modified, depth) in rows {
        if depth > 0 {
            continue; // subagent conversations
        }
        let updated = parse_ts(&modified.replace(' ', "T")).unwrap_or_else(Utc::now);
        let mut chat = ParsedChat::new(APP_ANTIGRAVITY, id.clone(), db, updated.timestamp_millis());
        chat.title = title;
        chat.project_dir = serde_json::from_str::<Vec<String>>(&uris)
            .ok()
            .and_then(|v| v.into_iter().next())
            .map(|u| file_uri_to_path(&u))
            .unwrap_or_default();
        let mut steps: Vec<(i64, bool, String)> = Vec::new();
        let parts: Vec<FtsChunk> = chunks
            .query_map([&id], |r| {
                Ok((
                    blob_or_text(r, 0)?,
                    blob_or_text(r, 1)?,
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                ))
            })?
            .filter_map(Result::ok)
            .collect();
        for (user_off, agent_off, user_body, agent_body) in parts {
            steps.extend(split_by_offsets(user_off.as_deref(), &user_body, true));
            steps.extend(split_by_offsets(agent_off.as_deref(), &agent_body, false));
        }
        steps.sort_by_key(|s| s.0);
        for (_, is_user, text) in steps {
            let kind = if is_user { MsgKind::User } else { MsgKind::Assistant };
            chat.push(kind, text, updated);
        }
        out.extend(chat.finish());
    }
    Ok(out)
}

/// One search-index chunk: user offsets, agent offsets, user text, agent text.
type FtsChunk = (Option<Vec<u8>>, Option<Vec<u8>>, String, String);

fn blob_or_text(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Option<Vec<u8>>> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Blob(b) => Some(b.to_vec()),
        ValueRef::Text(t) => Some(t.to_vec()),
        _ => None,
    })
}

/// `offsets` is JSON `[[step, byte_offset], ...]` into `body`.
fn split_by_offsets(offsets: Option<&[u8]>, body: &str, is_user: bool) -> Vec<(i64, bool, String)> {
    let Some(raw) = offsets else { return Vec::new() };
    let Ok(pairs) = serde_json::from_slice::<Vec<(i64, usize)>>(raw) else {
        return Vec::new();
    };
    let snap = |mut i: usize| {
        i = i.min(body.len());
        while !body.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    pairs
        .iter()
        .enumerate()
        .filter_map(|(i, (step, off))| {
            let start = snap(*off);
            let end = pairs.get(i + 1).map_or(body.len(), |p| snap(p.1)).max(start);
            let text = body[start..end].trim();
            (!text.is_empty()).then(|| (*step, is_user, text.to_string()))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Gemini CLI

fn scan_gemini_cli(home: &Path) -> Vec<ParsedChat> {
    let gem = home.join(".gemini");
    // projects.json maps project paths to the folder names used under tmp/.
    let mut dirs: HashMap<String, String> = HashMap::new();
    if let Ok(raw) = std::fs::read(gem.join("projects.json"))
        && let Ok(v) = serde_json::from_slice::<Value>(&raw)
        && let Some(map) = v.get("projects").and_then(Value::as_object)
    {
        for (path, name) in map {
            if let Some(n) = name.as_str() {
                dirs.insert(n.to_string(), path.clone());
            }
        }
    }
    let mut files = Vec::new();
    for proj in read_dir_paths(&gem.join("tmp")) {
        files.extend(
            read_dir_paths(&proj.join("chats"))
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "json")),
        );
    }
    let mut chats = parse_files(files, |p, m| parse_gemini_json(p, m, &std::fs::read(p).ok()?));
    for chat in &mut chats {
        // .../tmp/<project>/chats/<file>
        let proj = Path::new(&chat.path)
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(dir) = dirs.get(&proj) {
            chat.project_dir = dir.clone();
        }
    }
    chats
}

pub fn parse_gemini_json(path: &Path, mtime_ms: i64, raw: &[u8]) -> Option<ParsedChat> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let id = str_field(&v, "sessionId")
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    let mut chat = ParsedChat::new(APP_GEMINI, id, path, mtime_ms);
    if let Some(t) = v.get("startTime").and_then(Value::as_str).and_then(parse_ts) {
        chat.created_at = t;
    }
    for m in v.get("messages").and_then(Value::as_array).into_iter().flatten() {
        let at = m
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .unwrap_or(chat.updated_at);
        let text = match m.get("content") {
            Some(Value::String(s)) => s.clone(),
            other => content_text(other),
        };
        match m.get("type").and_then(Value::as_str).unwrap_or("") {
            "user" => chat.push(MsgKind::User, text, at),
            "gemini" | "model" | "assistant" => {
                if let Some(model) = str_field(m, "model") {
                    chat.model = Some(model);
                }
                chat.push(MsgKind::Assistant, text, at);
                for call in m.get("toolCalls").and_then(Value::as_array).into_iter().flatten() {
                    let name = str_field(call, "name").unwrap_or_else(|| "tool".into());
                    let detail = call.get("args").map(summarize_json).unwrap_or_default();
                    chat.push(MsgKind::Tool { name }, detail, at);
                }
            }
            _ => {}
        }
    }
    chat.finish()
}

// ---------------------------------------------------------------------------------------
// OpenCode

fn scan_opencode(home: &Path) -> Vec<ParsedChat> {
    let candidates = [
        home.join(".local").join("share").join("opencode").join("opencode.db"),
        home.join("AppData").join("Roaming").join("opencode").join("opencode.db"),
    ];
    candidates
        .iter()
        .find(|p| p.exists())
        .map(|db| cached_db(db, read_opencode))
        .unwrap_or_default()
}

pub fn read_opencode(db: &Path) -> rusqlite::Result<Vec<ParsedChat>> {
    let conn = open_ro(db)?;
    let mut sessions = conn.prepare(
        "SELECT id, directory, COALESCE(title, ''), time_created, time_updated
         FROM session_v2 WHERE parent_id IS NULL",
    )?;
    let rows: Vec<(String, String, String, i64, i64)> = sessions
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .filter_map(Result::ok)
        .collect();
    let mut messages = conn.prepare(
        "SELECT type, time_created, data FROM session_message WHERE session_id = ?1 ORDER BY seq",
    )?;
    let mut out = Vec::new();
    for (id, dir, title, created, updated) in rows {
        let mut chat = ParsedChat::new(APP_OPENCODE, id.clone(), db, updated);
        chat.title = title;
        chat.project_dir = dir.replace('/', std::path::MAIN_SEPARATOR_STR);
        chat.created_at = ms_to_dt(created);
        let msgs: Vec<(String, i64, String)> = messages
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .filter_map(Result::ok)
            .collect();
        for (kind, at_ms, data) in msgs {
            let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
            let at = ms_to_dt(at_ms);
            match kind.as_str() {
                "user" => chat.push(MsgKind::User, str_field(&v, "text").unwrap_or_default(), at),
                "assistant" => {
                    if let Some(m) = v.pointer("/model/id").and_then(Value::as_str) {
                        chat.model = Some(m.to_string());
                    }
                    for part in v.get("content").and_then(Value::as_array).into_iter().flatten() {
                        match part.get("type").and_then(Value::as_str) {
                            Some("text") => chat.push(
                                MsgKind::Assistant,
                                str_field(part, "text").unwrap_or_default(),
                                at,
                            ),
                            Some("tool") => {
                                let name = str_field(part, "name").unwrap_or_else(|| "tool".into());
                                let detail =
                                    part.pointer("/state/input").map(summarize_json).unwrap_or_default();
                                chat.push(MsgKind::Tool { name }, detail, at);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        out.extend(chat.finish());
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Helpers

fn open_ro(db: &Path) -> rusqlite::Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    let conn = rusqlite::Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(conn)
}

fn read_maybe_zstd(path: &Path) -> Option<String> {
    let raw = std::fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e == "zst") {
        let mut dec = ruzstd::decoding::StreamingDecoder::new(raw.as_slice()).ok()?;
        let mut out = Vec::new();
        dec.read_to_end(&mut out).ok()?;
        Some(String::from_utf8_lossy(&out).into_owned())
    } else {
        Some(String::from_utf8_lossy(&raw).into_owned())
    }
}

/// Wrapper text agent harnesses inject as "user" turns (slash-command echoes, reminders,
/// background-task notices, environment blocks). Not something the person typed.
fn is_harness_noise(text: &str) -> bool {
    let t = text.trim_start();
    const PREFIXES: [&str; 10] = [
        "<command-",
        "<local-command",
        "<task-notification",
        "<system-reminder",
        "<environment_context",
        "<app-context",
        "<user_instructions",
        "<permissions",
        "Caveat: The messages below",
        "[Request interrupted",
    ];
    t.is_empty() || PREFIXES.iter().any(|p| t.starts_with(p))
}

/// Joins the text items of a content array (`text`, `input_text`, `output_text`).
fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => Some(s.clone()),
                _ => str_field(p, "text"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn summarize_json(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Object(map) => {
            // Prefer the field that says what the tool did.
            let key = ["command", "cmd", "file_path", "path", "pattern", "url", "query", "description"]
                .into_iter()
                .find_map(|k| map.get(k).map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string)));
            key.unwrap_or_else(|| v.to_string())
        }
        _ => v.to_string(),
    };
    truncate_chars(s.trim(), TOOL_DETAIL_MAX)
}

fn cap_message(s: &str) -> String {
    let n = s.chars().count();
    if n <= MESSAGE_MAX {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MESSAGE_MAX).collect();
    out.push_str(&format!("

[… {} more characters not imported]", n - MESSAGE_MAX));
    out
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

fn first_line_title(text: &str) -> String {
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
    // Apps wrap some prompts in tags. A line that is only a tag says nothing about the chat.
    let line = lines().find(|l| !(l.starts_with('<') && l.ends_with('>'))).or_else(|| lines().next());
    let line = line.map(|l| l.trim_matches(|c| c == '#' || c == '<' || c == '>').trim()).filter(|l| !l.is_empty());
    truncate_chars(line.unwrap_or("Imported chat"), 60)
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

fn ms_to_dt(ms: i64) -> DateTime<Utc> {
    Utc.timestamp_millis_opt(ms).single().unwrap_or_else(Utc::now)
}

fn file_mtime_ms(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

fn read_dir_paths(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn collect_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>, keep: &dyn Fn(&str) -> bool) {
    for path in read_dir_paths(dir) {
        if path.is_dir() {
            if depth > 0 {
                collect_files(&path, depth - 1, out, keep);
            }
        } else if path.file_name().and_then(|n| n.to_str()).is_some_and(keep) {
            out.push(path);
        }
    }
}

/// `file:///c%3A/Users/x` → `C:\Users\x` (Windows) or `/home/x`.
fn file_uri_to_path(uri: &str) -> String {
    let rest = uri.strip_prefix("file://").unwrap_or(uri);
    let mut bytes = Vec::with_capacity(rest.len());
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(x) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
        {
            bytes.push(x);
            i += 3;
            continue;
        }
        bytes.push(b[i]);
        i += 1;
    }
    let s = String::from_utf8_lossy(&bytes).to_string();
    // "/c:/Users" → "C:\Users"
    let t = s.trim_start_matches('/');
    if t.len() >= 2 && t.as_bytes()[1] == b':' {
        let mut out = t[..1].to_uppercase();
        out.push_str(&t[1..].replace('/', "\\"));
        out
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_skips_lines_that_are_only_tags() {
        assert_eq!(first_line_title("<routine name=\"Check in\">\n\n## See what changed\n</routine>"), "See what changed");
        assert_eq!(first_line_title("<ping>"), "ping");
        assert_eq!(first_line_title(" \n"), "Imported chat");
    }

    #[test]
    fn claude_jsonl_keeps_real_turns_and_title() {
        let text = r#"{"type":"user","sessionId":"abc","cwd":"C:\\proj","timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","content":"<command-name>/clear</command-name>"}}
{"type":"user","sessionId":"abc","cwd":"C:\\proj","timestamp":"2026-12-01T10:00:01Z","message":{"role":"user","content":"Fix the login bug"}}
{"type":"assistant","sessionId":"abc","timestamp":"2026-12-01T10:00:02Z","message":{"role":"assistant","model":"claude-opus-5-5","content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Looking."}]}}
{"type":"assistant","sessionId":"abc","timestamp":"2026-12-01T10:00:03Z","message":{"role":"assistant","content":[{"type":"tool_use","name":"Read","input":{"file_path":"src/login.rs"}}]}}
{"type":"user","sessionId":"abc","timestamp":"2026-12-01T10:00:04Z","message":{"role":"user","content":[{"type":"tool_result","content":"..."}]}}
{"type":"assistant","sessionId":"abc","timestamp":"2026-12-01T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Fixed it."}]}}
{"type":"assistant","isSidechain":true,"sessionId":"abc","message":{"role":"assistant","content":[{"type":"text","text":"subagent"}]}}
{"type":"ai-title","aiTitle":"Login bug fix","sessionId":"abc"}"#;
        let chat = parse_claude_text(Path::new("x/abc.jsonl"), 0, text).expect("chat");
        assert_eq!(chat.external_id, "abc");
        assert_eq!(chat.title, "Login bug fix");
        assert_eq!(chat.project_dir, "C:\\proj");
        assert_eq!(chat.model.as_deref(), Some("claude-opus-5-5"));
        let kinds: Vec<_> = chat.messages.iter().map(|m| m.kind.clone()).collect();
        assert_eq!(
            kinds,
            vec![
                MsgKind::User,
                MsgKind::Assistant,
                MsgKind::Tool { name: "Read".into() },
                MsgKind::Assistant
            ]
        );
        assert_eq!(chat.messages[2].text, "src/login.rs");
    }

    #[test]
    fn codex_rollout_unwraps_request_and_skips_context() {
        let text = r##"{"timestamp":"2026-12-01T10:00:00Z","type":"session_meta","payload":{"id":"01a2-uuid","cwd":"C:\\code\\app","timestamp":"2026-12-01T10:00:00Z"}}
{"timestamp":"2026-12-01T10:00:00Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}
{"timestamp":"2026-12-01T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>\n<cwd>x</cwd>\n</environment_context>"}]}}
{"timestamp":"2026-12-01T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# Files mentioned by the user:\n\n## a.md\n\n## My request for Codex:\nadd dark mode"}]}}
{"timestamp":"2026-12-01T10:00:02Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}"}}
{"timestamp":"2026-12-01T10:00:03Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done."}]}}"##;
        let chat = parse_codex_text(Path::new("rollout-2026-12-01T10-00-00-01a2-uuid.jsonl"), 0, text)
            .expect("chat");
        assert_eq!(chat.external_id, "01a2-uuid");
        assert_eq!(chat.project_dir, "C:\\code\\app");
        assert_eq!(chat.model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(chat.messages[0].text, "add dark mode");
        assert_eq!(chat.title, "add dark mode");
        assert_eq!(chat.messages.len(), 3);
    }

    #[test]
    fn gemini_chat_json() {
        let raw = br#"{"sessionId":"g1","startTime":"2026-12-01T10:00:00Z","messages":[
            {"type":"user","timestamp":"2026-12-01T10:00:00Z","content":"hello"},
            {"type":"gemini","timestamp":"2026-12-01T10:00:01Z","content":"hi","model":"gemini-3-pro","toolCalls":[{"name":"read_file","args":{"path":"a.txt"}}]}]}"#;
        let chat = parse_gemini_json(Path::new("session-1.json"), 0, raw).expect("chat");
        assert_eq!(chat.external_id, "g1");
        assert_eq!(chat.messages.len(), 3);
        assert_eq!(chat.messages[2].kind, MsgKind::Tool { name: "read_file".into() });
    }

    #[test]
    fn offsets_split_bodies_on_char_boundaries() {
        let body = "héllo\nsecond\n";
        let parts = split_by_offsets(Some(b"[[3,0],[9,7]]"), body, true);
        assert_eq!(parts, vec![(3, true, "héllo".into()), (9, true, "second".into())]);
    }

    #[test]
    fn file_uris_become_paths() {
        assert_eq!(
            file_uri_to_path("file:///c%3A/Users/profe/My%20Code"),
            "C:\\Users\\profe\\My Code"
        );
        assert_eq!(file_uri_to_path("file:///home/me/x"), "/home/me/x");
    }

    #[test]
    fn chats_without_user_turns_are_dropped() {
        let text = r#"{"type":"ai-title","aiTitle":"Empty","sessionId":"e"}"#;
        assert!(parse_claude_text(Path::new("e.jsonl"), 0, text).is_none());
    }
}

#[cfg(test)]
mod live {
    /// `cargo test -p oxide-core live_scan -- --ignored --nocapture` prints what this
    /// machine would import.
    #[test]
    #[ignore]
    fn live_scan() {
        let home = crate::usage::user_home().expect("home");
        let t = std::time::Instant::now();
        let chats = super::scan_all(&home);
        let first = t.elapsed();
        let t2 = std::time::Instant::now();
        let again = super::scan_all(&home).len();
        let mut per: std::collections::BTreeMap<&str, (usize, usize, usize)> = Default::default();
        for c in &chats {
            let e = per.entry(c.app).or_default();
            e.0 += 1;
            e.1 += c.messages.len();
            e.2 += c.messages.iter().map(|m| m.text.len()).sum::<usize>();
        }
        println!("first scan {first:?}, cached {:?} ({again})", t2.elapsed());
        for (app, (n, msgs, bytes)) in per {
            println!("{app:12} chats={n:4} msgs={msgs:6} text={}KB", bytes / 1024);
        }
        for c in chats.iter().take(8) {
            println!("{:12} {:50} {} msgs={} dir={}", c.app, c.title, c.updated_at, c.messages.len(), c.project_dir);
        }
    }
}

