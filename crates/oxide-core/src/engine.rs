use crate::quiet::Quiet;
use chrono::Utc;
use oxide_protocol::{
    ApprovalDecision, ApprovalRequest, AutonomyMode, CreateSessionRequest, DetectedPort,
    ChatHome, ChatLocation, DriverKind, ExtensionsCatalog, GateKind, HistoryEpoch, MachineRole, McpServerConfig, MemoryEntry, OxideEvent,
    ImportCandidate, ImportKey, ImportReport, ImportRequest, PlanRunRequest, PlanRunResponse,
    ProviderSettings, QuotaSnapshot, RaceCandidateResult, RaceRequest, RaceResolveRequest,
    RaceResponse, ScheduledAgent, SearchHit, SendPromptRequest, Session, SessionStatus,
    SessionUsage, TaskStatus, TaskStep, TimelineEntry, VoiceConfig, WorkerTaskReport, Workspace,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::drivers::{
    AgentDriver, CliAgentDriver, DriverRequest, DriverStreamEvent, GateChecker, HistoryMessage,
    MockAgentDriver, OpenAiCompatDriver, discover_codex_models, generate_session_title,
    is_limit_error, pick_auto_candidates,
};
use crate::usage::{ApiKeyPresence, ClaudeUsage, ManualLimit, ask_claude, probe_all, user_home};
use crate::error::{OxideError, OxideResult};
use crate::extensions::{default_oxide_home, load_extensions};
use crate::ports::scan_local_dev_ports;
use crate::report::export_session_markdown;
use crate::storage::OxideStore;
use crate::voice::validate_voice_config;
use crate::worktree::{
    commit_all, create_worktree, diff_worktree, merge_branch_ff, merge_worktree_branch,
    remove_worktree,
};

/// What "Allow for this chat" covers: all commands, all edits, or one MCP tool.
fn grant_key(kind: &GateKind, summary: &str) -> String {
    match kind {
        GateKind::McpTool => format!("{kind:?} {}", summary.split(':').next().unwrap_or("").trim()),
        _ => format!("{kind:?}"),
    }
}

/// Central Rust orchestrator for OXIDE.
/// Powers Desktop UI, `ox` CLI, and future Android Remote clients over one unified event bus.
pub struct OxideEngine {
    store: Arc<OxideStore>,
    oxide_home: PathBuf,
    sessions: RwLock<HashMap<Uuid, Session>>,
    cancellations: RwLock<HashMap<Uuid, CancellationToken>>,
    pending_gates: RwLock<HashMap<Uuid, oneshot::Sender<ApprovalDecision>>>,
    events_tx: broadcast::Sender<OxideEvent>,
    /// What the user allowed for a whole chat, until Oxide closes: (chat, `grant_key`).
    granted: std::sync::Mutex<HashSet<(Uuid, String)>>,
    /// What Claude Code last said about its limits.
    claude_usage: std::sync::Mutex<Option<ClaudeUsage>>,
    /// When it was last asked; `None` until the first time.
    claude_asked: std::sync::Mutex<Option<std::time::Instant>>,
    /// One writer at a time for the scheduled task list.
    schedules_lock: std::sync::Mutex<()>,
    pc: Arc<crate::pc::PcControl>,
    /// Daemon URL and secret for the MCP endpoint the CLI drivers use (set by the daemon).
    mcp_endpoint: std::sync::RwLock<Option<(String, String)>>,
    /// Chats with a turn running, and where their tool calls are reported.
    active_turns: RwLock<HashMap<Uuid, mpsc::UnboundedSender<DriverStreamEvent>>>,
    browser: Arc<crate::browser::AgentBrowser>,
    /// Sessions that were Thinking/Running when the previous process crashed/exited.
    recovered_sessions: Vec<Uuid>,
    /// PC (default) or the always-on server.
    role: std::sync::RwLock<MachineRole>,
}

impl OxideEngine {
    pub fn new(store: OxideStore, oxide_home: Option<PathBuf>) -> OxideResult<Arc<Self>> {
        let loaded = store.load_sessions()?;
        let mut map = HashMap::new();
        let mut recovered_sessions = Vec::new();
        for mut s in loaded {
            // Nobody is left to act on an approval that was still open when OXIDE closed.
            for e in &mut s.timeline {
                if let TimelineEntry::Gate { request } = e {
                    request.resolved.get_or_insert(ApprovalDecision::Deny);
                }
            }
            if matches!(s.status, SessionStatus::Thinking | SessionStatus::Running | SessionStatus::NeedsApproval) {
                recovered_sessions.push(s.id);
                s.status = SessionStatus::Idle;
                s.thinking_text = None;
                s.timeline.push(TimelineEntry::ToolCall {
                    id: Uuid::new_v4(),
                    tool_name: "crash_recovery".into(),
                    detail: "Oxide closed while this was running. Send a message to carry on".into(),
                    output: String::new(),
                    duration_ms: 0,
                    ok: true,
                    created_at: Utc::now(),
                });
                let _ = store.save_session(&s);
            }
            map.insert(s.id, s);
        }
        let (events_tx, _) = broadcast::channel(512);
        let oxide_home = oxide_home.unwrap_or_else(default_oxide_home);
        let browser = Arc::new(crate::browser::AgentBrowser::new(&oxide_home));
        let pc = Arc::new(crate::pc::PcControl::new(events_tx.clone()));
        Ok(Arc::new(Self {
            store: Arc::new(store),
            browser,
            pc,
            mcp_endpoint: std::sync::RwLock::new(None),
            active_turns: RwLock::new(HashMap::new()),
            oxide_home,
            sessions: RwLock::new(map),
            cancellations: RwLock::new(HashMap::new()),
            pending_gates: RwLock::new(HashMap::new()),
            events_tx,
            recovered_sessions,
            role: std::sync::RwLock::new(MachineRole::Pc),
            granted: std::sync::Mutex::default(),
            claude_usage: std::sync::Mutex::new(None),
            claude_asked: std::sync::Mutex::new(None),
            schedules_lock: std::sync::Mutex::new(()),
        }))
    }

    pub fn role(&self) -> MachineRole {
        *self.role.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_role(&self, role: MachineRole) {
        *self.role.write().unwrap_or_else(|e| e.into_inner()) = role;
    }

    /// The `ChatHome` that means "this machine".
    pub fn role_home(&self) -> ChatHome {
        match self.role() {
            MachineRole::Server => ChatHome::Server,
            MachineRole::Pc => ChatHome::Pc,
        }
    }

    /// Where a chat runs; chats from before sync run on the machine that has them.
    pub fn home_of(&self, s: &Session) -> ChatHome {
        s.home.unwrap_or_else(|| self.role_home())
    }

    /// True when this machine runs the chat's turns.
    pub fn is_local_home(&self, s: &Session) -> bool {
        self.home_of(s) == self.role_home()
    }

    /// Chat writes and deletions, for the sync link.
    pub fn store_changes(&self) -> broadcast::Receiver<crate::storage::StoreChange> {
        self.store.subscribe_changes()
    }

    pub fn tombstones(&self) -> OxideResult<Vec<(Uuid, chrono::DateTime<Utc>)>> {
        self.store.tombstones()
    }

    /// Settings stored in the database (not secrets).
    pub fn kv_get(&self, key: &str) -> Option<serde_json::Value> {
        self.store.load_kv_json(key).ok().flatten()
    }

    pub fn kv_set(&self, key: &str, value: &serde_json::Value) -> OxideResult<()> {
        self.store.save_kv_json(key, value)
    }

    pub fn kv_delete(&self, key: &str) {
        let _ = self.store.save_kv_json(key, &serde_json::Value::Null);
    }

    /// A secret: the OS keychain when there is one, otherwise the database (as API keys do).
    pub fn secret_get(&self, name: &str) -> Option<String> {
        if let Some(v) = self.keychain().and_then(|kc| kc.get(name)) {
            return Some(v);
        }
        self.kv_get(&format!("secret:{name}"))
            .and_then(|v| v.as_str().map(String::from))
            .filter(|s| !s.is_empty())
    }

    pub fn secret_set(&self, name: &str, value: &str) -> OxideResult<()> {
        if self.keychain().is_some_and(|kc| kc.set(name, value)) {
            self.kv_delete(&format!("secret:{name}"));
            return Ok(());
        }
        self.kv_set(&format!("secret:{name}"), &serde_json::Value::String(value.into()))
    }

    pub fn secret_delete(&self, name: &str) {
        if let Some(kc) = self.keychain() {
            kc.delete(name);
        }
        self.kv_delete(&format!("secret:{name}"));
    }

    /// Gives every chat from before sync an explicit home (this machine), without counting it
    /// as an edit, so the other machine never mistakes it for one of its own.
    pub async fn pin_homes(&self) {
        let role_home = self.role_home();
        let mut pinned = Vec::new();
        {
            let mut sessions = self.sessions.write().await;
            for s in sessions.values_mut().filter(|s| s.home.is_none()) {
                s.home = Some(role_home);
                pinned.push(s.clone());
            }
        }
        for s in pinned {
            let _ = self.store.save_session(&s);
        }
    }

    /// The server's root for chats that have no project: `<home>/work`.
    pub fn work_root(&self) -> std::path::PathBuf {
        self.oxide_home.parent().unwrap_or(&self.oxide_home).join("work")
    }

    /// An empty folder of its own for a chat on the server.
    fn work_folder(&self, name: &str, id: Uuid) -> OxideResult<String> {
        let dir = self.work_root().join(format!("{}-{}", sanitize_branch(name), &id.to_string()[..8]));
        std::fs::create_dir_all(&dir)?;
        Ok(dir.display().to_string())
    }

    /// Re-broadcasts an event that happened on the other machine (live replies of PC chats).
    pub fn emit_external(&self, event: OxideEvent) {
        self.emit(event);
    }

    /// Takes in the other machine's copy of a chat. Returns the stored result when it changed
    /// anything; `None` when it was already known or the chat was deleted here later.
    pub async fn apply_synced(&self, remote: Session) -> OxideResult<Option<Session>> {
        if self
            .store
            .tombstones()?
            .iter()
            .any(|(id, at)| *id == remote.id && *at >= remote.updated_at)
        {
            return Ok(None);
        }
        let mut sessions = self.sessions.write().await;
        let (session, created) = match sessions.get(&remote.id) {
            Some(local) => {
                let out = crate::sync::merge_sessions(local, &remote, self.is_local_home(local));
                if !out.changed {
                    return Ok(None);
                }
                let mut merged = out.session;
                if out.foreign_entries && self.is_local_home(&merged) {
                    // The CLI's own conversation is missing the other machine's turns.
                    merged.cli_session_id = None;
                }
                (merged, false)
            }
            None => (remote, true),
        };
        let mut session = session;
        if self.role() == MachineRole::Server && self.is_local_home(&session) && session.repo_path.trim().is_empty() {
            // Handed over with no folder: the machine that runs a chat picks its folder.
            session.repo_path = self.work_folder(&session.name, session.id)?;
            session.updated_at = Utc::now();
        }
        sessions.insert(session.id, session.clone());
        drop(sessions);
        self.store.save_session(&session)?;
        self.emit(if created {
            OxideEvent::SessionCreated { session: session.clone() }
        } else {
            OxideEvent::SessionUpdated { session: session.clone() }
        });
        Ok(Some(session))
    }

    /// The other machine deleted a chat at `deleted_at`; a copy edited here later survives.
    pub async fn apply_tombstone(&self, id: Uuid, deleted_at: chrono::DateTime<Utc>) -> OxideResult<()> {
        let older = self
            .sessions
            .read()
            .await
            .get(&id)
            .map(|s| s.updated_at <= deleted_at);
        if older == Some(true) {
            if let Some(token) = self.cancellations.write().await.remove(&id) {
                token.cancel();
            }
            self.sessions.write().await.remove(&id);
            self.store.delete_session_at(id, deleted_at)?;
            self.emit(OxideEvent::SessionDeleted { session_id: id });
        }
        self.store.add_tombstone(id, deleted_at)
    }

    /// Moves where a chat runs. Each machine keeps its own folder for the chat; a chat that
    /// never ran on the server gets an empty one in `<home>/work`. Clears the CLI session, so
    /// the next turn starts fresh with the chat history as context.
    pub async fn move_home(&self, id: Uuid, to: ChatHome) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions.get_mut(&id).ok_or(OxideError::SessionNotFound(id))?;
        if sess.home.unwrap_or_else(|| self.role_home()) == to {
            return Ok(sess.clone());
        }
        if matches!(sess.status, SessionStatus::Thinking | SessionStatus::Running) {
            return Err(OxideError::InvalidInput("this chat is busy; stop it first".into()));
        }
        let current = ChatLocation {
            repo_path: sess.repo_path.clone(),
            worktree_path: sess.worktree_path.clone(),
            branch: sess.branch.clone(),
            cli_session_id: sess.cli_session_id.clone(),
        };
        let next = match sess.parked_location.take() {
            Some(loc) => loc,
            None if to == ChatHome::Server && self.role() == MachineRole::Server => ChatLocation {
                repo_path: self.work_folder(&sess.name, id)?,
                worktree_path: None,
                branch: String::new(),
                cli_session_id: None,
            },
            // The machine that runs the chat picks its folder: the server when it takes the chat
            // in (`apply_synced`), the PC falls back to its home folder (see `send_prompt`).
            None => ChatLocation { repo_path: String::new(), worktree_path: None, branch: String::new(), cli_session_id: None },
        };
        sess.repo_path = next.repo_path;
        sess.worktree_path = next.worktree_path;
        sess.branch = next.branch;
        sess.cli_session_id = None;
        sess.parked_location = Some(current);
        sess.home = Some(to);
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);
        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated { session: updated.clone() });
        Ok(updated)
    }

    /// Returns IDs of sessions that were running when OXIDE last exited unexpectedly.
    pub fn recovered_sessions(&self) -> Vec<Uuid> {
        self.recovered_sessions.clone()
    }

    /// Full-text search across all chats (including imported ones) via SQLite FTS5.
    pub fn search_sessions(&self, query: &str, limit: usize) -> OxideResult<Vec<SearchHit>> {
        self.store.search_sessions(query, limit)
    }

    /// Lists the scheduled tasks (deleted ones left out).
    pub fn list_schedules(&self) -> Vec<ScheduledAgent> {
        self.schedules_for_sync().into_iter().filter(|s| s.deleted_at.is_none()).collect()
    }

    /// Every task including deletions, as the other machine needs them.
    pub fn schedules_for_sync(&self) -> Vec<ScheduledAgent> {
        self.store
            .load_kv_json("scheduled_agents")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    fn save_schedules(&self, list: &[ScheduledAgent]) -> OxideResult<()> {
        let v = serde_json::to_value(list)?;
        self.store.save_kv_json("scheduled_agents", &v)
    }

    fn schedules_guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.schedules_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves a task. A new one runs on the server unless it says otherwise. Its time zone is
    /// set when it is created or its timing changes, never on other edits. Run results, home
    /// and parked folder are kept from the stored copy (they change only by running or moving).
    pub fn upsert_schedule(&self, sched: ScheduledAgent) -> OxideResult<ScheduledAgent> {
        if sched.name.trim().is_empty() || sched.prompt.trim().is_empty() {
            return Err(OxideError::InvalidInput(
                "schedule name and prompt are required".into(),
            ));
        }
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let mut next = sched;
        next.updated_at = Some(Utc::now());
        match list.iter_mut().find(|s| s.id == next.id && s.deleted_at.is_none()) {
            Some(existing) => {
                if existing.schedule.trim() == next.schedule.trim() {
                    next.tz = existing.tz.clone();
                } else if next.tz.is_none() {
                    next.tz = local_tz_name();
                }
                next.home = existing.home.or(next.home);
                next.parked_repo_path = existing.parked_repo_path.clone();
                next.running = existing.running;
                next.last_run_at = existing.last_run_at;
                next.last_summary = existing.last_summary.clone();
                next.deleted_at = None;
                *existing = next.clone();
            }
            None => {
                next.home = Some(next.home.unwrap_or(ChatHome::Server));
                if next.tz.is_none() {
                    next.tz = local_tz_name();
                }
                next.running = false;
                next.deleted_at = None;
                list.retain(|s| s.id != next.id);
                list.push(next.clone());
            }
        }
        self.save_schedules(&list)?;
        self.emit(OxideEvent::SchedulesChanged);
        Ok(next)
    }

    /// Deletes a task, keeping a marker so the other machine's older copy does not revive it.
    pub fn delete_schedule(&self, id: Uuid) -> OxideResult<()> {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let now = Utc::now();
        if let Some(s) = list.iter_mut().find(|s| s.id == id) {
            s.deleted_at = Some(now);
            s.updated_at = Some(now);
        }
        self.save_schedules(&list)?;
        self.emit(OxideEvent::SchedulesChanged);
        Ok(())
    }

    /// Gives tasks from before sync this machine as home and its time zone. Not an edit.
    pub fn pin_schedule_homes(&self) {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let mut changed = false;
        for s in list.iter_mut() {
            if s.home.is_none() {
                s.home = Some(self.role_home());
                changed = true;
            }
            if s.tz.is_none() {
                s.tz = local_tz_name();
                changed = s.tz.is_some() || changed;
            }
        }
        if changed {
            let _ = self.save_schedules(&list);
        }
    }

    /// Nothing runs at start, so a task of this machine marked running was cut off by an exit.
    pub fn clear_stale_runs(&self) {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let here = self.role_home();
        let mut changed = false;
        for s in list.iter_mut().filter(|s| s.running && s.home.unwrap_or(here) == here) {
            s.running = false;
            // Newer than the running copy the other machine holds, so it takes this one.
            s.updated_at = Some(Utc::now());
            changed = true;
        }
        if changed {
            let _ = self.save_schedules(&list);
        }
    }

    /// Moves a task to the other machine. Its folder is parked and the other machine's parked
    /// folder (if any) comes back; with none, the receiving machine uses its default folder.
    /// A parked folder may have come over the link: moving here, `folder_ok` must accept it
    /// or the task uses this machine's default folder.
    pub fn move_schedule(&self, id: Uuid, to: ChatHome, folder_ok: impl Fn(&str) -> bool) -> OxideResult<ScheduledAgent> {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let s = list
            .iter_mut()
            .find(|s| s.id == id && s.deleted_at.is_none())
            .ok_or_else(|| OxideError::InvalidInput(format!("schedule {id} not found")))?;
        if s.home == Some(to) {
            return Ok(s.clone());
        }
        if s.running {
            return Err(OxideError::InvalidInput("this task is running; wait for it".into()));
        }
        let current = std::mem::take(&mut s.repo_path);
        s.repo_path = s.parked_repo_path.take().unwrap_or_default();
        s.parked_repo_path = (!current.is_empty()).then_some(current);
        if to == self.role_home() && !s.repo_path.is_empty() && !folder_ok(&s.repo_path) {
            s.repo_path = String::new();
        }
        s.home = Some(to);
        s.updated_at = Some(Utc::now());
        let moved = s.clone();
        self.save_schedules(&list)?;
        self.emit(OxideEvent::SchedulesChanged);
        Ok(moved)
    }

    /// Takes in the other machine's list. Per task the newer edit wins. For a task that runs
    /// here, its run state stays ours (only the home writes it) and a folder `folder_ok`
    /// refuses is not taken. Returns true when anything changed.
    pub fn merge_schedules(&self, remote: Vec<ScheduledAgent>, folder_ok: impl Fn(&str) -> bool) -> bool {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let here = self.role_home();
        let mut changed = false;
        for theirs in remote {
            match list.iter_mut().find(|s| s.id == theirs.id) {
                Some(ours) => {
                    if theirs.updated_at <= ours.updated_at {
                        continue;
                    }
                    let sent = serde_json::to_value(&theirs).ok();
                    let mut next = theirs;
                    let was_here = ours.home == Some(here);
                    if was_here && next.home == Some(here) {
                        next.running = ours.running;
                        next.last_run_at = ours.last_run_at;
                        next.last_summary = ours.last_summary.clone();
                    }
                    // A folder is checked whenever the task will run here and its folder or home
                    // changes. Empty means this machine's default folder. Refused: a task that
                    // already ran here keeps its folder, one arriving here gets the default.
                    if next.home == Some(here)
                        && !next.repo_path.is_empty()
                        && (next.repo_path != ours.repo_path || !was_here)
                        && !folder_ok(&next.repo_path)
                    {
                        next.repo_path = if was_here { ours.repo_path.clone() } else { String::new() };
                    }
                    if serde_json::to_value(&next).ok() != sent {
                        // Corrected by the home: newer, so the other machine takes it back.
                        next.updated_at = Some(Utc::now());
                    }
                    if serde_json::to_value(&next).ok() != serde_json::to_value(&*ours).ok() {
                        *ours = next;
                        changed = true;
                    }
                }
                None => {
                    let mut next = theirs;
                    if next.home == Some(here) && !next.repo_path.is_empty() && !folder_ok(&next.repo_path) {
                        next.repo_path = String::new();
                    }
                    list.push(next);
                    changed = true;
                }
            }
        }
        if changed {
            if let Err(e) = self.save_schedules(&list) {
                tracing::warn!("schedules from the other machine not saved: {e}");
                return false;
            }
            self.emit(OxideEvent::SchedulesChanged);
        }
        changed
    }

    /// Where a task with no folder runs here: its own folder under the work root on the
    /// server, the user's home folder on the PC.
    fn schedule_folder(&self, s: &ScheduledAgent) -> OxideResult<String> {
        if !s.repo_path.trim().is_empty() {
            return Ok(s.repo_path.clone());
        }
        match self.role() {
            MachineRole::Server => self.work_folder(&format!("sched-{}", s.name), s.id),
            MachineRole::Pc => Ok(user_home().map(|p| p.display().to_string()).unwrap_or_else(|| ".".into())),
        }
    }

    /// Marks a task running and stamps its start, in one step under the lock, so two starts
    /// at once (a double tap, a tick and RUN NOW) run it only once.
    pub fn start_run(&self, id: Uuid) -> OxideResult<ScheduledAgent> {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let s = list
            .iter_mut()
            .find(|s| s.id == id && s.deleted_at.is_none())
            .ok_or_else(|| OxideError::InvalidInput(format!("schedule {id} not found")))?;
        if s.running {
            return Err(OxideError::InvalidInput("this task is already running".into()));
        }
        let now = Utc::now();
        s.running = true;
        s.last_run_at = Some(now);
        s.updated_at = Some(now);
        let out = s.clone();
        self.save_schedules(&list)?;
        self.emit(OxideEvent::SchedulesChanged);
        Ok(out)
    }

    /// Writes a task's run state (only its home does this).
    fn set_run_state(&self, id: Uuid, f: impl FnOnce(&mut ScheduledAgent)) -> OxideResult<Option<ScheduledAgent>> {
        let _g = self.schedules_guard();
        let mut list = self.schedules_for_sync();
        let Some(s) = list.iter_mut().find(|s| s.id == id) else { return Ok(None) };
        f(s);
        s.updated_at = Some(Utc::now());
        let out = s.clone();
        self.save_schedules(&list)?;
        self.emit(OxideEvent::SchedulesChanged);
        Ok(Some(out))
    }

    /// Executes one scheduled task now as a `[SCHED]` chat. `last_run_at` is stamped when the
    /// run starts and `running` is set until it ends, so it is never started twice.
    pub async fn run_scheduled_agent(self: &Arc<Self>, id: Uuid) -> OxideResult<ScheduledAgent> {
        let sched = self.start_run(id)?;

        let outcome = async {
            let repo_path = self.schedule_folder(&sched)?;
            let sess = self
                .create_session(CreateSessionRequest {
                    name: Some(format!("[SCHED] {}", sched.name)),
                    repo_path,
                    driver: sched.driver.clone(),
                    model: None,
                    autonomy: Some(AutonomyMode::AutoEdit),
                    isolate_worktree: Some(false),
                })
                .await?;
            let done = self
                .send_prompt(sess.id, SendPromptRequest { text: sched.prompt.clone(), attachments: vec![] })
                .await;
            Ok::<_, OxideError>(match done {
                Ok(done) => done
                    .timeline
                    .iter()
                    .rev()
                    .find_map(|e| match e {
                        TimelineEntry::AssistantMessage { text, .. } => Some(text.chars().take(180).collect::<String>()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "Completed".into()),
                Err(e) => format!("Error: {e}"),
            })
        }
        .await;

        let summary = match &outcome {
            Ok(s) => s.clone(),
            Err(e) => format!("Error: {e}"),
        };
        let updated = self
            .set_run_state(id, |s| {
                s.running = false;
                s.last_summary = Some(summary.clone());
            })?
            .unwrap_or(sched);
        outcome?;

        #[cfg(all(windows, not(test)))]
        send_windows_toast(&format!("OXIDE: {}", updated.name), &summary);

        Ok(updated)
    }

    /// Checks this machine's enabled tasks and runs any that are due at `Utc::now()`.
    pub async fn tick_schedules(self: &Arc<Self>) {
        let now = Utc::now();
        let here = self.role_home();
        let due: Vec<Uuid> = self
            .list_schedules()
            .into_iter()
            .filter(|s| {
                s.enabled
                    && !s.running
                    && s.home.unwrap_or(here) == here
                    && is_schedule_due(&s.schedule, s.tz.as_deref(), s.last_run_at, now)
            })
            .map(|s| s.id)
            .collect();
        for id in due {
            let eng = Arc::clone(self);
            tokio::spawn(async move {
                let _ = eng.run_scheduled_agent(id).await;
            });
        }
    }

    /// Lets CLI drivers reach OXIDE's tools at `<base_url>/mcp/<chat>`.
    pub fn set_mcp_endpoint(&self, base_url: impl Into<String>, secret: impl Into<String>) {
        *self.mcp_endpoint.write().unwrap_or_else(|e| e.into_inner()) = Some((base_url.into(), secret.into()));
    }

    /// The token a chat's MCP endpoint accepts (None until the daemon set the endpoint).
    pub fn mcp_token_for(&self, session_id: Uuid) -> Option<String> {
        let ep = self.mcp_endpoint.read().unwrap_or_else(|e| e.into_inner());
        ep.as_ref().map(|(_, secret)| crate::mcp::session_token(secret, session_id))
    }

    fn mcp_access(&self, session_id: Uuid) -> Option<crate::drivers::McpAccess> {
        let ep = self.mcp_endpoint.read().unwrap_or_else(|e| e.into_inner());
        ep.as_ref().map(|(base, secret)| crate::drivers::McpAccess {
            url: format!("{}/mcp/{session_id}", base.trim_end_matches('/')),
            token: crate::mcp::session_token(secret, session_id),
        })
    }

    /// Marks a turn as running for MCP: tool calls go to `tx` (the turn's stream).
    /// `send_prompt` does this itself; public so embedders and tests can drive it.
    pub async fn mcp_begin_turn(&self, session_id: Uuid, tx: mpsc::UnboundedSender<DriverStreamEvent>) {
        self.active_turns.write().await.insert(session_id, tx);
    }

    pub async fn mcp_end_turn(&self, session_id: Uuid) {
        self.active_turns.write().await.remove(&session_id);
    }

    pub async fn mcp_turn_active(&self, session_id: Uuid) -> bool {
        self.active_turns.read().await.contains_key(&session_id)
    }

    /// Asks at the gate if this chat's autonomy mode wants it. Ok(true) = go ahead.
    /// A denial is recorded in the timeline like the API drivers' denials.
    pub async fn mcp_gate(&self, session_id: Uuid, tool: &str, args_json: &str) -> OxideResult<bool> {
        let autonomy = self.get_session(session_id).await?.autonomy;
        let Some(kind) = crate::drivers::tool_gate(autonomy, tool) else { return Ok(true) };
        let rx = self
            .request_approval(session_id, kind, format!("{tool}: {args_json}"), args_json.to_string())
            .await?;
        let approved = rx.await.map_err(|_| OxideError::Cancelled)? != ApprovalDecision::Deny;
        if !approved {
            self.mcp_record(session_id, tool, "denied by user", "Action denied by user at Execution Gate.", 0, false)
                .await;
        }
        Ok(approved)
    }

    /// Claude Code asks here before it does something its permission mode does not cover.
    pub async fn ask_permission(&self, session_id: Uuid, tool: &str, input: &serde_json::Value) -> OxideResult<bool> {
        if self.get_session(session_id).await?.autonomy == AutonomyMode::FullAuto {
            return Ok(true);
        }
        let kind = match tool {
            "Bash" | "PowerShell" => GateKind::ShellCommand,
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => GateKind::FileWrite,
            _ => GateKind::McpTool,
        };
        let detail = input.to_string();
        let short = crate::import::truncate_chars(&detail, 400);
        let rx = self.request_approval(session_id, kind, format!("{tool}: {short}"), detail).await?;
        Ok(rx.await.map_err(|_| OxideError::Cancelled)? != ApprovalDecision::Deny)
    }

    /// Shows a tool call in the running turn's timeline. False if no turn is running.
    pub async fn mcp_record(&self, session_id: Uuid, tool: &str, detail: &str, output: &str, duration_ms: u64, ok: bool) -> bool {
        let Some(tx) = self.active_turns.read().await.get(&session_id).cloned() else { return false };
        tx.send(DriverStreamEvent::ToolCall {
            tool_name: format!("oxide:{tool}"),
            detail: detail.to_string(),
            output: crate::import::truncate_chars(output, 4000),
            duration_ms,
            ok,
        })
        .is_ok()
    }

    /// Runs a browser or PC tool for a CLI driver: gate, run, record.
    pub async fn mcp_call_agent_tool(&self, session_id: Uuid, tool: &str, args_json: &str) -> OxideResult<crate::mcp::McpToolResult> {
        if !self.mcp_turn_active(session_id).await {
            return Err(OxideError::InvalidInput("no OXIDE turn is running for this chat".into()));
        }
        if tool.starts_with("pc_") && !self.pc.is_armed() {
            return Ok(crate::mcp::McpToolResult { text: crate::pc::PcError::NotArmed.to_string(), ok: false, image_jpeg_b64: None });
        }
        if !self.mcp_gate(session_id, tool, args_json).await? {
            return Ok(crate::mcp::McpToolResult { text: "The user denied this action.".into(), ok: false, image_jpeg_b64: None });
        }
        let t0 = std::time::Instant::now();
        let (detail, output, ok, image) =
            crate::drivers::run_agent_tool(Some(&self.browser), Some(&self.pc), tool, args_json).await;
        self.mcp_record(session_id, tool, &detail, &output, t0.elapsed().as_millis() as u64, ok).await;
        Ok(crate::mcp::McpToolResult { text: output, ok, image_jpeg_b64: image })
    }

    /// PC control (screen, mouse, keyboard). Off until the user arms it.
    pub fn pc(&self) -> Arc<crate::pc::PcControl> {
        Arc::clone(&self.pc)
    }

    /// The shared agent browser (started on first use).
    pub fn browser(&self) -> Arc<crate::browser::AgentBrowser> {
        Arc::clone(&self.browser)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OxideEvent> {
        self.events_tx.subscribe()
    }

    pub fn emit(&self, event: OxideEvent) {
        let _ = self.events_tx.send(event);
    }

    pub async fn list_sessions(&self) -> Vec<Session> {
        let mut items: Vec<Session> = self.sessions.read().await.values().cloned().collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        items
    }

    pub async fn get_session(&self, id: Uuid) -> OxideResult<Session> {
        self.sessions
            .read()
            .await
            .get(&id)
            .cloned()
            .ok_or(OxideError::SessionNotFound(id))
    }

    pub async fn delete_session(&self, id: Uuid) -> OxideResult<()> {
        if let Some(token) = self.cancellations.write().await.remove(&id) {
            token.cancel();
        }
        let removed = self.sessions.write().await.remove(&id);
        let Some(sess) = removed else {
            return Err(OxideError::SessionNotFound(id));
        };
        if let Some(wt) = sess.worktree_path.as_deref() {
            let _ = remove_worktree(
                std::path::Path::new(&sess.repo_path),
                std::path::Path::new(wt),
                None,
            )
            .await;
        }
        self.store.delete_session(id)?;
        self.emit(OxideEvent::SessionDeleted { session_id: id });
        Ok(())
    }

    pub async fn toggle_archive(&self, id: Uuid) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or(OxideError::SessionNotFound(id))?;
        sess.archived = !sess.archived;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub async fn toggle_pin(&self, id: Uuid) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or(OxideError::SessionNotFound(id))?;
        sess.pinned = !sess.pinned;
        // Edits count as edits for chat sync (the newer one wins on the other machine).
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Renames a chat. A name the user chose is never replaced by a generated title.
    pub async fn rename_session(&self, id: Uuid, name: &str) -> OxideResult<Session> {
        let name: String = name.trim().chars().take(120).collect();
        if name.is_empty() {
            return Err(OxideError::InvalidInput("the name cannot be empty".into()));
        }
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or(OxideError::SessionNotFound(id))?;
        sess.name = name;
        sess.title_generated = true;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);
        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Sets or clears a session's custom sidebar group.
    pub async fn set_group(&self, id: Uuid, group: Option<String>) -> OxideResult<Session> {
        let group = group.map(|g| g.trim().to_string()).filter(|g| !g.is_empty());
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or(OxideError::SessionNotFound(id))?;
        sess.group = group;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);
        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Lists chats other apps saved on this machine, marking ones already imported.
    pub async fn import_scan(&self) -> Vec<ImportCandidate> {
        let Some(home) = user_home() else {
            return Vec::new();
        };
        let chats = tokio::task::spawn_blocking(move || crate::import::scan_all(&home))
            .await
            .unwrap_or_default();
        let known = self.imported_index().await;
        chats
            .iter()
            .map(|c| {
                let prior = known.get(&(c.app.to_string(), c.external_id.clone()));
                ImportCandidate {
                    app: c.app.to_string(),
                    external_id: c.external_id.clone(),
                    title: c.title.clone(),
                    project_dir: c.project_dir.clone(),
                    path: c.path.clone(),
                    messages: c.messages.len(),
                    updated_at: c.updated_at,
                    imported_as: prior.map(|p| p.0),
                    stale: prior.is_some_and(|p| p.1 < c.mtime_ms),
                }
            })
            .collect()
    }

    /// `(app, external_id)` → (session id, source mtime) for every imported session.
    async fn imported_index(&self) -> HashMap<(String, String), (Uuid, i64)> {
        self.sessions
            .read()
            .await
            .values()
            .filter_map(|s| {
                let src = s.source.as_ref()?;
                Some(((src.app.clone(), src.external_id.clone()), (s.id, src.source_mtime)))
            })
            .collect()
    }

    /// Imports the requested chats. A chat imported before is updated in place when its
    /// source changed; turns added in OXIDE since then are kept after the imported ones.
    /// No per-session events are sent (an import can be hundreds of chats): clients reload
    /// the session list when this returns.
    pub async fn import_chats(&self, req: ImportRequest) -> OxideResult<ImportReport> {
        let Some(home) = user_home() else {
            return Err(OxideError::InvalidInput("no home directory".into()));
        };
        let chats = tokio::task::spawn_blocking(move || crate::import::scan_all(&home))
            .await
            .unwrap_or_default();
        self.import_parsed(chats, req).await
    }

    pub async fn import_parsed(
        &self,
        chats: Vec<crate::import::ParsedChat>,
        req: ImportRequest,
    ) -> OxideResult<ImportReport> {
        let wanted: std::collections::HashSet<ImportKey> = req.items.into_iter().collect();
        let known = self.imported_index().await;
        let mut report = ImportReport::default();

        for chat in chats {
            let key = ImportKey {
                app: chat.app.to_string(),
                external_id: chat.external_id.clone(),
            };
            if !req.all && !wanted.contains(&key) {
                continue;
            }
            match known.get(&(key.app.clone(), key.external_id.clone())) {
                Some((_, mtime)) if *mtime >= chat.mtime_ms => report.unchanged += 1,
                Some((id, _)) => {
                    let mut sessions = self.sessions.write().await;
                    let Some(sess) = sessions.get_mut(id) else { continue };
                    if sess.home.is_some_and(|h| h != self.role_home()) {
                        // Re-reading rewrites history, which only the machine running the chat does.
                        report.unchanged += 1;
                        continue;
                    }
                    let fresh = crate::import::to_session(&chat);
                    let kept_from = sess.source.as_ref().map_or(0, |s| s.entries);
                    let mut timeline = fresh.timeline;
                    timeline.extend(sess.timeline.iter().skip(kept_from).cloned());
                    sess.timeline = timeline;
                    sess.history_epoch = Some(new_epoch());
                    sess.source = fresh.source;
                    sess.updated_at = sess.updated_at.max(fresh.updated_at);
                    let updated = sess.clone();
                    drop(sessions);
                    if let Err(e) = self.store.save_session(&updated) {
                        report.failed.push(format!("{}: {e}", chat.title));
                        continue;
                    }
                    report.updated += 1;
                }
                None => {
                    let session = crate::import::to_session(&chat);
                    if let Err(e) = self.store.save_session(&session) {
                        report.failed.push(format!("{}: {e}", chat.title));
                        continue;
                    }
                    self.sessions.write().await.insert(session.id, session);
                    report.created += 1;
                }
            }
        }
        Ok(report)
    }

    /// Copies a session's timeline up to (and including) `upto_entry_id` into a new session.
    /// The fork starts with no CLI resume id, so CLI drivers replay the copied history.
    pub async fn fork_session(&self, id: Uuid, upto_entry_id: Uuid) -> OxideResult<Session> {
        let src = self.get_session(id).await?;
        let pos = src
            .timeline
            .iter()
            .position(|e| entry_id(e) == Some(upto_entry_id))
            .ok_or_else(|| OxideError::InvalidInput(format!("entry {upto_entry_id} not in session")))?;
        let now = Utc::now();
        let new_id = Uuid::new_v4();
        let fork = Session {
            id: new_id,
            name: format!("{} ⑂", src.name),
            branch: if src.branch.starts_with("wt/") {
                format!("{}-fork-{}", src.branch, &new_id.to_string()[..4])
            } else {
                src.branch.clone()
            },
            worktree_path: None,
            status: SessionStatus::Idle,
            archived: false,
            pinned: false,
            forked_from: Some(src.id),
            source: None,
            group: src.group.clone(),
            title_generated: true,
            cli_session_id: None,
            thinking_text: None,
            tasks: Vec::new(),
            timeline: src.timeline[..=pos].to_vec(),
            usage: SessionUsage::default(),
            created_at: now,
            updated_at: now,
            ..src
        };
        self.store.save_session(&fork)?;
        self.sessions.write().await.insert(new_id, fork.clone());
        self.emit(OxideEvent::SessionCreated {
            session: fork.clone(),
        });
        Ok(fork)
    }

    /// Drops user turn `turn` and everything after it, then sends that prompt again
    /// (optionally edited) on the session's current driver.
    pub async fn retry_turn(
        self: &Arc<Self>,
        id: Uuid,
        turn: u32,
        text: Option<String>,
    ) -> OxideResult<Session> {
        let (orig_text, attachments) = {
            let mut sessions = self.sessions.write().await;
            let sess = sessions
                .get_mut(&id)
                .ok_or(OxideError::SessionNotFound(id))?;
            if matches!(sess.status, SessionStatus::Thinking | SessionStatus::Running) {
                return Err(OxideError::InvalidInput("session is busy; stop it first".into()));
            }
            let pos = sess
                .timeline
                .iter()
                .position(|e| matches!(e, TimelineEntry::UserPrompt { turn: t, .. } if *t == turn))
                .ok_or_else(|| OxideError::InvalidInput(format!("no user turn #{turn}")))?;
            let (orig_text, attachments) = match &sess.timeline[pos] {
                TimelineEntry::UserPrompt { text, attachments, .. } => (text.clone(), attachments.clone()),
                _ => (String::new(), Vec::new()),
            };
            sess.timeline.truncate(pos);
            sess.history_epoch = Some(new_epoch());
            // The CLI's own conversation still contains the dropped turns.
            sess.cli_session_id = None;
            sess.updated_at = Utc::now();
            self.store.save_session(sess)?;
            (orig_text, attachments)
        };
        let text = text.filter(|t| !t.trim().is_empty()).unwrap_or(orig_text);
        self.send_prompt(id, SendPromptRequest { text, attachments }).await
    }

    pub fn list_workspaces(&self) -> OxideResult<Vec<Workspace>> {
        self.store.list_workspaces()
    }

    pub fn add_workspace(&self, path: &str, name: Option<&str>) -> OxideResult<Workspace> {
        if !std::path::Path::new(path).is_dir() {
            return Err(OxideError::InvalidInput(format!(
                "workspace folder does not exist: {path}"
            )));
        }
        self.store.add_workspace(path, name)
    }

    pub fn delete_workspace(&self, id: Uuid) -> OxideResult<()> {
        self.store.delete_workspace(id)
    }

    pub async fn create_session(&self, req: CreateSessionRequest) -> OxideResult<Session> {
        if req.repo_path.trim().is_empty() {
            return Err(OxideError::InvalidInput("repo_path cannot be empty".into()));
        }
        let id = Uuid::new_v4();
        let short = &id.to_string()[..6];
        let has_custom_name = req.name.as_deref().is_some_and(|s| !s.trim().is_empty());
        let name = req
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("New Chat ({short})"));
        let isolate = req.isolate_worktree.unwrap_or(true);
        let branch = if isolate {
            format!("wt/{}", sanitize_branch(&name))
        } else {
            "main".into()
        };
        let worktree_path = if isolate {
            let wt_branch = format!("{branch}-{short}");
            let repo_dir = std::path::Path::new(&req.repo_path);
            let wt_root = self.oxide_home.join("worktrees");
            create_worktree(repo_dir, &wt_root, &wt_branch)
                .await
                .ok()
                .map(|p| p.display().to_string())
        } else {
            None
        };
        let effective_branch = if worktree_path.is_some() {
            format!("{branch}-{short}")
        } else {
            branch
        };
        let model = req
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| default_model_for(&req.driver));
        let now = Utc::now();

        let session = Session {
            id,
            name,
            repo_path: req.repo_path,
            branch: effective_branch,
            worktree_path,
            driver: req.driver,
            model,
            autonomy: req.autonomy.unwrap_or(AutonomyMode::Ask),
            status: SessionStatus::Idle,
            archived: false,
            pinned: false,
            forked_from: None,
            source: None,
            group: None,
            title_generated: has_custom_name,
            cli_session_id: None,
            thinking_text: None,
            tasks: Vec::new(),
            timeline: Vec::new(),
            usage: SessionUsage::default(),
            created_at: now,
            updated_at: now,
            home: None,
            history_epoch: None,
            parked_location: None,
        };

        self.store.save_session(&session)?;
        self.sessions.write().await.insert(id, session.clone());
        self.emit(OxideEvent::SessionCreated {
            session: session.clone(),
        });
        Ok(session)
    }

    pub async fn switch_driver(
        &self,
        session_id: Uuid,
        driver: DriverKind,
        model: Option<String>,
    ) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        if sess.driver != driver {
            sess.cli_session_id = None;
        }
        sess.driver = driver.clone();
        sess.model = model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| default_model_for(&driver));
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub async fn set_autonomy(
        &self,
        session_id: Uuid,
        autonomy: AutonomyMode,
    ) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.autonomy = autonomy;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);
        // Choosing a mode starts it from scratch.
        self.granted.lock().unwrap_or_else(|e| e.into_inner()).retain(|(chat, _)| *chat != session_id);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub async fn set_repo_path(
        &self,
        session_id: Uuid,
        repo_path: String,
    ) -> OxideResult<Session> {
        let path = std::path::Path::new(&repo_path);
        if !path.is_dir() {
            return Err(OxideError::InvalidInput(format!(
                "directory does not exist: {repo_path}"
            )));
        }
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.repo_path = repo_path;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Cancels an actively thinking/running session cleanly without leaving orphan processes.
    pub async fn stop_session(&self, session_id: Uuid) -> OxideResult<Session> {
        if let Some(token) = self.cancellations.write().await.remove(&session_id) {
            token.cancel();
        }
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.status = SessionStatus::Idle;
        sess.thinking_text = None;
        // A question from a stopped turn has nobody waiting for the answer.
        let mut closed = Vec::new();
        for e in &mut sess.timeline {
            if let TimelineEntry::Gate { request } = e
                && request.resolved.is_none()
            {
                request.resolved = Some(ApprovalDecision::Deny);
                closed.push(request.gate_id);
            }
        }
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);
        {
            let mut gates = self.pending_gates.write().await;
            for gate_id in closed {
                if let Some(tx) = gates.remove(&gate_id) {
                    let _ = tx.send(ApprovalDecision::Deny);
                }
            }
        }

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Rewinds a session timeline back to a specific checkpoint ID (1-click undo).
    pub async fn rewind_checkpoint(
        &self,
        session_id: Uuid,
        checkpoint_id: &str,
    ) -> OxideResult<Session> {
        self.rewind_with_files(session_id, checkpoint_id).await.map(|(s, _)| s)
    }

    /// Rewinds the timeline and, when a file snapshot exists for the checkpoint, the files.
    /// The file state from before the rewind is kept, so the rewind itself can be undone.
    pub async fn rewind_with_files(
        &self,
        session_id: Uuid,
        checkpoint_id: &str,
    ) -> OxideResult<(Session, Option<crate::worktree::RestoreReport>)> {
        let repo = self.get_session(session_id).await?.repo_path;
        let cp_ref = crate::worktree::checkpoint_ref(&session_id, checkpoint_id);
        let dir = std::path::PathBuf::from(&repo);
        let has_snapshot = crate::worktree::is_git_repo(&dir).await
            && tokio::process::Command::new("git").quiet()
                .args(["rev-parse", "--verify", "-q", &cp_ref])
                .current_dir(&dir)
                .output()
                .await
                .map(|o| o.status.success())
                .unwrap_or(false);
        let files = if has_snapshot {
            let undo = format!("{cp_ref}-undo-{}", Utc::now().timestamp());
            Some(crate::worktree::restore(&dir, &cp_ref, &undo).await?)
        } else {
            None
        };
        let session = self.rewind_timeline(session_id, checkpoint_id).await?;
        Ok((session, files))
    }

    async fn rewind_timeline(&self, session_id: Uuid, checkpoint_id: &str) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        let pos = sess
            .timeline
            .iter()
            .position(|entry| match entry {
                TimelineEntry::AssistantMessage {
                    checkpoint_id: Some(cp),
                    ..
                } => cp == checkpoint_id,
                _ => false,
            })
            .ok_or_else(|| OxideError::CheckpointNotFound(checkpoint_id.to_string()))?;

        sess.timeline.truncate(pos + 1);
        sess.history_epoch = Some(new_epoch());
        sess.status = SessionStatus::ReadyToReview;
        sess.thinking_text = None;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Sends a user prompt to a session, streaming live Thinking, Tasklist, and Assistant updates.
    pub async fn send_prompt(
        self: &Arc<Self>,
        session_id: Uuid,
        req: SendPromptRequest,
    ) -> OxideResult<Session> {
        if req.text.trim().is_empty() {
            return Err(OxideError::InvalidInput("prompt text cannot be empty".into()));
        }
        if req.text.trim().eq_ignore_ascii_case("/compact") {
            return self.compact_session(session_id).await;
        }

        // Cancel any previous in-flight run on the same session
        if let Some(old) = self.cancellations.write().await.remove(&session_id) {
            old.cancel();
        }
        let cancel = CancellationToken::new();
        self.cancellations
            .write()
            .await
            .insert(session_id, cancel.clone());

        let (turn, repo_path, driver_kind, model, history, cli_session_id, autonomy, needs_title, import_note) = {
            let mut sessions = self.sessions.write().await;
            let sess = sessions
                .get_mut(&session_id)
                .ok_or(OxideError::SessionNotFound(session_id))?;

            let prior_history: Vec<HistoryMessage> = sess
                .timeline
                .iter()
                .filter_map(|e| match e {
                    TimelineEntry::UserPrompt { text, .. } => Some(HistoryMessage {
                        role: "user".into(),
                        content: text.clone(),
                    }),
                    TimelineEntry::AssistantMessage { text, .. } => Some(HistoryMessage {
                        role: "assistant".into(),
                        content: text.clone(),
                    }),
                    _ => None,
                })
                .collect();

            let next_turn = sess
                .timeline
                .iter()
                .filter(|e| matches!(e, TimelineEntry::UserPrompt { .. }))
                .count() as u32
                + 1;

            let user_entry = TimelineEntry::UserPrompt {
                id: Uuid::new_v4(),
                turn: next_turn,
                text: req.text.clone(),
                attachments: req.attachments.clone(),
                created_at: Utc::now(),
                origin: Some(self.role_home()),
            };
            sess.timeline.push(user_entry.clone());
            sess.status = SessionStatus::Thinking;
            sess.thinking_text = None;
            // Steps belong to a plan (`run_planner_workers`); an ordinary message starts clean.
            sess.tasks.clear();
            sess.updated_at = Utc::now();

            self.store.save_session(sess)?;
            self.emit(OxideEvent::TimelineAppended {
                session_id,
                entry: user_entry,
            });
            self.emit(OxideEvent::TasksUpdated {
                session_id,
                tasks: sess.tasks.clone(),
            });
            self.emit(OxideEvent::SessionUpdated {
                session: sess.clone(),
            });

            let effective_resume = sess.cli_session_id.clone().or_else(|| {
                let src = sess.source.as_ref()?;
                if crate::import::app_driver(&src.app) != sess.driver {
                    return None;
                }
                let norm = |p: &str| {
                    p.replace('\\', "/")
                        .trim_end_matches('/')
                        .to_lowercase()
                };
                if !src.project_dir.is_empty() && norm(&src.project_dir) == norm(&sess.repo_path) {
                    Some(src.external_id.clone())
                } else {
                    None
                }
            });

            (
                next_turn,
                effective_workdir(&sess.worktree_path.clone().unwrap_or_else(|| sess.repo_path.clone())),
                sess.driver.clone(),
                sess.model.clone(),
                prior_history,
                effective_resume,
                sess.autonomy,
                !sess.title_generated,
                sess.source.as_ref().map(|src| {
                    format!(
                        "This conversation was started in {} and imported into OXIDE. The turns below are its history; continue from where it left off.",
                        crate::import::app_label(&src.app)
                    )
                }),
            )
        };

        // Gather cross-driver project memory for this repo
        let memories = self.store.list_memory(Some(&repo_path)).unwrap_or_default();
        let memory_context = if memories.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = memories
                .iter()
                .map(|m| format!("- {}: {}", m.key, m.value))
                .collect();
            format!("Project Memory:\n{}", lines.join("\n"))
        };
        let memory_context = match import_note {
            Some(note) if memory_context.is_empty() => note,
            Some(note) => format!("{note}\n\n{memory_context}"),
            None => memory_context,
        };

        // The chat's assistant (if any) travels as system rules to every driver.
        let assistant_rules = self.assistant_rules(session_id);

        // Inject attached file contents so every driver (CLI, Groq, Local) can read attached files
        let mut full_prompt = req.text.clone();
        if !req.attachments.is_empty() {
            full_prompt.push_str("\n\nAttached files:\n");
            for path_str in &req.attachments {
                let p = std::path::Path::new(path_str);
                if let Ok(bytes) = std::fs::read(p) {
                    let slice = if bytes.len() > 32_768 {
                        &bytes[..32_768]
                    } else {
                        &bytes[..]
                    };
                    let body = String::from_utf8_lossy(slice);
                    full_prompt.push_str(&format!("\n--- FILE: {path_str} ---\n{body}\n"));
                } else {
                    full_prompt.push_str(&format!("\n--- FILE: {path_str} (path reference) ---\n"));
                }
            }
        }

        let provider_cfg = self.get_provider_settings();
        let candidates: Vec<DriverKind> = if driver_kind == DriverKind::Auto {
            let quotas = self.get_quotas().await;
            let picked = pick_auto_candidates(&provider_cfg.auto_fallback_order, &quotas);
            if picked.is_empty() {
                return Err(OxideError::Driver {
                    driver: "Auto (Quota-Aware)".into(),
                    message: "no connected drivers with remaining quota in auto_fallback_order"
                        .into(),
                });
            }
            picked
        } else {
            vec![driver_kind.clone()]
        };

        let resolve_model_for = |dk: &DriverKind| -> String {
            let explicit_model =
                (!model.trim().is_empty() && model != "default" && model != "auto")
                    .then(|| model.clone());
            match dk {
                DriverKind::GroqApi => explicit_model
                    .filter(|_| driver_kind == DriverKind::GroqApi)
                    .or_else(|| {
                        (!provider_cfg.groq_model.trim().is_empty())
                            .then(|| provider_cfg.groq_model.clone())
                    })
                    .unwrap_or_else(|| "llama-3.3-70b-versatile".into()),
                DriverKind::OpenAiCompatible => explicit_model
                    .filter(|_| driver_kind == DriverKind::OpenAiCompatible)
                    .or_else(|| {
                        (!provider_cfg.openai_model.trim().is_empty())
                            .then(|| provider_cfg.openai_model.clone())
                    })
                    .unwrap_or_else(|| "gpt-4.1".into()),
                DriverKind::LocalServer => explicit_model
                    .filter(|_| driver_kind == DriverKind::LocalServer)
                    .or_else(|| {
                        (!provider_cfg.local_model.trim().is_empty())
                            .then(|| provider_cfg.local_model.clone())
                    })
                    .unwrap_or_else(|| "qwen2.5-coder-32b".into()),
                _ => {
                    if driver_kind == DriverKind::Auto {
                        default_model_for(dk)
                    } else {
                        explicit_model.unwrap_or_else(|| model.clone())
                    }
                }
            }
        };

        // Live stream forwarder for Thinking, AssistantDelta, and native ToolCall events
        let (stream_tx, mut stream_rx) = mpsc::unbounded_channel::<DriverStreamEvent>();
        let engine_ref = Arc::clone(self);
        let stream_task = tokio::spawn(async move {
            let mut recorded_tools = Vec::new();
            while let Some(ev) = stream_rx.recv().await {
                match ev {
                    DriverStreamEvent::Thinking(text) => {
                        engine_ref.emit(OxideEvent::ThinkingDelta { session_id, text });
                    }
                    DriverStreamEvent::AssistantDelta(chunk) => {
                        engine_ref.emit(OxideEvent::AssistantDelta { session_id, chunk });
                    }
                    DriverStreamEvent::ToolCall {
                        tool_name,
                        detail,
                        output,
                        duration_ms,
                        ok,
                    } => {
                        let entry = TimelineEntry::ToolCall {
                            id: Uuid::new_v4(),
                            tool_name,
                            detail,
                            output,
                            duration_ms,
                            ok,
                            created_at: Utc::now(),
                        };
                        engine_ref.emit(OxideEvent::TimelineAppended {
                            session_id,
                            entry: entry.clone(),
                        });
                        recorded_tools.push(entry);
                    }
                }
            }
            recorded_tools
        });

        let gate_engine = Arc::clone(self);
        let gate_checker: GateChecker = Arc::new(move |kind, summary, detail| {
            let eng = Arc::clone(&gate_engine);
            Box::pin(async move {
                let rx = eng.request_approval(session_id, kind, summary, detail).await?;
                rx.await.map_err(|_| OxideError::Cancelled)
            })
        });

        let started = std::time::Instant::now();
        // While the turn runs, OXIDE's MCP endpoint accepts this chat's tool calls.
        self.mcp_begin_turn(session_id, stream_tx.clone()).await;

        let mut used_driver = candidates[0].clone();
        let mut effective_model_label = resolve_model_for(&used_driver);
        let mut exec_res = Err(OxideError::Driver {
            driver: "Auto (Quota-Aware)".into(),
            message: "no candidates attempted".into(),
        });

        for (idx, cand) in candidates.iter().enumerate() {
            used_driver = cand.clone();
            effective_model_label = resolve_model_for(cand);
            if driver_kind == DriverKind::Auto && idx == 0 {
                let _ = stream_tx.send(DriverStreamEvent::ToolCall {
                    tool_name: "auto_router".into(),
                    detail: format!(
                        "Selected {} ({}) by remaining quota",
                        cand.display_name(),
                        effective_model_label
                    ),
                    output: String::new(),
                    duration_ms: 0,
                    ok: true,
                });
            }

            let driver = build_driver(cand, &provider_cfg, Some(&effective_model_label));
            let res = driver
                .execute(
                    DriverRequest {
                        prompt: full_prompt.clone(),
                        history: history.clone(),
                        model: effective_model_label.clone(),
                        repo_path: repo_path.clone(),
                        memory_context: memory_context.clone(),
                        system_rules: assistant_rules.clone(),
                        cli_session_id: if idx == 0 && driver_kind != DriverKind::Auto {
                            cli_session_id.clone()
                        } else {
                            None
                        },
                        autonomy,
                        gate_checker: Some(Arc::clone(&gate_checker)),
                        browser: Some(self.browser()),
                        pc: Some(self.pc()),
                        mcp: self.mcp_access(session_id),
                        external_mcps: self.enabled_external_mcps(),
                    },
                    Some(stream_tx.clone()),
                    cancel.clone(),
                )
                .await;

            match res {
                Ok(resp) => {
                    exec_res = Ok(resp);
                    break;
                }
                Err(err) if is_limit_error(&err.to_string()) && idx + 1 < candidates.len() => {
                    let next = &candidates[idx + 1];
                    let _ = stream_tx.send(DriverStreamEvent::ToolCall {
                        tool_name: "auto_router".into(),
                        detail: format!(
                            "{} hit a usage/rate limit → switching to {}",
                            cand.display_name(),
                            next.display_name()
                        ),
                        output: err.to_string(),
                        duration_ms: 0,
                        ok: false,
                    });
                    continue;
                }
                Err(err) => {
                    exec_res = Err(err);
                    break;
                }
            }
        }
        drop(stream_tx);
        // Drop the MCP sender first: the stream task ends once every sender is gone.
        self.mcp_end_turn(session_id).await;

        let streamed_tools = stream_task.await.unwrap_or_default();
        self.cancellations.write().await.remove(&session_id);

        match exec_res {
            Ok(resp) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let cp_id = format!("cp-{}", &Uuid::new_v4().to_string()[..6]);
                let generated_title = if needs_title {
                    Some(generate_session_title(&req.text, &resp.reply_text, &provider_cfg).await)
                } else {
                    None
                };

                let mut sessions = self.sessions.write().await;
                let sess = sessions
                    .get_mut(&session_id)
                    .ok_or(OxideError::SessionNotFound(session_id))?;

                if let Some(title) = generated_title {
                    sess.name = title.clone();
                    sess.title_generated = true;
                    if sess.branch.starts_with("wt/") {
                        sess.branch = format!("wt/{}", sanitize_branch(&title));
                    }
                }

                for tool_entry in streamed_tools {
                    sess.timeline.push(tool_entry);
                }

                if let Some(reason) = resp.reasoning_summary {
                    let think_entry = TimelineEntry::Thinking {
                        id: Uuid::new_v4(),
                        duration_ms: elapsed_ms,
                        summary: reason,
                        created_at: Utc::now(),
                    };
                    sess.timeline.push(think_entry.clone());
                    self.emit(OxideEvent::TimelineAppended {
                        session_id,
                        entry: think_entry,
                    });
                }

                let reply_entry = TimelineEntry::AssistantMessage {
                    id: Uuid::new_v4(),
                    turn,
                    text: resp.reply_text,
                    checkpoint_id: Some(cp_id),
                    created_at: Utc::now(),
                    driver: Some(used_driver.clone()),
                    model: Some(effective_model_label.clone()),
                    origin: Some(self.role_home()),
                };
                sess.timeline.push(reply_entry.clone());
                sess.thinking_text = None;
                sess.status = SessionStatus::ReadyToReview;
                if let Some(cid) = resp.cli_session_id {
                    sess.cli_session_id = Some(cid);
                }
                for step in &mut sess.tasks {
                    step.status = TaskStatus::Done;
                }
                sess.usage.input_tokens += resp.input_tokens;
                sess.usage.output_tokens += resp.output_tokens;
                sess.usage.estimated_usd += resp.estimated_usd;
                sess.updated_at = Utc::now();

                let updated = sess.clone();
                drop(sessions);

                // Snapshot the files this turn left, so ↺ REWIND can bring them back.
                if let Some(TimelineEntry::AssistantMessage { checkpoint_id: Some(cp), .. }) = updated.timeline.last() {
                    let dir = std::path::PathBuf::from(&updated.repo_path);
                    let r = crate::worktree::checkpoint_ref(&session_id, cp);
                    if crate::worktree::is_git_repo(&dir).await
                        && let Err(e) = crate::worktree::snapshot(&dir, &r, &format!("oxide checkpoint {cp}")).await
                    {
                        tracing::warn!("file snapshot for {cp} failed: {e}");
                    }
                }

                self.store.save_session(&updated)?;
                self.emit(OxideEvent::TimelineAppended {
                    session_id,
                    entry: reply_entry,
                });
                self.emit(OxideEvent::TasksUpdated {
                    session_id,
                    tasks: updated.tasks.clone(),
                });
                self.emit(OxideEvent::SessionUpdated {
                    session: updated.clone(),
                });
                Ok(updated)
            }
            Err(OxideError::Cancelled) => self.get_session(session_id).await,
            Err(err) => {
                let mut sessions = self.sessions.write().await;
                if let Some(sess) = sessions.get_mut(&session_id) {
                    sess.status = SessionStatus::Error;
                    sess.thinking_text = None;
                    if let Some(step) = sess
                        .tasks
                        .iter_mut()
                        .find(|t| t.status == TaskStatus::InProgress)
                    {
                        step.status = TaskStatus::Failed;
                    }
                    sess.timeline.push(TimelineEntry::ToolCall {
                        id: Uuid::new_v4(),
                        tool_name: "driver_error".into(),
                        detail: err.to_string(),
                        output: String::new(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        ok: false,
                        created_at: Utc::now(),
                    });
                    sess.updated_at = Utc::now();
                    let _ = self.store.save_session(sess);
                    self.emit(OxideEvent::SessionUpdated {
                        session: sess.clone(),
                    });
                }
                Err(err)
            }
        }
    }

    /// Creates an execution gate (for shell commands, PC control, etc.) and waits for approval.
    pub async fn request_approval(
        &self,
        session_id: Uuid,
        kind: GateKind,
        summary: String,
        detail: String,
    ) -> OxideResult<oneshot::Receiver<ApprovalDecision>> {
        let (tx, rx) = oneshot::channel();
        let key = (session_id, grant_key(&kind, &summary));
        if self.granted.lock().unwrap_or_else(|e| e.into_inner()).contains(&key) {
            let _ = tx.send(ApprovalDecision::ApproveSession);
            return Ok(rx);
        }
        let gate_id = Uuid::new_v4();
        let req = ApprovalRequest {
            gate_id,
            session_id,
            kind,
            summary,
            detail,
            created_at: Utc::now(),
            resolved: None,
        };
        self.pending_gates.write().await.insert(gate_id, tx);

        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.status = SessionStatus::NeedsApproval;
        sess.timeline.push(TimelineEntry::Gate {
            request: req.clone(),
        });
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::ApprovalRequested { request: req });
        self.emit(OxideEvent::SessionUpdated { session: updated });
        Ok(rx)
    }

    pub async fn resolve_approval(
        &self,
        gate_id: Uuid,
        decision: ApprovalDecision,
    ) -> OxideResult<()> {
        let tx = self
            .pending_gates
            .write()
            .await
            .remove(&gate_id)
            .ok_or(OxideError::GateNotFound(gate_id))?;

        let running: Vec<Uuid> = self.cancellations.read().await.keys().copied().collect();
        let mut sessions = self.sessions.write().await;
        for sess in sessions.values_mut() {
            let mut touched = false;
            for entry in &mut sess.timeline {
                if let TimelineEntry::Gate { request } = entry
                    && request.gate_id == gate_id
                {
                    request.resolved = Some(decision);
                    touched = true;
                    if decision == ApprovalDecision::ApproveSession {
                        self.granted
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert((request.session_id, grant_key(&request.kind, &request.summary)));
                    }
                }
            }
            if touched {
                // The turn goes on after the answer; it sets its own status when it ends.
                sess.status = if running.contains(&sess.id) { SessionStatus::Running } else { SessionStatus::ReadyToReview };
                sess.updated_at = Utc::now();
                let updated = sess.clone();
                let _ = self.store.save_session(&updated);
                self.emit(OxideEvent::ApprovalResolved {
                    gate_id,
                    session_id: updated.id,
                    decision,
                });
                self.emit(OxideEvent::SessionUpdated { session: updated });
                break;
            }
        }
        drop(sessions);
        // Last, so the turn that goes on finds the answer (and what it allows) already saved.
        let _ = tx.send(decision);
        Ok(())
    }

    pub async fn export_report(&self, session_id: Uuid) -> OxideResult<String> {
        let sess = self.get_session(session_id).await?;
        Ok(export_session_markdown(&sess))
    }

    /// Condenses a long session timeline into a concise summary entry to free context tokens.
    pub async fn compact_session(&self, session_id: Uuid) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;

        let prev_count = sess.timeline.len();
        let mut bullets = Vec::new();
        for entry in &sess.timeline {
            match entry {
                TimelineEntry::UserPrompt { turn, text, .. } => {
                    let clip: String = text.chars().take(120).collect();
                    bullets.push(format!("- Turn #{turn} user: {clip}"));
                }
                TimelineEntry::AssistantMessage { turn, text, .. } => {
                    let clip: String = text.chars().take(140).collect();
                    bullets.push(format!("- Turn #{turn} assistant: {clip}"));
                }
                _ => {}
            }
        }
        let summary_text = if bullets.is_empty() {
            "Context compacted (session had no prior turns).".to_string()
        } else {
            format!(
                "**Context Compacted** ({prev_count} entries → 1 summary):\n\n{}",
                bullets.into_iter().rev().take(8).rev().collect::<Vec<_>>().join("\n")
            )
        };

        let cp_id = format!("cp-{}", &Uuid::new_v4().to_string()[..6]);
        sess.timeline = vec![TimelineEntry::AssistantMessage {
            id: Uuid::new_v4(),
            turn: 1,
            text: summary_text,
            checkpoint_id: Some(cp_id),
            created_at: Utc::now(),
            driver: None,
            model: Some("oxide-compact".into()),
            origin: None,
        }];
        sess.history_epoch = Some(new_epoch());
        sess.status = SessionStatus::Idle;
        sess.thinking_text = None;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Stages and commits all changes in the session's repository (or isolated worktree).
    pub async fn commit_session(&self, session_id: Uuid, message: &str) -> OxideResult<String> {
        let sess = self.get_session(session_id).await?;
        let dir = std::path::Path::new(sess.worktree_path.as_deref().unwrap_or(&sess.repo_path));
        commit_all(dir, message).await
    }

    /// Merges the session's worktree branch (if present) and marks the session as Merged.
    pub async fn merge_session(&self, session_id: Uuid) -> OxideResult<(Session, String)> {
        let sess = self.get_session(session_id).await?;
        let repo_dir = std::path::Path::new(&sess.repo_path);
        let msg = if let Some(wt) = sess.worktree_path.as_deref() {
            let wt_dir = std::path::Path::new(wt);
            let (merged, _) = merge_worktree_branch(
                repo_dir,
                wt_dir,
                &sess.branch,
                &format!("oxide: merge {}", sess.name),
            )
            .await?;
            let _ = remove_worktree(repo_dir, wt_dir, Some(&sess.branch)).await;
            if merged {
                "Merged into your folder".to_string()
            } else {
                "There was nothing to merge, so the copy was removed".to_string()
            }
        } else {
            merge_branch_ff(repo_dir, &sess.branch).await?
        };

        let mut sessions = self.sessions.write().await;
        let target = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        target.worktree_path = None;
        target.status = SessionStatus::Merged;
        for step in &mut target.tasks {
            step.status = TaskStatus::Done;
        }
        target.updated_at = Utc::now();
        let updated = target.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok((updated, msg))
    }

    pub fn list_memory(&self, repo_path: Option<&str>) -> OxideResult<Vec<MemoryEntry>> {
        self.store.list_memory(repo_path)
    }

    pub fn upsert_memory(
        &self,
        repo_path: &str,
        key: &str,
        value: &str,
        source_driver: DriverKind,
    ) -> OxideResult<MemoryEntry> {
        self.store.upsert_memory(repo_path, key, value, source_driver)
    }

    pub fn list_mcps(&self) -> OxideResult<Vec<McpServerConfig>> {
        self.store.load_mcps()
    }

    fn enabled_external_mcps(&self) -> Vec<McpServerConfig> {
        self.store
            .load_mcps()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                m.enabled
                    && m.id != "pc-control"
                    && m.id != "browser-cdp"
                    && !m.endpoint.trim().is_empty()
            })
            .collect()
    }

    pub fn upsert_mcp(&self, cfg: McpServerConfig) -> OxideResult<Vec<McpServerConfig>> {
        if cfg.id.trim().is_empty() || cfg.name.trim().is_empty() || cfg.endpoint.trim().is_empty()
        {
            return Err(OxideError::InvalidInput(
                "MCP id, name, and endpoint are required".into(),
            ));
        }
        self.store.save_mcp(&cfg)?;
        self.store.load_mcps()
    }

    /// Probes an MCP server (`initialize` + `tools/list`), updates its `tool_count` in SQLite,
    /// and returns the discovered tools.
    pub async fn probe_mcp(&self, id: &str) -> OxideResult<Vec<crate::mcp::ExternalMcpTool>> {
        let mut all = self.store.load_mcps()?;
        let Some(cfg) = all.iter_mut().find(|m| m.id == id) else {
            return Err(OxideError::InvalidInput(format!("unknown MCP server: {id}")));
        };
        let tools = crate::mcp::list_server_tools(cfg)
            .await
            .map_err(OxideError::InvalidInput)?;
        cfg.tool_count = tools.len() as u32;
        self.store.save_mcp(cfg)?;
        Ok(tools)
    }

    pub fn toggle_mcp(&self, id: &str) -> OxideResult<Vec<McpServerConfig>> {
        let mut all = self.store.load_mcps()?;
        let mut found = false;
        for m in &mut all {
            if m.id == id {
                m.enabled = !m.enabled;
                self.store.save_mcp(m)?;
                found = true;
            }
        }
        if !found {
            return Err(OxideError::InvalidInput(format!("unknown MCP server: {id}")));
        }
        Ok(all)
    }

    pub fn get_voice_config(&self) -> OxideResult<VoiceConfig> {
        self.store.load_voice_config()
    }

    pub fn update_voice_config(&self, cfg: VoiceConfig) -> OxideResult<VoiceConfig> {
        validate_voice_config(&cfg)?;
        self.store.save_voice_config(&cfg)?;
        Ok(cfg)
    }

    pub fn local_voice_status(&self) -> OxideResult<crate::voice::LocalVoiceStatus> {
        let cfg = self.store.load_voice_config()?;
        Ok(crate::voice::probe_local_voice(&self.oxide_home, &cfg))
    }

    pub async fn voice_transcribe(&self, audio_bytes: &[u8], mime: &str) -> OxideResult<String> {
        use crate::voice::SttProvider;
        let cfg = self.store.load_voice_config()?;
        let stt = crate::voice::WhisperCppStt::new(self.oxide_home.clone(), &cfg);
        stt.transcribe(audio_bytes, mime).await
    }

    pub async fn voice_synthesize(&self, text: &str, voice_override: Option<&str>) -> OxideResult<Vec<u8>> {
        use crate::voice::TtsProvider;
        let cfg = self.store.load_voice_config()?;
        let voice = voice_override.unwrap_or(&cfg.tts_voice);
        let tts = crate::voice::PiperTts::new(self.oxide_home.clone(), &cfg);
        tts.synthesize(text, voice).await
    }

    pub async fn get_quotas(&self) -> Vec<QuotaSnapshot> {
        let today_usd: f64 = self
            .sessions
            .read()
            .await
            .values()
            .filter(|s| s.updated_at.date_naive() == Utc::now().date_naive())
            .map(|s| s.usage.estimated_usd)
            .sum();
        let manual: Vec<ManualLimit> = self
            .store
            .load_kv_json("provider_limits")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let cfg = self.get_provider_settings();
        let keys = ApiKeyPresence {
            groq: !cfg.groq_api_key.trim().is_empty() || std::env::var("GROQ_API_KEY").is_ok(),
            openai: !cfg.openai_api_key.trim().is_empty() || std::env::var("OPENAI_API_KEY").is_ok(),
        };
        let home = user_home();
        // Log scanning is blocking file IO.
        let claude = self.claude_usage.lock().unwrap_or_else(|e| e.into_inner()).clone();
        tokio::task::spawn_blocking(move || probe_all(home.as_deref(), claude.as_ref(), today_usd, &manual, &keys, Utc::now()))
            .await
            .unwrap_or_default()
    }

    /// Asks Claude Code for its limits in the background and announces the answer. Asked at
    /// most every three minutes.
    pub fn refresh_claude_usage(self: &Arc<Self>) {
        let min = std::time::Duration::from_secs(180);
        {
            let mut asked = self.claude_asked.lock().unwrap_or_else(|e| e.into_inner());
            if asked.is_some_and(|t| t.elapsed() < min) {
                return;
            }
            *asked = Some(std::time::Instant::now());
        }
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let Some(usage) = ask_claude(&engine.oxide_home).await else { return };
            *engine.claude_usage.lock().unwrap_or_else(|e| e.into_inner()) = Some(usage);
            engine.emit(OxideEvent::QuotaUpdated { snapshots: engine.get_quotas().await });
        });
    }

    /// Saves user calibrations. Entries that carry a % are stamped with `calibrated_at`
    /// so the probes can tell when a window has rolled over since.
    pub fn save_provider_limits(&self, limits: serde_json::Value) -> OxideResult<()> {
        let now = Utc::now().to_rfc3339();
        let previous = self.store.load_kv_json("provider_limits").ok().flatten();
        let mut arr = limits.as_array().cloned().unwrap_or_default();
        for item in &mut arr {
            let Some(obj) = item.as_object_mut() else { continue };
            let prov = obj.get("provider").and_then(|p| p.as_str()).unwrap_or("").to_string();
            let prev = previous
                .as_ref()
                .and_then(|p| p.as_array())
                .and_then(|a| a.iter().find(|x| x.get("provider").and_then(|p| p.as_str()) == Some(&prov)));
            let changed = ["five_hour_percent_remaining", "weekly_percent_remaining"]
                .iter()
                .any(|k| obj.get(*k).filter(|v| !v.is_null()) != prev.and_then(|p| p.get(*k)).filter(|v| !v.is_null()));
            if changed {
                obj.insert("calibrated_at".into(), serde_json::Value::String(now.clone()));
            } else if let Some(cal) = prev.and_then(|p| p.get("calibrated_at")) {
                obj.insert("calibrated_at".into(), cal.clone());
            }
        }
        self.store.save_kv_json("provider_limits", &serde_json::Value::Array(arr))
    }

    /// Provider settings with real API keys (from the OS keychain when available).
    pub fn get_provider_settings(&self) -> ProviderSettings {
        let mut val = self
            .store
            .load_kv_json("provider_settings")
            .ok()
            .flatten()
            .unwrap_or_else(|| serde_json::to_value(ProviderSettings::default()).unwrap_or_default());
        if let (Some(kc), Some(obj)) = (self.keychain(), val.as_object_mut()) {
            let mut migrated = false;
            for field in crate::secrets::SECRET_FIELDS {
                let in_db = obj.get(field).and_then(|v| v.as_str()).unwrap_or("").to_string();
                if !in_db.is_empty() {
                    // Left over from before the keychain: move it there.
                    migrated |= kc.set(field, &in_db);
                } else if let Some(key) = kc.get(field) {
                    obj.insert(field.into(), serde_json::Value::String(key));
                }
            }
            if migrated && let Ok(cfg) = serde_json::from_value::<ProviderSettings>(val.clone()) {
                let _ = self.save_provider_settings(&cfg);
            }
        }
        serde_json::from_value(val).unwrap_or_default()
    }

    /// Saves settings; API keys go to the OS keychain and are blanked in the database.
    pub fn save_provider_settings(&self, cfg: &ProviderSettings) -> OxideResult<()> {
        let mut val = serde_json::to_value(cfg)?;
        if let (Some(kc), Some(obj)) = (self.keychain(), val.as_object_mut()) {
            for field in crate::secrets::SECRET_FIELDS {
                let key = obj.get(field).and_then(|v| v.as_str()).unwrap_or("").to_string();
                if key.is_empty() {
                    kc.delete(field);
                } else if kc.set(field, &key) {
                    obj.insert(field.into(), serde_json::Value::String(String::new()));
                }
            }
        }
        self.store.save_kv_json("provider_settings", &val)
    }

    /// The keychain, except for in-memory (test) stores or when `OXIDE_NO_KEYCHAIN` is set.
    fn keychain(&self) -> Option<crate::secrets::Keychain> {
        (self.store.is_persistent() && std::env::var_os("OXIDE_NO_KEYCHAIN").is_none())
            .then(|| crate::secrets::Keychain::for_home(&self.oxide_home))
    }

    pub async fn detect_ports(&self) -> Vec<DetectedPort> {
        let ports = scan_local_dev_ports().await;
        self.emit(OxideEvent::PortsDetected {
            ports: ports.clone(),
        });
        ports
    }

    /// Slash commands: global, project (`<repo>/.oxide/prompts`) and Claude Code commands.
    pub fn list_prompts(&self, repo: Option<&str>) -> Vec<crate::extensions::PromptCommand> {
        let user_home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        let claude = user_home.map(|h| h.join(".claude"));
        let repo = repo.filter(|r| !r.trim().is_empty()).map(std::path::Path::new);
        crate::extensions::load_prompts(&self.oxide_home, repo, claude.as_deref())
    }

    pub fn list_extensions(&self) -> ExtensionsCatalog {
        load_extensions(&self.oxide_home)
    }

    /* ---------- Assistants (links live on this machine only, never on the synced Session) ---------- */

    pub fn list_assistants(&self) -> Vec<oxide_protocol::ExternalAgentProfile> {
        crate::assistants::list_assistants(&self.oxide_home)
    }

    pub fn save_assistant(
        &self,
        a: &oxide_protocol::ExternalAgentProfile,
    ) -> OxideResult<oxide_protocol::ExternalAgentProfile> {
        crate::assistants::save_assistant(&self.oxide_home, a)
    }

    pub fn delete_assistant(&self, id: &str) -> OxideResult<()> {
        crate::assistants::delete_assistant(&self.oxide_home, id)
    }

    /// Chat id -> assistant id, for chats started from an assistant.
    pub fn chat_assistant_links(&self) -> std::collections::HashMap<String, String> {
        self.store
            .load_kv_json("chat_assistants")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    pub fn set_chat_assistant(&self, session_id: Uuid, assistant_id: Option<&str>) -> OxideResult<()> {
        let mut links = self.chat_assistant_links();
        match assistant_id.filter(|id| !id.is_empty()) {
            Some(id) => {
                if crate::assistants::find_assistant(&self.oxide_home, id).is_none() {
                    return Err(OxideError::InvalidInput(format!("unknown assistant: {id}")));
                }
                links.insert(session_id.to_string(), id.to_string());
            }
            None => {
                links.remove(&session_id.to_string());
            }
        }
        self.store.save_kv_json("chat_assistants", &serde_json::to_value(&links)?)
    }

    pub fn assistant_for(&self, session_id: Uuid) -> Option<oxide_protocol::ExternalAgentProfile> {
        let id = self.chat_assistant_links().remove(&session_id.to_string())?;
        crate::assistants::find_assistant(&self.oxide_home, &id)
    }

    fn assistant_rules(&self, session_id: Uuid) -> Option<String> {
        self.assistant_for(session_id)
            .map(|a| a.system_prompt)
            .filter(|p| !p.trim().is_empty())
    }

    /// Global emergency kill-switch for PC Control skill.
    pub async fn halt_pc_control(&self, reason: impl Into<String>) {
        self.pc.halt(reason);
    }

    pub async fn set_pc_control_armed(&self, armed: bool) -> bool {
        self.pc.set_armed(armed)
    }

    pub async fn is_pc_control_armed(&self) -> bool {
        self.pc.is_armed()
    }

    /// Run one prompt across 2–4 chosen drivers in parallel without mutating the timeline yet.
    pub async fn run_race(
        self: &Arc<Self>,
        session_id: Uuid,
        req: RaceRequest,
    ) -> OxideResult<RaceResponse> {
        let prompt_text = req.text.trim().to_string();
        if prompt_text.is_empty() {
            return Err(OxideError::InvalidInput("race prompt cannot be empty".into()));
        }
        if req.drivers.len() < 2 || req.drivers.len() > 4 {
            return Err(OxideError::InvalidInput(
                "race requires between 2 and 4 drivers".into(),
            ));
        }

        let (repo_path, autonomy, history) = {
            let sessions = self.sessions.read().await;
            let sess = sessions
                .get(&session_id)
                .ok_or(OxideError::SessionNotFound(session_id))?;
            let hist = sess
                .timeline
                .iter()
                .filter_map(|entry| match entry {
                    TimelineEntry::UserPrompt { text, .. } => Some(HistoryMessage {
                        role: "user".into(),
                        content: text.clone(),
                    }),
                    TimelineEntry::AssistantMessage { text, .. } => Some(HistoryMessage {
                        role: "assistant".into(),
                        content: text.clone(),
                    }),
                    _ => None,
                })
                .collect::<Vec<_>>();
            (sess.repo_path.clone(), sess.autonomy, hist)
        };

        let memory_entries = self.store.list_memory(Some(&repo_path)).unwrap_or_default();
        let memory_context: String = memory_entries
            .into_iter()
            .take(12)
            .map(|m| format!("{} = {}", m.key, m.value))
            .collect::<Vec<_>>()
            .join("\n");
        let provider_cfg = self.get_provider_settings();
        let quotas = if req.drivers.contains(&DriverKind::Auto) {
            Some(self.get_quotas().await)
        } else {
            None
        };

        let mut join_set = tokio::task::JoinSet::new();
        for (idx, raw_driver) in req.drivers.iter().enumerate() {
            let resolved_driver = if *raw_driver == DriverKind::Auto {
                quotas
                    .as_deref()
                    .and_then(|q| {
                        pick_auto_candidates(&provider_cfg.auto_fallback_order, q)
                            .into_iter()
                            .next()
                    })
                    .unwrap_or(DriverKind::ClaudeCli)
            } else {
                raw_driver.clone()
            };
            let requested_model = req
                .models
                .get(idx)
                .and_then(|m| m.as_deref())
                .filter(|m| !m.trim().is_empty() && *m != "default" && *m != "auto")
                .map(str::to_string);
            let effective_model = requested_model
                .clone()
                .unwrap_or_else(|| default_model_for(&resolved_driver));

            let cfg_clone = provider_cfg.clone();
            let prompt_clone = prompt_text.clone();
            let history_clone = history.clone();
            let repo_clone = repo_path.clone();
            let mem_clone = memory_context.clone();
            let rules_clone = self.assistant_rules(session_id);
            let browser = self.browser();
            let pc = self.pc();
            let mcp = self.mcp_access(session_id);

            join_set.spawn(async move {
                let started = std::time::Instant::now();
                let driver = build_driver(&resolved_driver, &cfg_clone, Some(&effective_model));
                let res = driver
                    .execute(
                        DriverRequest {
                            prompt: prompt_clone,
                            history: history_clone,
                            model: effective_model.clone(),
                            repo_path: repo_clone,
                            memory_context: mem_clone,
                            system_rules: rules_clone,
                            cli_session_id: None,
                            autonomy,
                            gate_checker: None,
                            browser: Some(browser),
                            pc: Some(pc),
                            mcp,
                            external_mcps: vec![],
                        },
                        None,
                        CancellationToken::new(),
                    )
                    .await;
                let duration_ms = started.elapsed().as_millis() as u64;
                let out = match res {
                    Ok(resp) => RaceCandidateResult {
                        driver: resolved_driver,
                        model: effective_model,
                        reply_text: resp.reply_text,
                        duration_ms,
                        input_tokens: resp.input_tokens,
                        output_tokens: resp.output_tokens,
                        estimated_usd: resp.estimated_usd,
                        error: None,
                    },
                    Err(e) => RaceCandidateResult {
                        driver: resolved_driver,
                        model: effective_model,
                        reply_text: String::new(),
                        duration_ms,
                        input_tokens: 0,
                        output_tokens: 0,
                        estimated_usd: 0.0,
                        error: Some(e.to_string()),
                    },
                };
                (idx, out)
            });
        }

        let mut indexed = Vec::with_capacity(req.drivers.len());
        while let Some(joined) = join_set.join_next().await {
            if let Ok(pair) = joined {
                indexed.push(pair);
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let results = indexed.into_iter().map(|(_, r)| r).collect();

        Ok(RaceResponse {
            race_id: Uuid::new_v4(),
            prompt: prompt_text,
            results,
        })
    }

    /// Commit a race outcome into the session timeline — either by picking one winning
    /// candidate or by asking a judge driver/model to merge the candidates.
    pub async fn resolve_race(
        self: &Arc<Self>,
        session_id: Uuid,
        req: RaceResolveRequest,
    ) -> OxideResult<Session> {
        if req.results.is_empty() {
            return Err(OxideError::InvalidInput(
                "race resolve requires at least one candidate result".into(),
            ));
        }
        let mode = req.mode.trim().to_lowercase();
        if mode != "pick" && mode != "merge" {
            return Err(OxideError::InvalidInput(
                "race resolve mode must be 'pick' or 'merge'".into(),
            ));
        }

        let (repo_path, autonomy, default_driver) = {
            let sessions = self.sessions.read().await;
            let sess = sessions
                .get(&session_id)
                .ok_or(OxideError::SessionNotFound(session_id))?;
            (sess.repo_path.clone(), sess.autonomy, sess.driver.clone())
        };

        let (final_text, final_driver, final_model, in_tok, out_tok, est_usd, tool_note) =
            if mode == "pick" {
                let idx = req.winner_index.unwrap_or(0);
                let winner = req.results.get(idx).ok_or_else(|| {
                    OxideError::InvalidInput(format!("invalid winner_index {idx}"))
                })?;
                if let Some(err) = &winner.error {
                    return Err(OxideError::InvalidInput(format!(
                        "cannot pick errored candidate: {err}"
                    )));
                }
                let peers: Vec<String> = req
                    .results
                    .iter()
                    .map(|r| r.driver.display_name().to_string())
                    .collect();
                (
                    winner.reply_text.clone(),
                    winner.driver.clone(),
                    winner.model.clone(),
                    winner.input_tokens,
                    winner.output_tokens,
                    winner.estimated_usd,
                    format!(
                        "Picked {} ({}) from race [{}]",
                        winner.driver.display_name(),
                        winner.model,
                        peers.join(" vs ")
                    ),
                )
            } else {
                let valid: Vec<&RaceCandidateResult> = req
                    .results
                    .iter()
                    .filter(|r| r.error.is_none() && !r.reply_text.trim().is_empty())
                    .collect();
                if valid.is_empty() {
                    return Err(OxideError::InvalidInput(
                        "no successful race candidates to merge".into(),
                    ));
                }
                let judge_driver = req.judge_driver.clone().unwrap_or_else(|| {
                    if default_driver == DriverKind::Auto {
                        valid[0].driver.clone()
                    } else {
                        default_driver
                    }
                });
                let judge_model = req
                    .judge_model
                    .as_deref()
                    .filter(|m| !m.trim().is_empty() && *m != "default" && *m != "auto")
                    .map(str::to_string)
                    .unwrap_or_else(|| default_model_for(&judge_driver));

                let mut judge_prompt = format!(
                    "You are acting as a council judge. Synthesize the best, most accurate unified answer to the user's prompt by combining the strongest insights from the candidate responses below and resolving any disagreements.\n\n## User Prompt\n{}\n",
                    req.prompt
                );
                for (i, cand) in valid.iter().enumerate() {
                    judge_prompt.push_str(&format!(
                        "\n## Candidate {} — {} ({})\n{}\n",
                        i + 1,
                        cand.driver.display_name(),
                        cand.model,
                        cand.reply_text
                    ));
                }

                let provider_cfg = self.get_provider_settings();
                let driver = build_driver(&judge_driver, &provider_cfg, Some(&judge_model));
                let resp = driver
                    .execute(
                        DriverRequest {
                            prompt: judge_prompt,
                            history: vec![],
                            model: judge_model.clone(),
                            repo_path: repo_path.clone(),
                            memory_context: String::new(),
                            system_rules: None,
                            cli_session_id: None,
                            autonomy,
                            gate_checker: None,
                            browser: Some(self.browser()),
                            pc: Some(self.pc()),
                            mcp: self.mcp_access(session_id),
                            external_mcps: vec![],
                        },
                        None,
                        CancellationToken::new(),
                    )
                    .await?;
                let peers: Vec<String> = valid
                    .iter()
                    .map(|r| r.driver.display_name().to_string())
                    .collect();
                (
                    resp.reply_text,
                    judge_driver.clone(),
                    judge_model.clone(),
                    resp.input_tokens,
                    resp.output_tokens,
                    resp.estimated_usd,
                    format!(
                        "Merged {} answers [{}] using judge {} ({})",
                        valid.len(),
                        peers.join(", "),
                        judge_driver.display_name(),
                        judge_model
                    ),
                )
            };

        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;

        let turn = sess
            .timeline
            .iter()
            .filter(|e| matches!(e, TimelineEntry::UserPrompt { .. }))
            .count() as u32
            + 1;

        sess.timeline.push(TimelineEntry::UserPrompt {
            id: Uuid::new_v4(),
            turn,
            text: req.prompt.clone(),
            attachments: vec![],
            created_at: Utc::now(),
            origin: None,
        });
        sess.timeline.push(TimelineEntry::ToolCall {
            id: Uuid::new_v4(),
            tool_name: if mode == "pick" {
                "race_winner".into()
            } else {
                "council_merge".into()
            },
            detail: tool_note,
            output: String::new(),
            duration_ms: 0,
            ok: true,
            created_at: Utc::now(),
        });
        sess.timeline.push(TimelineEntry::AssistantMessage {
            id: Uuid::new_v4(),
            turn,
            text: final_text,
            checkpoint_id: None,
            created_at: Utc::now(),
            driver: Some(final_driver.clone()),
            model: Some(final_model.clone()),
            origin: None,
        });

        sess.driver = final_driver;
        sess.model = final_model;
        sess.cli_session_id = None;
        sess.status = SessionStatus::ReadyToReview;
        sess.usage.input_tokens += in_tok;
        sess.usage.output_tokens += out_tok;
        sess.usage.estimated_usd += est_usd;
        sess.updated_at = Utc::now();

        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Planner -> Workers orchestration:
    /// 1. Planner decomposes `req.goal` into 2-4 independent tasks.
    /// 2. Each task runs in parallel on `req.worker_driver` inside its own `git worktree add`
    ///    (when `repo_path` is a git repository with a HEAD commit).
    /// 3. Worker changes are merged back into the repo and a combined diff is returned for review.
    pub async fn run_planner_workers(
        self: &Arc<Self>,
        session_id: Uuid,
        req: PlanRunRequest,
    ) -> OxideResult<PlanRunResponse> {
        let goal = req.goal.trim().to_string();
        if goal.is_empty() {
            return Err(OxideError::InvalidInput("plan goal cannot be empty".into()));
        }
        let max_workers = req.max_workers.unwrap_or(3).clamp(1, 4);

        let (repo_path, autonomy, session_driver) = {
            let sessions = self.sessions.read().await;
            let sess = sessions
                .get(&session_id)
                .ok_or(OxideError::SessionNotFound(session_id))?;
            (sess.repo_path.clone(), sess.autonomy, sess.driver.clone())
        };

        let provider_cfg = self.get_provider_settings();
        let planner_driver = req.planner_driver.clone().unwrap_or_else(|| {
            if session_driver == DriverKind::Auto {
                DriverKind::ClaudeCli
            } else {
                session_driver
            }
        });
        let planner_model = default_model_for(&planner_driver);
        let worker_driver = if req.worker_driver == DriverKind::Auto {
            let quotas = self.get_quotas().await;
            pick_auto_candidates(&provider_cfg.auto_fallback_order, &quotas)
                .into_iter()
                .next()
                .unwrap_or(DriverKind::GroqApi)
        } else {
            req.worker_driver.clone()
        };
        let worker_model = req
            .worker_model
            .as_deref()
            .filter(|m| !m.trim().is_empty() && *m != "default" && *m != "auto")
            .map(str::to_string)
            .unwrap_or_else(|| default_model_for(&worker_driver));

        // 1) Planner produces a numbered task list.
        let plan_prompt = format!(
            "Break the following software engineering goal into {max_workers} concise, independent subtasks that can be executed in parallel in separate git worktrees. Reply ONLY with a numbered list (1. ..., 2. ..., etc.), one task per line.\n\nGoal: {goal}"
        );
        let planner = build_driver(&planner_driver, &provider_cfg, Some(&planner_model));
        let plan_resp = planner
            .execute(
                DriverRequest {
                    prompt: plan_prompt,
                    history: vec![],
                    model: planner_model.clone(),
                    repo_path: repo_path.clone(),
                    memory_context: String::new(),
                    system_rules: None,
                    cli_session_id: None,
                    autonomy,
                    gate_checker: None,
                    browser: Some(self.browser()),
                    pc: Some(self.pc()),
                    mcp: self.mcp_access(session_id),
                    external_mcps: vec![],
                },
                None,
                CancellationToken::new(),
            )
            .await?;

        let planned_titles = parse_plan_steps(&plan_resp.reply_text, &goal, max_workers);
        let plan_id = Uuid::new_v4();
        let plan_short = &plan_id.to_string()[..6];

        // Update session task strip so the user sees the live plan.
        {
            let mut sessions = self.sessions.write().await;
            if let Some(sess) = sessions.get_mut(&session_id) {
                sess.tasks = planned_titles
                    .iter()
                    .enumerate()
                    .map(|(i, title)| TaskStep {
                        id: format!("plan-{}", i + 1),
                        title: title.clone(),
                        status: TaskStatus::InProgress,
                    })
                    .collect();
                sess.status = SessionStatus::Running;
                sess.thinking_text = Some(format!(
                    "Running {} workers on {}…",
                    planned_titles.len(),
                    worker_driver.display_name()
                ));
                let tasks_clone = sess.tasks.clone();
                let updated = sess.clone();
                drop(sessions);
                self.emit(OxideEvent::TasksUpdated {
                    session_id,
                    tasks: tasks_clone,
                });
                self.emit(OxideEvent::SessionUpdated { session: updated });
            }
        }

        // 2) Run workers in parallel, each in its own real git worktree when repo_path is a git repo.
        let repo_dir = PathBuf::from(&repo_path);
        let can_worktree = crate::worktree::is_git_repo(&repo_dir).await
            && crate::worktree::current_head_short(&repo_dir).await.is_some();
        let wt_root = self.oxide_home.join("worktrees").join(format!("plan-{plan_short}"));

        let mut join_set = tokio::task::JoinSet::new();
        for (idx, title) in planned_titles.iter().enumerate() {
            let task_id = format!("task-{}", idx + 1);
            let branch = format!("wt/plan-{plan_short}-{}", idx + 1);
            let wt_path = if can_worktree {
                create_worktree(&repo_dir, &wt_root, &branch).await.ok()
            } else {
                None
            };
            let run_dir = wt_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| repo_path.clone());

            let cfg_clone = provider_cfg.clone();
            let wd = worker_driver.clone();
            let wm = worker_model.clone();
            let goal_clone = goal.clone();
            let title_clone = title.clone();
            let browser = self.browser();
            let pc = self.pc();
            let mcp = self.mcp_access(session_id);

            join_set.spawn(async move {
                let worker = build_driver(&wd, &cfg_clone, Some(&wm));
                let prompt = format!(
                    "You are a parallel worker executing one subtask of a larger plan.\nOverall goal: {goal_clone}\nYour subtask: {title_clone}\nWork only on your subtask in this isolated worktree and summarize what you changed."
                );
                let res = worker
                    .execute(
                        DriverRequest {
                            prompt,
                            history: vec![],
                            model: wm.clone(),
                            repo_path: run_dir.clone(),
                            memory_context: String::new(),
                            system_rules: None,
                            cli_session_id: None,
                            autonomy,
                            gate_checker: None,
                            browser: Some(browser),
                            pc: Some(pc),
                            mcp,
                            external_mcps: vec![],
                        },
                        None,
                        CancellationToken::new(),
                    )
                    .await;
                let diff = if let Some(wt) = &wt_path {
                    diff_worktree(wt).await.unwrap_or_default()
                } else {
                    String::new()
                };
                let (summary, error) = match res {
                    Ok(r) => (r.reply_text, None),
                    Err(e) => (String::new(), Some(e.to_string())),
                };
                (
                    idx,
                    WorkerTaskReport {
                        task_id,
                        title: title_clone,
                        branch,
                        worktree_path: wt_path.map(|p| p.display().to_string()),
                        driver: wd,
                        model: wm,
                        summary,
                        diff,
                        merged: false,
                        error,
                    },
                )
            });
        }

        let mut indexed = Vec::with_capacity(planned_titles.len());
        while let Some(joined) = join_set.join_next().await {
            if let Ok(pair) = joined {
                indexed.push(pair);
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let mut reports: Vec<WorkerTaskReport> = indexed.into_iter().map(|(_, r)| r).collect();

        // 3) Merge each worker's worktree branch back sequentially and assemble combined diff.
        let mut combined_diff = String::new();
        for rep in &mut reports {
            if let Some(wt_str) = rep.worktree_path.clone() {
                let wt_dir = PathBuf::from(&wt_str);
                if rep.error.is_none() {
                    match merge_worktree_branch(
                        &repo_dir,
                        &wt_dir,
                        &rep.branch,
                        &format!("oxide worker {}: {}", rep.task_id, rep.title),
                    )
                    .await
                    {
                        Ok((merged, mdiff)) => {
                            rep.merged = merged;
                            if !mdiff.is_empty() {
                                if !combined_diff.is_empty() {
                                    combined_diff.push('\n');
                                }
                                combined_diff.push_str(&mdiff);
                                rep.diff = mdiff;
                            }
                        }
                        Err(e) => {
                            rep.error = Some(e.to_string());
                        }
                    }
                }
                let _ = remove_worktree(&repo_dir, &wt_dir, Some(&rep.branch)).await;
            }
        }

        // 4) Record plan + worker summaries in the session timeline.
        let mut md = format!(
            "### Planner → Workers Report\n**Goal:** {goal}\n**Planner:** {} · **Workers:** {} ({})\n\n",
            planner_driver.display_name(),
            worker_driver.display_name(),
            worker_model
        );
        for rep in &reports {
            let status = if let Some(err) = &rep.error {
                format!("FAILED: {err}")
            } else if rep.merged {
                "MERGED".into()
            } else {
                "DONE (no file edits)".into()
            };
            md.push_str(&format!(
                "- **{}** (`{}`) — *{}*\n  {}\n",
                rep.title,
                rep.branch,
                status,
                rep.summary.lines().next().unwrap_or("")
            ));
        }

        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        let turn = sess
            .timeline
            .iter()
            .filter(|e| matches!(e, TimelineEntry::UserPrompt { .. }))
            .count() as u32
            + 1;
        sess.timeline.push(TimelineEntry::UserPrompt {
            id: Uuid::new_v4(),
            turn,
            text: format!("[PLAN] {goal}"),
            attachments: vec![],
            created_at: Utc::now(),
            origin: None,
        });
        sess.timeline.push(TimelineEntry::ToolCall {
            id: Uuid::new_v4(),
            tool_name: "planner_workers".into(),
            detail: format!(
                "Ran {} worker(s) on {} ({} merged)",
                reports.len(),
                worker_driver.display_name(),
                reports.iter().filter(|r| r.merged).count()
            ),
            output: combined_diff.chars().take(4000).collect(),
            duration_ms: 0,
            ok: reports.iter().all(|r| r.error.is_none()),
            created_at: Utc::now(),
        });
        sess.timeline.push(TimelineEntry::AssistantMessage {
            id: Uuid::new_v4(),
            turn,
            text: md,
            checkpoint_id: None,
            created_at: Utc::now(),
            driver: Some(planner_driver),
            model: Some(planner_model),
            origin: None,
        });
        for step in &mut sess.tasks {
            step.status = TaskStatus::Done;
        }
        sess.thinking_text = None;
        sess.status = SessionStatus::ReadyToReview;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated { session: updated });

        Ok(PlanRunResponse {
            plan_id,
            goal,
            tasks: reports,
            combined_diff,
        })
    }
}

/// Evaluates simple human-friendly & 5-field cron schedules:
/// - `"every <N>m"` / `"every <N>h"`
/// - `"daily HH:MM"` / `"HH:MM"`
/// - `"M H * * *"` (standard 5-field cron, minute and hour)
///
/// Clock times are read in `tz` (an IANA name such as `America/Vancouver`), so a task fires at
/// the hour it was written for on whichever machine runs it. No zone, or an unknown one, means
/// this machine's local time.
pub fn is_schedule_due(
    schedule: &str,
    tz: Option<&str>,
    last_run: Option<chrono::DateTime<Utc>>,
    now: chrono::DateTime<Utc>,
) -> bool {
    let s = schedule.trim().to_lowercase();
    if let Some(rest) = s.strip_prefix("every ") {
        let rest = rest.trim();
        let secs = if let Some(m) = rest.strip_suffix('m') {
            m.trim().parse::<i64>().ok().map(|v| v.max(1) * 60)
        } else if let Some(h) = rest.strip_suffix('h') {
            h.trim().parse::<i64>().ok().map(|v| v.max(1) * 3600)
        } else {
            None
        };
        if let Some(interval) = secs {
            return match last_run {
                None => true,
                Some(prev) => (now - prev).num_seconds() >= interval,
            };
        }
        return false;
    }

    let zone = tz.and_then(|z| z.parse::<chrono_tz::Tz>().ok());
    let wall = |t: chrono::DateTime<Utc>| -> chrono::NaiveDateTime {
        match zone {
            Some(z) => t.with_timezone(&z).naive_local(),
            None => t.with_timezone(&chrono::Local).naive_local(),
        }
    };
    let local_now = wall(now);
    if let Some(prev) = last_run.map(wall)
        && prev.format("%Y-%m-%d %H:%M").to_string() == local_now.format("%Y-%m-%d %H:%M").to_string()
    {
        return false;
    }

    use chrono::Timelike;
    // "daily HH:MM" or "HH:MM"
    let hhmm = s.strip_prefix("daily ").unwrap_or(&s).trim();
    if let Some((h_str, m_str)) = hhmm.split_once(':')
        && let (Ok(h), Ok(m)) = (h_str.trim().parse::<u32>(), m_str.trim().parse::<u32>())
    {
        return local_now.hour() == h && local_now.minute() == m;
    }

    // Standard 5-field cron: "M H * * *" (supports `*`, `*/N`, or exact integer for M and H)
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() == 5 {
        let matches_field = |expr: &str, val: u32| -> bool {
            if expr == "*" {
                return true;
            }
            if let Some(step) = expr.strip_prefix("*/") {
                return step.parse::<u32>().ok().is_some_and(|n| n > 0 && val.is_multiple_of(n));
            }
            expr.parse::<u32>().ok() == Some(val)
        };
        return matches_field(parts[0], local_now.minute()) && matches_field(parts[1], local_now.hour());
    }
    false
}

/// This machine's IANA time zone name, e.g. `America/Vancouver`.
pub fn local_tz_name() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

#[cfg(all(windows, not(test)))]
fn send_windows_toast(title: &str, body: &str) {
    let esc = |s: &str| s.replace('\'', "''").replace(['\r', '\n'], " ");
    let t = esc(title);
    let b = esc(body);
    let ps = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
         $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
         $nodes = $xml.GetElementsByTagName('text'); \
         $nodes.Item(0).AppendChild($xml.CreateTextNode('{t}')) | Out-Null; \
         $nodes.Item(1).AppendChild($xml.CreateTextNode('{b}')) | Out-Null; \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('OXIDE').Show($toast)"
    );
    let _ = std::process::Command::new("powershell.exe").quiet()
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .spawn();
}

/// Extracts up to `max_tasks` numbered or bulleted subtasks from a planner reply,
/// falling back to 2 sensible subtasks if the planner returned free-form prose.
fn parse_plan_steps(reply: &str, goal: &str, max_tasks: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in reply.lines() {
        let t = line.trim();
        let stripped = if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            Some(rest.trim())
        } else {
            let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits > 0 {
                let after = &t[digits..];
                after
                    .strip_prefix(". ")
                    .or_else(|| after.strip_prefix(") "))
                    .map(str::trim)
            } else {
                None
            }
        };
        if let Some(item) = stripped.filter(|s| s.len() >= 4) {
            out.push(item.to_string());
            if out.len() >= max_tasks {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push(format!("Implement core changes for: {goal}"));
        if max_tasks >= 2 {
            out.push(format!("Add verification & tests for: {goal}"));
        }
    }
    out
}

fn build_driver(
    kind: &DriverKind,
    cfg: &ProviderSettings,
    session_model: Option<&str>,
) -> Box<dyn AgentDriver> {
    let pick_cli_model = |fallback: &str| -> Option<String> {
        let m = session_model
            .filter(|s| !s.trim().is_empty() && *s != "default")
            .unwrap_or(fallback)
            .trim();
        (!m.is_empty() && m != "default").then(|| m.to_string())
    };
    match kind {
        DriverKind::ClaudeCli => Box::new(CliAgentDriver::new(
            DriverKind::ClaudeCli,
            pick_cli_model(&cfg.claude_model),
            vec![],
        )),
        DriverKind::CodexCli => Box::new(CliAgentDriver::new(
            DriverKind::CodexCli,
            pick_cli_model(&cfg.codex_model).or_else(|| {
                crate::usage::user_home().and_then(|h| crate::drivers::codex_last_working_model(&h))
            }),
            vec![],
        )),
        DriverKind::GeminiCli => {
            let mut env = Vec::new();
            if !cfg.gemini_api_key.trim().is_empty() {
                env.push(("GEMINI_API_KEY".into(), cfg.gemini_api_key.clone()));
            }
            Box::new(CliAgentDriver::new(
                DriverKind::GeminiCli,
                pick_cli_model(&cfg.gemini_model),
                env,
            ))
        }
        DriverKind::AntigravityCli => Box::new(CliAgentDriver::new(
            DriverKind::AntigravityCli,
            pick_cli_model(""),
            vec![],
        )),
        DriverKind::OpenCodeCli => Box::new(CliAgentDriver::new(
            DriverKind::OpenCodeCli,
            None,
            vec![],
        )),
        DriverKind::GroqApi => Box::new(OpenAiCompatDriver::groq(Some(cfg.groq_api_key.clone()))),
        DriverKind::LocalServer => {
            let url = if !cfg.local_base_url.trim().is_empty() {
                cfg.local_base_url.clone()
            } else {
                std::env::var("OXIDE_LOCAL_URL")
                    .unwrap_or_else(|_| "http://127.0.0.1:8000/v1".into())
            };
            Box::new(OpenAiCompatDriver::local_server(url))
        }
        DriverKind::OpenAiCompatible => {
            let url = if !cfg.openai_base_url.trim().is_empty() {
                cfg.openai_base_url.clone()
            } else {
                std::env::var("OXIDE_OPENAI_BASE_URL")
                    .unwrap_or_else(|_| "https://api.openai.com/v1".into())
            };
            Box::new(OpenAiCompatDriver::custom(
                url,
                Some(cfg.openai_api_key.clone()),
                Some("OPENAI_API_KEY".into()),
            ))
        }
        DriverKind::Auto | DriverKind::Mock => Box::new(MockAgentDriver::default()),
    }
}

fn entry_id(e: &TimelineEntry) -> Option<Uuid> {
    match e {
        TimelineEntry::UserPrompt { id, .. }
        | TimelineEntry::Thinking { id, .. }
        | TimelineEntry::ToolCall { id, .. }
        | TimelineEntry::AssistantMessage { id, .. } => Some(*id),
        TimelineEntry::Gate { request } => Some(request.gate_id),
    }
}

fn default_model_for(kind: &DriverKind) -> String {
    match kind {
        DriverKind::Auto => "auto".into(),
        DriverKind::ClaudeCli => "sonnet".into(),
        DriverKind::CodexCli => discover_codex_models()
            .into_iter()
            .next()
            .unwrap_or_else(|| "default".into()),
        DriverKind::GeminiCli => "gemini-2.5-pro".into(),
        DriverKind::AntigravityCli => "default".into(),
        DriverKind::OpenCodeCli => "opencode-default".into(),
        DriverKind::GroqApi => "llama-3.3-70b-versatile".into(),
        DriverKind::OpenAiCompatible => "gpt-4.1".into(),
        DriverKind::LocalServer => "qwen2.5-coder-32b".into(),
        DriverKind::Mock => "oxide-sim-v1".into(),
    }
}

/// The folder a turn runs in. A chat that has no folder on this machine yet (it only ever ran
/// on the other one) runs in the user's home folder.
fn effective_workdir(path: &str) -> String {
    if !path.trim().is_empty() && std::path::Path::new(path).is_dir() {
        return path.to_string();
    }
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".into())
}

/// A fresh marker for "this chat's history was rewritten just now".
fn new_epoch() -> HistoryEpoch {
    HistoryEpoch { id: Uuid::new_v4(), at: Utc::now() }
}

fn sanitize_branch(name: &str) -> String {
    let cleaned: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "task".into()
    } else {
        trimmed.chars().take(28).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn role_defaults_to_pc_and_can_be_set() {
        let engine = OxideEngine::new(OxideStore::open_in_memory().expect("store"), None).expect("engine");
        assert_eq!(engine.role(), MachineRole::Pc);
        engine.set_role(MachineRole::Server);
        assert_eq!(engine.role(), MachineRole::Server);
    }

    #[test]
    fn workdir_falls_back_to_home_when_chat_has_no_folder_here() {
        let tmp = std::env::temp_dir();
        assert_eq!(effective_workdir(&tmp.display().to_string()), tmp.display().to_string());
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).expect("home");
        assert_eq!(effective_workdir(""), home);
        assert_eq!(effective_workdir("Z:/no/such/folder-oxide"), home);
    }

    #[tokio::test]
    async fn secrets_and_settings_round_trip_without_keychain() {
        let (engine, _) = sync_engine(MachineRole::Pc);
        assert_eq!(engine.secret_get("peer_token"), None);
        engine.secret_set("peer_token", "oxd_abc").expect("set");
        assert_eq!(engine.secret_get("peer_token").as_deref(), Some("oxd_abc"));
        engine.secret_delete("peer_token");
        assert_eq!(engine.secret_get("peer_token"), None);
        engine.kv_set("peer_link", &serde_json::json!({ "url": "x" })).expect("kv");
        assert_eq!(engine.kv_get("peer_link").map(|v| v["url"].clone()), Some(serde_json::json!("x")));
    }

    #[tokio::test]
    async fn pin_homes_marks_legacy_chats_without_touching_updated_at() {
        let (engine, root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&engine, &root).await;
        engine.sessions.write().await.get_mut(&s.id).expect("chat").home = None;
        let before = engine.get_session(s.id).await.expect("chat").updated_at;
        engine.pin_homes().await;
        let after = engine.get_session(s.id).await.expect("chat");
        assert_eq!(after.home, Some(ChatHome::Pc));
        assert_eq!(after.updated_at, before);
    }

    /// An engine whose OXIDE home is a fresh temp folder (never the real `~/.oxide`).
    fn sync_engine(role: MachineRole) -> (Arc<OxideEngine>, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("oxide-sync-{}", Uuid::new_v4()));
        let home = root.join(".oxide");
        std::fs::create_dir_all(&home).expect("home");
        let engine = OxideEngine::new(OxideStore::open_in_memory().expect("store"), Some(home)).expect("engine");
        engine.set_role(role);
        (engine, root)
    }

    async fn mock_chat(engine: &Arc<OxideEngine>, repo: &std::path::Path) -> Session {
        engine
            .create_session(CreateSessionRequest {
                name: Some("sync chat".into()),
                repo_path: repo.display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(AutonomyMode::Ask),
                isolate_worktree: Some(false),
            })
            .await
            .expect("create")
    }

    #[tokio::test]
    async fn store_change_feed_reports_saves_and_deletes() {
        let (engine, root) = sync_engine(MachineRole::Pc);
        let mut changes = engine.store_changes();
        let s = mock_chat(&engine, &root).await;
        assert!(matches!(changes.recv().await, Ok(crate::storage::StoreChange::Saved(id)) if id == s.id));
        engine.delete_session(s.id).await.expect("delete");
        loop {
            match changes.recv().await.expect("change") {
                crate::storage::StoreChange::Deleted(id) => {
                    assert_eq!(id, s.id);
                    break;
                }
                crate::storage::StoreChange::Saved(_) => {}
            }
        }
    }

    #[tokio::test]
    async fn delete_records_tombstone_and_blocks_older_resync() {
        let (engine, root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&engine, &root).await;
        engine.delete_session(s.id).await.expect("delete");
        assert!(engine.tombstones().expect("tombstones").iter().any(|(id, _)| *id == s.id));
        assert!(engine.apply_synced(s.clone()).await.expect("apply").is_none());
        assert!(engine.get_session(s.id).await.is_err());
    }

    #[tokio::test]
    async fn apply_tombstone_deletes_and_emits() {
        let (engine, root) = sync_engine(MachineRole::Server);
        let s = mock_chat(&engine, &root).await;
        let mut events = engine.subscribe();
        engine.sessions.write().await.get_mut(&s.id).expect("chat").updated_at = Utc::now() - chrono::Duration::hours(1);
        let deleted_at = Utc::now() - chrono::Duration::minutes(30);
        engine.apply_tombstone(s.id, deleted_at).await.expect("tombstone");
        assert!(engine.get_session(s.id).await.is_err());
        let recorded = engine.tombstones().expect("tombstones").into_iter().find(|(id, _)| *id == s.id).map(|(_, at)| at);
        assert_eq!(recorded.map(|t| t.timestamp_millis()), Some(deleted_at.timestamp_millis()), "keeps the other machine's deletion time");
        assert!(matches!(events.recv().await, Ok(OxideEvent::SessionDeleted { session_id }) if session_id == s.id));
    }

    #[tokio::test]
    async fn apply_synced_merges_and_clears_cli_session_on_foreign_entries() {
        let (engine, root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&engine, &root).await;
        {
            let mut map = engine.sessions.write().await;
            map.get_mut(&s.id).expect("chat").cli_session_id = Some("cli-123".into());
        }
        let mut remote = engine.get_session(s.id).await.expect("chat");
        remote.timeline.push(TimelineEntry::UserPrompt {
            id: Uuid::new_v4(),
            turn: 1,
            text: "from the phone".into(),
            attachments: vec![],
            created_at: Utc::now(),
            origin: Some(ChatHome::Server),
        });
        let merged = engine.apply_synced(remote).await.expect("apply").expect("changed");
        assert_eq!(merged.timeline.len(), 1);
        assert_eq!(merged.cli_session_id, None, "the CLI session missed the server's turn");
        assert_eq!(engine.get_session(s.id).await.expect("chat").timeline.len(), 1);
    }

    #[tokio::test]
    async fn apply_synced_inserts_unknown_chat() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let (server, _) = sync_engine(MachineRole::Server);
        let s = mock_chat(&pc, &root).await;
        let mut from_pc = s.clone();
        from_pc.home = Some(ChatHome::Pc);
        server.apply_synced(from_pc).await.expect("apply").expect("new");
        let got = server.get_session(s.id).await.expect("synced");
        assert_eq!(server.home_of(&got), ChatHome::Pc);
        assert!(!server.is_local_home(&got));
    }

    #[tokio::test]
    async fn move_home_swaps_locations_and_clears_cli_session() {
        let (engine, root) = sync_engine(MachineRole::Server);
        let s = mock_chat(&engine, &root).await;
        let pc_repo = "C:\\code\\proj".to_string();
        {
            let mut map = engine.sessions.write().await;
            let sess = map.get_mut(&s.id).expect("chat");
            sess.home = Some(ChatHome::Pc);
            sess.repo_path = pc_repo.clone();
            sess.cli_session_id = Some("pc-cli".into());
        }
        let moved = engine.move_home(s.id, ChatHome::Server).await.expect("to server");
        assert_eq!(moved.home, Some(ChatHome::Server));
        assert!(moved.repo_path.starts_with(&root.join("work").display().to_string()), "{}", moved.repo_path);
        assert!(std::path::Path::new(&moved.repo_path).is_dir());
        assert_eq!(moved.cli_session_id, None);
        assert_eq!(moved.parked_location.as_ref().map(|l| l.repo_path.clone()), Some(pc_repo.clone()));
        let back = engine.move_home(s.id, ChatHome::Pc).await.expect("to pc");
        assert_eq!(back.repo_path, pc_repo);
        assert_eq!(back.home, Some(ChatHome::Pc));
        assert_eq!(back.parked_location.as_ref().map(|l| l.repo_path.clone()), Some(moved.repo_path.clone()));
    }

    fn task(name: &str, schedule: &str, repo: &str) -> ScheduledAgent {
        ScheduledAgent {
            id: Uuid::new_v4(),
            name: name.into(),
            schedule: schedule.into(),
            prompt: "do it".into(),
            repo_path: repo.into(),
            driver: DriverKind::Mock,
            enabled: true,
            last_run_at: None,
            last_summary: None,
            home: None,
            tz: None,
            updated_at: None,
            running: false,
            parked_repo_path: None,
            deleted_at: None,
        }
    }

    fn stored(engine: &OxideEngine, id: Uuid) -> ScheduledAgent {
        engine.schedules_for_sync().into_iter().find(|s| s.id == id).expect("task")
    }

    #[test]
    fn new_task_defaults_to_the_server_and_stamps_zone() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let mut t = task("a", "daily 09:00", &root.display().to_string());
        t.tz = Some("America/Vancouver".into());
        let saved = pc.upsert_schedule(t).expect("save");
        assert_eq!(saved.home, Some(ChatHome::Server));
        assert_eq!(saved.tz.as_deref(), Some("America/Vancouver"));
        assert!(saved.updated_at.is_some());
        let plain = pc.upsert_schedule(task("b", "daily 09:00", "/x")).expect("save");
        assert_eq!(plain.tz, local_tz_name(), "no zone sent: this machine's");
    }

    #[test]
    fn editing_without_new_timing_keeps_the_zone() {
        let (pc, _) = sync_engine(MachineRole::Pc);
        let mut t = task("a", "daily 09:00", "/x");
        t.tz = Some("America/Vancouver".into());
        let mut saved = pc.upsert_schedule(t).expect("save");
        saved.enabled = false;
        saved.tz = Some("Europe/Berlin".into());
        assert_eq!(pc.upsert_schedule(saved.clone()).expect("edit").tz.as_deref(), Some("America/Vancouver"));
        saved.schedule = "daily 10:00".into();
        assert_eq!(pc.upsert_schedule(saved).expect("retime").tz.as_deref(), Some("Europe/Berlin"));
    }

    #[test]
    fn pinning_old_tasks_gives_this_machine_and_zone() {
        let (pc, _) = sync_engine(MachineRole::Pc);
        let old = task("old", "daily 09:00", "/x");
        pc.save_schedules(std::slice::from_ref(&old)).expect("seed");
        pc.pin_schedule_homes();
        let got = stored(&pc, old.id);
        assert_eq!(got.home, Some(ChatHome::Pc));
        assert_eq!(got.tz, local_tz_name());
        assert_eq!(got.updated_at, None, "pinning is not an edit");
    }

    #[test]
    fn deleted_task_stays_deleted_after_older_copy_arrives() {
        let (pc, _) = sync_engine(MachineRole::Pc);
        let saved = pc.upsert_schedule(task("a", "every 5m", "/x")).expect("save");
        std::thread::sleep(std::time::Duration::from_millis(5));
        pc.delete_schedule(saved.id).expect("delete");
        pc.merge_schedules(vec![saved], |_| true);
        assert!(pc.list_schedules().is_empty());
        assert!(stored(&pc, pc.schedules_for_sync()[0].id).deleted_at.is_some());
    }

    #[test]
    fn newer_copy_wins_both_ways() {
        let (pc, _) = sync_engine(MachineRole::Pc);
        let (server, _) = sync_engine(MachineRole::Server);
        let saved = pc.upsert_schedule(task("a", "every 5m", "/x")).expect("save");
        assert!(server.merge_schedules(pc.schedules_for_sync(), |_| true));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut edit = stored(&server, saved.id);
        edit.name = "renamed".into();
        server.upsert_schedule(edit).expect("edit");
        assert!(pc.merge_schedules(server.schedules_for_sync(), |_| true));
        assert_eq!(stored(&pc, saved.id).name, "renamed");
        assert!(!server.merge_schedules(pc.schedules_for_sync(), |_| true), "already equal");
        assert!(!pc.merge_schedules(server.schedules_for_sync(), |_| true));
    }

    #[test]
    fn move_parks_and_restores_the_folder() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", "C:\\proj");
        t.home = Some(ChatHome::Pc);
        let saved = server.upsert_schedule(t).expect("save");
        let moved = server.move_schedule(saved.id, ChatHome::Server, |_| true).expect("to server");
        assert_eq!(moved.home, Some(ChatHome::Server));
        assert_eq!(moved.repo_path, "");
        assert_eq!(moved.parked_repo_path.as_deref(), Some("C:\\proj"));
        let back = server.move_schedule(saved.id, ChatHome::Pc, |_| true).expect("to pc");
        assert_eq!(back.repo_path, "C:\\proj");
        assert_eq!(back.parked_repo_path, None, "nothing of the server's to park");
    }

    #[test]
    fn move_refused_while_running() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", "/x");
        t.home = Some(ChatHome::Server);
        t.running = true;
        server.save_schedules(std::slice::from_ref(&t)).expect("seed");
        let err = server.move_schedule(t.id, ChatHome::Pc, |_| true).expect_err("busy");
        assert!(err.to_string().contains("this task is running"), "{err}");
    }

    #[test]
    fn stale_run_mark_of_this_machine_is_cleared_at_start() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut mine = task("mine", "every 5m", "/x");
        mine.home = Some(ChatHome::Server);
        mine.running = true;
        let mut theirs = task("theirs", "every 5m", "/x");
        theirs.home = Some(ChatHome::Pc);
        theirs.running = true;
        server.save_schedules(&[mine.clone(), theirs.clone()]).expect("seed");
        server.clear_stale_runs();
        assert!(!stored(&server, mine.id).running);
        assert!(stored(&server, theirs.id).running, "the PC's run is the PC's to end");
    }

    #[test]
    fn merge_keeps_local_folder_when_incoming_one_is_refused() {
        let (server, _) = sync_engine(MachineRole::Server);
        let saved = server.upsert_schedule(task("a", "every 5m", "/ok/proj")).expect("save");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut theirs = saved.clone();
        theirs.name = "renamed".into();
        theirs.repo_path = "/etc".into();
        theirs.updated_at = Some(Utc::now());
        assert!(server.merge_schedules(vec![theirs], |p| p.starts_with("/ok")));
        let got = stored(&server, saved.id);
        assert_eq!(got.name, "renamed");
        assert_eq!(got.repo_path, "/ok/proj");
    }

    #[tokio::test]
    async fn tasks_from_before_sync_still_run_without_a_server() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let old = task("old job", "every 1m", &root.display().to_string());
        pc.save_schedules(std::slice::from_ref(&old)).expect("seed");
        pc.tick_schedules().await;
        let mut ran = false;
        for _ in 0..50 {
            ran = pc.list_sessions().await.iter().any(|s| s.name == "[SCHED] old job");
            if ran {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(ran, "an unpinned task belongs to this machine");
    }

    fn newer(mut t: ScheduledAgent) -> ScheduledAgent {
        std::thread::sleep(std::time::Duration::from_millis(5));
        t.updated_at = Some(Utc::now());
        t
    }

    #[test]
    fn move_made_on_the_other_machine_runs_here_in_the_default_folder() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", "C:\\proj");
        t.home = Some(ChatHome::Pc);
        t.updated_at = Some(Utc::now());
        server.merge_schedules(vec![t.clone()], |p| p.starts_with("/ok"));
        let mut moved = t.clone();
        moved.home = Some(ChatHome::Server);
        moved.repo_path = String::new();
        moved.parked_repo_path = Some("C:\\proj".into());
        server.merge_schedules(vec![newer(moved)], |p| p.starts_with("/ok"));
        assert_eq!(stored(&server, t.id).repo_path, "", "the PC's folder must not be run on the server");
    }

    #[test]
    fn folder_of_a_task_moving_here_is_checked() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", "/root");
        t.home = Some(ChatHome::Pc);
        t.updated_at = Some(Utc::now());
        server.merge_schedules(vec![t.clone()], |p| p.starts_with("/ok"));
        let mut moved = t.clone();
        moved.home = Some(ChatHome::Server);
        server.merge_schedules(vec![newer(moved)], |p| p.starts_with("/ok"));
        assert_eq!(stored(&server, t.id).repo_path, "");
    }

    #[test]
    fn parked_folder_from_the_link_is_checked_when_moving_here() {
        let (server, _) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", "C:\\proj");
        t.home = Some(ChatHome::Pc);
        t.parked_repo_path = Some("/root".into());
        t.updated_at = Some(Utc::now());
        server.merge_schedules(vec![t.clone()], |p| p.starts_with("/ok"));
        let moved = server.move_schedule(t.id, ChatHome::Server, |p| p.starts_with("/ok")).expect("move");
        assert_eq!(moved.repo_path, "");
    }

    #[test]
    fn home_keeps_its_run_result_and_sends_it_as_newer() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let mut t = task("a", "every 5m", &root.display().to_string());
        t.home = Some(ChatHome::Pc);
        let saved = pc.upsert_schedule(t).expect("save");
        pc.set_run_state(saved.id, |s| s.running = true).expect("start");
        let mut theirs = stored(&pc, saved.id);
        pc.set_run_state(saved.id, |s| {
            s.running = false;
            s.last_summary = Some("done".into());
        })
        .expect("end");
        theirs.name = "renamed".into();
        let theirs = newer(theirs);
        pc.merge_schedules(vec![theirs.clone()], |_| true);
        let got = stored(&pc, saved.id);
        assert_eq!(got.name, "renamed");
        assert!(!got.running);
        assert_eq!(got.last_summary.as_deref(), Some("done"));
        assert!(got.updated_at > theirs.updated_at, "the other machine must take the corrected copy");
    }

    #[test]
    fn clearing_a_cut_off_run_is_newer_than_the_running_copy() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let mut t = task("a", "every 5m", &root.display().to_string());
        t.home = Some(ChatHome::Pc);
        let saved = pc.upsert_schedule(t).expect("save");
        pc.set_run_state(saved.id, |s| s.running = true).expect("start");
        let before = stored(&pc, saved.id).updated_at;
        std::thread::sleep(std::time::Duration::from_millis(5));
        pc.clear_stale_runs();
        let after = stored(&pc, saved.id);
        assert!(!after.running);
        assert!(after.updated_at > before);
    }

    #[test]
    fn a_task_cannot_be_started_twice() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let mut t = task("a", "every 5m", &root.display().to_string());
        t.home = Some(ChatHome::Pc);
        let saved = pc.upsert_schedule(t).expect("save");
        assert!(pc.start_run(saved.id).is_ok());
        assert!(pc.start_run(saved.id).is_err(), "second start while running");
    }

    #[tokio::test]
    async fn tick_runs_only_tasks_homed_here() {
        let (server, root) = sync_engine(MachineRole::Server);
        let mut pc_task = task("pc job", "every 1m", "/x");
        pc_task.home = Some(ChatHome::Pc);
        let mut here = task("server job", "every 1m", "");
        here.home = Some(ChatHome::Server);
        server.save_schedules(&[pc_task, here]).expect("seed");
        server.tick_schedules().await;
        let mut names = vec![];
        for _ in 0..50 {
            names = server.list_sessions().await.into_iter().map(|s| s.name).collect::<Vec<_>>();
            if !names.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(names, vec!["[SCHED] server job".to_string()]);
        let s = server.list_sessions().await.remove(0);
        assert!(s.repo_path.starts_with(&root.join("work").display().to_string()), "{}", s.repo_path);
    }

    #[tokio::test]
    async fn run_stamps_start_and_clears_running() {
        let (server, root) = sync_engine(MachineRole::Server);
        let mut t = task("a", "every 5m", &root.display().to_string());
        t.home = Some(ChatHome::Server);
        let saved = server.upsert_schedule(t).expect("save");
        let ran = server.run_scheduled_agent(saved.id).await.expect("run");
        assert!(!ran.running);
        let chat = server.list_sessions().await.remove(0);
        let started = ran.last_run_at.expect("stamped");
        assert!(started <= chat.created_at, "stamped when the run starts");
        assert!(ran.last_summary.is_some());
        assert!(ran.updated_at > saved.updated_at, "the result syncs");
    }

    fn at(s: &str) -> chrono::DateTime<Utc> {
        s.parse().expect("time")
    }

    #[test]
    fn daily_time_uses_the_task_time_zone() {
        let now = at("2026-12-09T17:00:00Z"); // 09:00 in Vancouver, 18:00 in Berlin
        assert!(is_schedule_due("daily 09:00", Some("America/Vancouver"), None, now));
        assert!(!is_schedule_due("daily 09:00", Some("Europe/Berlin"), None, now));
    }

    #[test]
    fn daily_time_follows_dst() {
        let now = at("2026-07-09T16:00:00Z"); // 09:00 in Vancouver in summer
        assert!(is_schedule_due("daily 09:00", Some("America/Vancouver"), None, now));
    }

    #[test]
    fn cron_uses_the_task_time_zone() {
        let now = at("2026-12-09T17:00:00Z");
        assert!(is_schedule_due("0 9 * * *", Some("America/Vancouver"), None, now));
        assert!(!is_schedule_due("0 9 * * *", Some("Europe/Berlin"), None, now));
    }

    #[test]
    fn same_minute_guard_holds_in_the_task_zone() {
        let now = at("2026-12-09T17:00:30Z");
        assert!(!is_schedule_due("daily 09:00", Some("America/Vancouver"), Some(at("2026-12-09T17:00:05Z")), now));
    }

    #[test]
    fn old_task_without_new_fields_loads() {
        let v = serde_json::json!({
            "id": Uuid::new_v4(), "name": "a", "schedule": "every 5m", "prompt": "p",
            "repo_path": "/x", "driver": "mock"
        });
        let t: ScheduledAgent = serde_json::from_value(v).expect("old task");
        assert_eq!(t.home, None);
        assert_eq!(t.tz, None);
        assert!(!t.running);
        assert_eq!(t.deleted_at, None);
    }

    #[tokio::test]
    async fn moving_a_chat_away_leaves_the_folder_to_the_receiving_machine() {
        let (pc, root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&pc, &root).await;
        let moved = pc.move_home(s.id, ChatHome::Server).await.expect("to server");
        assert_eq!(moved.repo_path, "", "a PC path means nothing on the server");
        assert!(!root.join("work").exists(), "the PC made no server folder");
        assert_eq!(moved.parked_location.as_ref().map(|l| l.repo_path.clone()), Some(s.repo_path.clone()));
    }

    #[tokio::test]
    async fn server_gives_a_chat_handed_to_it_a_work_folder() {
        let (server, root) = sync_engine(MachineRole::Server);
        let (pc, pc_root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&pc, &pc_root).await;
        let moved = pc.move_home(s.id, ChatHome::Server).await.expect("to server");
        let got = server.apply_synced(moved).await.expect("apply").expect("new");
        assert!(got.repo_path.starts_with(&root.join("work").display().to_string()), "{}", got.repo_path);
        assert!(std::path::Path::new(&got.repo_path).is_dir());
    }

    #[tokio::test]
    async fn compact_and_retry_bump_history_epoch() {
        let (engine, root) = sync_engine(MachineRole::Pc);
        let s = mock_chat(&engine, &root).await;
        engine.send_prompt(s.id, SendPromptRequest { text: "one".into(), attachments: vec![] }).await.expect("turn");
        let before = engine.get_session(s.id).await.expect("chat").history_epoch;
        let retried = engine.retry_turn(s.id, 1, Some("one again".into())).await.expect("retry");
        assert!(retried.history_epoch.is_some() && retried.history_epoch != before);
        let after_retry = retried.history_epoch.clone();
        let compacted = engine.compact_session(s.id).await.expect("compact");
        assert!(compacted.history_epoch.is_some() && compacted.history_epoch != after_retry);
    }

    #[tokio::test]
    async fn send_prompt_sets_origin_by_role() {
        let (engine, root) = sync_engine(MachineRole::Server);
        let s = mock_chat(&engine, &root).await;
        let done = engine.send_prompt(s.id, SendPromptRequest { text: "hi".into(), attachments: vec![] }).await.expect("turn");
        let prompt_origin = done.timeline.iter().find_map(|e| match e {
            TimelineEntry::UserPrompt { origin, .. } => Some(*origin),
            _ => None,
        });
        assert_eq!(prompt_origin, Some(Some(ChatHome::Server)));
        let reply_origin = done.timeline.iter().find_map(|e| match e {
            TimelineEntry::AssistantMessage { origin, .. } => Some(*origin),
            _ => None,
        });
        assert_eq!(reply_origin, Some(Some(ChatHome::Server)));
    }

    #[tokio::test]
    async fn full_session_lifecycle_prompt_checkpoint_rewind_and_report() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, None).expect("engine");

        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("auth fix".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(AutonomyMode::Ask),
                isolate_worktree: Some(true),
            })
            .await
            .expect("create session");
        assert_eq!(sess.branch, "wt/auth-fix");

        let after_turn1 = engine
            .send_prompt(
                sess.id,
                SendPromptRequest {
                    text: "Fix JWT refresh race".into(),
                    attachments: vec![],
                },
            )
            .await
            .expect("turn 1");
        assert_eq!(after_turn1.status, SessionStatus::ReadyToReview);
        assert!(after_turn1.tasks.is_empty(), "only plans have steps");

        let cp1 = after_turn1
            .timeline
            .iter()
            .find_map(|e| match e {
                TimelineEntry::AssistantMessage {
                    checkpoint_id: Some(cp),
                    ..
                } => Some(cp.clone()),
                _ => None,
            })
            .expect("checkpoint 1");

        let after_turn2 = engine
            .send_prompt(
                sess.id,
                SendPromptRequest {
                    text: "Add concurrency test".into(),
                    attachments: vec![],
                },
            )
            .await
            .expect("turn 2");
        assert!(after_turn2.timeline.len() > after_turn1.timeline.len());

        let rewound = engine
            .rewind_checkpoint(sess.id, &cp1)
            .await
            .expect("rewind");
        assert_eq!(rewound.timeline.len(), after_turn1.timeline.len());

        let md = engine.export_report(sess.id).await.expect("report");
        assert!(md.contains("OXIDE Session Report"));
        assert!(md.contains("Fix JWT refresh race"));
    }

    #[tokio::test]
    async fn execution_gate_approval_roundtrip() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, None).expect("engine");
        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("gate-test".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: None,
                isolate_worktree: None,
            })
            .await
            .expect("session");

        let rx = engine
            .request_approval(
                sess.id,
                GateKind::ShellCommand,
                "cargo test".into(),
                "Run test suite".into(),
            )
            .await
            .expect("request gate");

        let current = engine.get_session(sess.id).await.expect("get");
        assert_eq!(current.status, SessionStatus::NeedsApproval);
        let gate_id = current
            .timeline
            .iter()
            .find_map(|e| match e {
                TimelineEntry::Gate { request } => Some(request.gate_id),
                _ => None,
            })
            .expect("gate_id");

        engine
            .resolve_approval(gate_id, ApprovalDecision::ApproveOnce)
            .await
            .expect("resolve");
        assert_eq!(rx.await.expect("decision"), ApprovalDecision::ApproveOnce);

        // Stopping a chat answers what it was still asking, so nothing is left to click.
        let rx = engine
            .request_approval(sess.id, GateKind::ShellCommand, "ls".into(), String::new())
            .await
            .expect("second gate");
        let stopped = engine.stop_session(sess.id).await.expect("stop");
        assert_eq!(stopped.status, SessionStatus::Idle);
        assert!(!stopped.timeline.iter().any(|e| matches!(e, TimelineEntry::Gate { request } if request.resolved.is_none())));
        assert_eq!(rx.await.expect("closed"), ApprovalDecision::Deny);
    }

    #[tokio::test]
    async fn reimport_updates_in_place_and_keeps_oxide_turns() {
        use crate::import::{MsgKind, ParsedChat, ParsedMsg};
        let engine = OxideEngine::new(OxideStore::open_in_memory().unwrap(), None).unwrap();
        let msg = |kind, text: &str| ParsedMsg { kind, text: text.into(), at: Utc::now() };
        let mut chat = ParsedChat {
            app: crate::import::APP_CLAUDE,
            external_id: "ext-1".into(),
            title: "Imported".into(),
            project_dir: String::new(),
            path: "x.jsonl".into(),
            mtime_ms: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            model: Some("sonnet".into()),
            messages: vec![msg(MsgKind::User, "hi"), msg(MsgKind::Assistant, "hello")],
        };
        let all = ImportRequest { items: vec![], all: true };
        let r = engine.import_parsed(vec![chat.clone()], all.clone()).await.unwrap();
        assert_eq!((r.created, r.updated), (1, 0));
        let id = engine.list_sessions().await[0].id;
        let s = engine.get_session(id).await.unwrap();
        assert_eq!(s.driver, DriverKind::ClaudeCli);
        assert_eq!(s.timeline.len(), 2);

        // A turn added in OXIDE after the import.
        {
            let mut sessions = engine.sessions.write().await;
            let sess = sessions.get_mut(&id).unwrap();
            sess.timeline.push(TimelineEntry::UserPrompt {
                id: Uuid::new_v4(),
                turn: 2,
                text: "continued in oxide".into(),
                attachments: vec![],
                created_at: Utc::now(),
                origin: None,
            });
        }

        // Unchanged source: nothing happens.
        let r = engine.import_parsed(vec![chat.clone()], all.clone()).await.unwrap();
        assert_eq!(r.unchanged, 1);

        // The source app added a turn: same session, new imported turns, OXIDE turn kept last.
        chat.mtime_ms = 2;
        chat.messages.push(msg(MsgKind::User, "more"));
        let r = engine.import_parsed(vec![chat], all).await.unwrap();
        assert_eq!((r.created, r.updated), (0, 1));
        assert_eq!(engine.list_sessions().await.len(), 1);
        let s = engine.get_session(id).await.unwrap();
        let texts: Vec<String> = s
            .timeline
            .iter()
            .filter_map(|e| match e {
                TimelineEntry::UserPrompt { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["hi", "more", "continued in oxide"]);
        assert_eq!(s.source.unwrap().entries, 3);
    }

    #[tokio::test]
    async fn fork_copies_history_and_retry_replaces_a_turn() {
        let engine = OxideEngine::new(OxideStore::open_in_memory().expect("store"), None).expect("engine");
        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("fork-test".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: None,
                isolate_worktree: Some(false),
            })
            .await
            .expect("create");
        for text in ["first", "second"] {
            engine
                .send_prompt(sess.id, SendPromptRequest { text: text.into(), attachments: vec![] })
                .await
                .expect("prompt");
        }
        let full = engine.get_session(sess.id).await.expect("get");

        // Every reply records which driver produced it.
        assert!(full.timeline.iter().all(|e| match e {
            TimelineEntry::AssistantMessage { driver, .. } => *driver == Some(DriverKind::Mock),
            _ => true,
        }));

        // Fork at the first assistant reply.
        let first_reply = full
            .timeline
            .iter()
            .find_map(|e| match e {
                TimelineEntry::AssistantMessage { id, turn: 1, .. } => Some(*id),
                _ => None,
            })
            .expect("turn 1 reply");
        let fork = engine.fork_session(sess.id, first_reply).await.expect("fork");
        assert_eq!(fork.forked_from, Some(sess.id));
        assert_ne!(fork.id, sess.id);
        assert!(fork.timeline.iter().all(|e| !matches!(e, TimelineEntry::UserPrompt { turn: 2, .. })));
        assert_eq!(engine.get_session(sess.id).await.expect("orig").timeline.len(), full.timeline.len());

        // Retry turn 2 with edited text: still two user turns, last one edited.
        let retried = engine
            .retry_turn(sess.id, 2, Some("second, edited".into()))
            .await
            .expect("retry");
        let prompts: Vec<_> = retried
            .timeline
            .iter()
            .filter_map(|e| match e {
                TimelineEntry::UserPrompt { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(prompts, vec!["first".to_string(), "second, edited".to_string()]);

        // Pin toggles.
        assert!(engine.toggle_pin(sess.id).await.expect("pin").pinned);
    }

    #[tokio::test]
    async fn race_runs_in_parallel_and_resolves_by_pick_and_judge_merge() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, None).expect("engine");

        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("race-test".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(AutonomyMode::Ask),
                isolate_worktree: Some(false),
            })
            .await
            .expect("create session");

        // Reject fewer than 2 drivers.
        let bad = engine
            .run_race(
                sess.id,
                RaceRequest {
                    text: "Compare approaches".into(),
                    drivers: vec![DriverKind::Mock],
                    models: vec![],
                },
            )
            .await;
        assert!(bad.is_err());

        // Run 3 parallel candidates.
        let race = engine
            .run_race(
                sess.id,
                RaceRequest {
                    text: "Design a lock-free ring buffer".into(),
                    drivers: vec![DriverKind::Mock, DriverKind::Mock, DriverKind::Mock],
                    models: vec![
                        Some("sim-a".into()),
                        Some("sim-b".into()),
                        Some("sim-c".into()),
                    ],
                },
            )
            .await
            .expect("race");
        assert_eq!(race.results.len(), 3);
        assert_eq!(race.results[0].model, "sim-a");
        assert_eq!(race.results[1].model, "sim-b");
        assert_eq!(race.results[2].model, "sim-c");
        assert!(race.results.iter().all(|r| r.error.is_none() && !r.reply_text.is_empty()));

        // Pick winner #1 -> commits UserPrompt + race_winner ToolCall + AssistantMessage.
        let picked = engine
            .resolve_race(
                sess.id,
                RaceResolveRequest {
                    prompt: race.prompt.clone(),
                    mode: "pick".into(),
                    winner_index: Some(1),
                    judge_driver: None,
                    judge_model: None,
                    results: race.results.clone(),
                },
            )
            .await
            .expect("pick winner");
        assert_eq!(picked.model, "sim-b");
        assert!(picked.timeline.iter().any(|e| matches!(
            e,
            TimelineEntry::ToolCall { tool_name, .. } if tool_name == "race_winner"
        )));

        // Judge merge -> commits UserPrompt + council_merge ToolCall + merged AssistantMessage.
        let merged = engine
            .resolve_race(
                sess.id,
                RaceResolveRequest {
                    prompt: race.prompt,
                    mode: "merge".into(),
                    winner_index: None,
                    judge_driver: Some(DriverKind::Mock),
                    judge_model: Some("judge-sim".into()),
                    results: race.results,
                },
            )
            .await
            .expect("judge merge");
        assert_eq!(merged.model, "judge-sim");
        assert!(merged.timeline.iter().any(|e| matches!(
            e,
            TimelineEntry::ToolCall { tool_name, .. } if tool_name == "council_merge"
        )));
    }

    #[tokio::test]
    async fn planner_workers_runs_in_real_worktrees_and_session_creates_worktree() {
        let base = std::env::temp_dir().join(format!("oxide-plan-{}", Uuid::new_v4()));
        let repo = base.join("repo");
        let home = base.join("oxide-home");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
        ] {
            assert!(tokio::process::Command::new("git").quiet()
                .args(&args)
                .current_dir(&repo)
                .output()
                .await
                .unwrap()
                .status
                .success());
        }
        std::fs::write(repo.join("README.md"), "# test\n").unwrap();
        for args in [vec!["add", "-A"], vec!["commit", "-qm", "init"]] {
            assert!(tokio::process::Command::new("git").quiet()
                .args(&args)
                .current_dir(&repo)
                .output()
                .await
                .unwrap()
                .status
                .success());
        }

        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, Some(home.clone())).expect("engine");

        // Creating an isolated session in a real git repo creates a real git worktree.
        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("wt-check".into()),
                repo_path: repo.display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(AutonomyMode::Ask),
                isolate_worktree: Some(true),
            })
            .await
            .expect("create session");
        assert!(sess.branch.starts_with("wt/wt-check-"));
        let wt = sess.worktree_path.as_deref().expect("real worktree created");
        assert!(std::path::Path::new(wt).join("README.md").exists());

        // Planner -> Workers spawns 2 isolated workers on Mock and records the timeline report.
        let plan = engine
            .run_planner_workers(
                sess.id,
                PlanRunRequest {
                    goal: "Refactor parser and add unit tests".into(),
                    planner_driver: Some(DriverKind::Mock),
                    worker_driver: DriverKind::Mock,
                    worker_model: Some("worker-sim".into()),
                    max_workers: Some(2),
                },
            )
            .await
            .expect("plan run");
        assert_eq!(plan.tasks.len(), 2);
        assert!(plan.tasks.iter().all(|t| t.error.is_none() && t.worktree_path.is_some()));

        // Deleting the session removes its isolated worktree cleanly.
        engine.delete_session(sess.id).await.expect("delete session");
        assert!(!std::path::Path::new(wt).exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn crash_recovery_reopens_interrupted_sessions_and_schedules_work() {
        let dir = std::env::temp_dir().join(format!("oxide-rec-{}", Uuid::new_v4()));
        let db = dir.join("oxide.db");
        let store = OxideStore::open_file(&db).expect("open db");

        // Simulate a session left in `Running` state when the app crashed.
        let sid = Uuid::new_v4();
        let crashed = Session {
            id: sid,
            name: "interrupted-chat".into(),
            repo_path: dir.display().to_string(),
            branch: "main".into(),
            worktree_path: None,
            driver: DriverKind::Mock,
            model: "oxide-sim-v1".into(),
            autonomy: AutonomyMode::Ask,
            status: SessionStatus::NeedsApproval,
            archived: false,
            pinned: false,
            forked_from: None,
            source: None,
            group: None,
            title_generated: true,
            cli_session_id: None,
            thinking_text: Some("working...".into()),
            tasks: vec![],
            timeline: vec![TimelineEntry::Gate {
                request: ApprovalRequest {
                    gate_id: Uuid::new_v4(),
                    session_id: sid,
                    kind: GateKind::ShellCommand,
                    summary: "ls".into(),
                    detail: String::new(),
                    created_at: Utc::now(),
                    resolved: None,
                },
            }],
            usage: SessionUsage::default(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            home: None,
            history_epoch: None,
            parked_location: None,
        };
        store.save_session(&crashed).expect("save crashed");
        drop(store);

        // Reopen engine -> should recover the session cleanly.
        let store2 = OxideStore::open_file(&db).expect("reopen db");
        let engine = OxideEngine::new(store2, Some(dir.clone())).expect("engine");
        assert_eq!(engine.recovered_sessions(), vec![sid]);
        let recovered = engine.get_session(sid).await.expect("recovered session");
        assert_eq!(recovered.status, SessionStatus::Idle);
        assert!(!recovered.timeline.iter().any(|e| matches!(e, TimelineEntry::Gate { request } if request.resolved.is_none())));
        assert!(recovered.timeline.iter().any(|e| matches!(
            e,
            TimelineEntry::ToolCall { tool_name, .. } if tool_name == "crash_recovery"
        )));

        // Scheduled agent CRUD + due evaluation + manual run.
        let now = Utc::now();
        assert!(is_schedule_due("every 15m", None, None, now));
        assert!(!is_schedule_due("every 15m", None, Some(now - chrono::Duration::minutes(5)), now));
        assert!(is_schedule_due("every 15m", None, Some(now - chrono::Duration::minutes(20)), now));

        let sched = ScheduledAgent {
            id: Uuid::new_v4(),
            name: "Morning check".into(),
            schedule: "every 60m".into(),
            prompt: "Summarize repo health".into(),
            repo_path: dir.display().to_string(),
            driver: DriverKind::Mock,
            enabled: true,
            last_run_at: None,
            last_summary: None,
            home: None,
            tz: None,
            updated_at: None,
            running: false,
            parked_repo_path: None,
            deleted_at: None,
        };
        engine.upsert_schedule(sched.clone()).expect("upsert");
        assert_eq!(engine.list_schedules().len(), 1);
        let ran = engine.run_scheduled_agent(sched.id).await.expect("run schedule");
        assert!(ran.last_run_at.is_some());
        assert!(ran.last_summary.as_deref().is_some_and(|s| !s.is_empty()));
        engine.delete_schedule(sched.id).expect("delete");
        assert!(engine.list_schedules().is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
