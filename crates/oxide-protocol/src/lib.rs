use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Supported AI execution backends: subscription CLIs, cloud APIs, and local servers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverKind {
    Auto,
    ClaudeCli,
    CodexCli,
    GeminiCli,
    AntigravityCli,
    OpenCodeCli,
    GroqApi,
    OpenAiCompatible,
    LocalServer,
    /// Deterministic built-in driver for offline testing and demos.
    Mock,
}

impl DriverKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (Quota-Aware)",
            Self::ClaudeCli => "Claude Code (5h / Weekly)",
            Self::CodexCli => "Codex CLI (5h / Weekly)",
            Self::GeminiCli => "Gemini CLI (Rolling)",
            Self::AntigravityCli => "Antigravity CLI (agy)",
            Self::OpenCodeCli => "OpenCode CLI",
            Self::GroqApi => "Groq API",
            Self::OpenAiCompatible => "OpenAI-Compatible API",
            Self::LocalServer => "Local GPU Server",
            Self::Mock => "OXIDE Sim Driver",
        }
    }

    pub fn is_subscription_backed(&self) -> bool {
        matches!(
            self,
            Self::ClaudeCli
                | Self::CodexCli
                | Self::GeminiCli
                | Self::AntigravityCli
                | Self::OpenCodeCli
        )
    }
}

/// Which machine a chat runs on: only its home runs turns; the other forwards or queues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatHome {
    Server,
    Pc,
}

/// Changes whenever a chat's history is rewritten (rewind, edit, compaction, re-import), so a
/// merge knows the older copy's removed messages must stay removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEpoch {
    pub id: Uuid,
    pub at: DateTime<Utc>,
}

/// Where a chat works on one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatLocation {
    pub repo_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_session_id: Option<String>,
}

/// Which kind of machine this OXIDE runs on. The always-on server is the home base for chats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineRole {
    #[default]
    Pc,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    Ask,
    AutoEdit,
    FullAuto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Thinking,
    Running,
    NeedsApproval,
    ReadyToReview,
    Merged,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    InProgress,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStep {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    ApproveOnce,
    ApproveSession,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    ShellCommand,
    FileWrite,
    PcControl,
    BrowserAction,
    McpTool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub gate_id: Uuid,
    pub session_id: Uuid,
    pub kind: GateKind,
    pub summary: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
    pub resolved: Option<ApprovalDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TimelineEntry {
    UserPrompt {
        id: Uuid,
        turn: u32,
        text: String,
        attachments: Vec<String>,
        created_at: DateTime<Utc>,
        /// Machine that ran this turn (absent before chat sync existed).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<ChatHome>,
    },
    Thinking {
        id: Uuid,
        duration_ms: u64,
        summary: String,
        created_at: DateTime<Utc>,
    },
    ToolCall {
        id: Uuid,
        tool_name: String,
        detail: String,
        output: String,
        duration_ms: u64,
        ok: bool,
        created_at: DateTime<Utc>,
    },
    AssistantMessage {
        id: Uuid,
        turn: u32,
        text: String,
        checkpoint_id: Option<String>,
        created_at: DateTime<Utc>,
        /// Driver that actually produced this reply (older sessions: absent).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<DriverKind>,
        /// Model that actually produced this reply (older sessions: absent).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Machine that produced this reply (absent before chat sync existed).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<ChatHome>,
    },
    Gate {
        request: ApprovalRequest,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
    pub quota_percent_used: Option<f32>,
}

impl Default for SessionUsage {
    fn default() -> Self {
        Self {
            input_tokens: 0,
            output_tokens: 0,
            estimated_usd: 0.0,
            quota_percent_used: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub path: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: Uuid,
    pub name: String,
    pub repo_path: String,
    pub branch: String,
    /// Path to the real `git worktree add` checkout when worktree isolation is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    pub driver: DriverKind,
    pub model: String,
    pub autonomy: AutonomyMode,
    pub status: SessionStatus,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub pinned: bool,
    /// Session this one was forked from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<Uuid>,
    /// Where this chat came from when it was imported from another app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ImportSource>,
    /// User-defined sidebar group ("Custom Groups" view).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub title_generated: bool,
    #[serde(default)]
    pub cli_session_id: Option<String>,
    pub thinking_text: Option<String>,
    pub tasks: Vec<TaskStep>,
    pub timeline: Vec<TimelineEntry>,
    pub usage: SessionUsage,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Where this chat runs. `None`: this machine (older chats, or before any sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<ChatHome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_epoch: Option<HistoryEpoch>,
    /// The other machine's location for this chat; `repo_path`, `worktree_path`, `branch` and
    /// `cli_session_id` above always describe the home machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_location: Option<ChatLocation>,
}

/// Real-time events broadcast over WebSocket to Desktop UI, CLI, and future Android Remote.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum OxideEvent {
    SessionCreated { session: Session },
    SessionUpdated { session: Session },
    ThinkingDelta { session_id: Uuid, text: String },
    AssistantDelta { session_id: Uuid, chunk: String },
    TimelineAppended { session_id: Uuid, entry: TimelineEntry },
    TasksUpdated { session_id: Uuid, tasks: Vec<TaskStep> },
    ApprovalRequested { request: ApprovalRequest },
    ApprovalResolved { gate_id: Uuid, session_id: Uuid, decision: ApprovalDecision },
    QuotaUpdated { snapshots: Vec<QuotaSnapshot> },
    PortsDetected { ports: Vec<DetectedPort> },
    PcControlHalted { reason: String },
    SessionDeleted { session_id: Uuid },
    /// Peer-link state as the phone needs it: is the PC connected to the server, and how
    /// many prompts wait (per chat) for it to come back. Sent on the server only.
    PeerStatus { pc_online: bool, queued: std::collections::HashMap<Uuid, u32> },
    /// The list of scheduled tasks changed (here or from the other machine).
    SchedulesChanged,
    /// The app was started again: bring the open window to the front.
    ShowWindow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub provider: String,
    pub driver: DriverKind,
    /// Rolling 5-hour window remaining percentage (Claude Pro/Max, Codex Plus/Pro).
    pub five_hour_percent_remaining: Option<f32>,
    pub five_hour_resets_in: Option<String>,
    /// Rolling 7-day weekly window remaining percentage.
    pub weekly_percent_remaining: Option<f32>,
    pub weekly_resets_in: Option<String>,
    pub usd_spent_today: f64,
    pub usd_monthly_budget: Option<f64>,
    pub connected: bool,
    pub binary_path: Option<String>,
    /// Exact reset instants, when known; UIs count down from these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour_resets_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_resets_at: Option<DateTime<Utc>>,
    /// Where the numbers came from.
    #[serde(default)]
    pub source: QuotaSource,
    /// Tokens used inside the current 5-hour window, when measurable locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tokens: Option<u64>,
    /// Subscription plan reported by the CLI (e.g. "plus", "max").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// When the underlying data was last observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    /// Human-readable caveat for the UI (e.g. "% is your calibration").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Every known limit window, in display order (5h, daily, weekly...).
    #[serde(default)]
    pub windows: Vec<QuotaWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    /// Short label: "5h", "daily", "weekly".
    pub label: String,
    pub window_minutes: u32,
    /// Percent still available, when known.
    pub percent_remaining: Option<f32>,
    pub resets_at: Option<DateTime<Utc>>,
    pub source: QuotaSource,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaSource {
    /// Read from the CLI's own rate-limit records.
    Live,
    /// Derived from local activity logs (e.g. window start from message timestamps).
    Estimated,
    /// Entered by the user.
    Manual,
    #[default]
    Unknown,
}

/// Provenance of an imported chat. Re-importing the same `(app, external_id)` updates the
/// existing OXIDE session instead of creating a duplicate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportSource {
    /// `claude_code`, `codex`, `antigravity`, `gemini_cli` or `opencode`.
    pub app: String,
    /// The chat's id inside that app.
    pub external_id: String,
    /// File or database the chat was read from.
    pub path: String,
    /// Project folder the chat ran in ("" when the app did not record one).
    pub project_dir: String,
    /// Source modification time (Unix ms) at the last import.
    pub source_mtime: i64,
    /// Timeline entries that came from the import; entries after these were added in OXIDE
    /// and survive a re-import.
    #[serde(default)]
    pub entries: usize,
    pub imported_at: DateTime<Utc>,
}

/// One importable chat as listed by `GET /api/import/scan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportCandidate {
    pub app: String,
    pub external_id: String,
    pub title: String,
    pub project_dir: String,
    pub path: String,
    pub messages: usize,
    pub updated_at: DateTime<Utc>,
    /// OXIDE session already holding this chat, if imported before.
    #[serde(default)]
    pub imported_as: Option<Uuid>,
    /// The source changed since it was imported.
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImportRequest {
    /// `(app, external_id)` pairs to import; empty with `all = true` imports everything.
    #[serde(default)]
    pub items: Vec<ImportKey>,
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ImportKey {
    pub app: String,
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImportReport {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetGroupRequest {
    /// Group name; empty or absent clears it.
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkSessionRequest {
    /// Keep timeline entries up to and including this one.
    pub upto_entry_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetryTurnRequest {
    /// Re-run the user prompt with this turn number (drops it and everything after).
    pub turn: u32,
    /// Optionally edit the prompt text before re-running.
    #[serde(default)]
    pub text: Option<String>,
}

/// Send one prompt to 2–4 drivers in parallel and compare their answers side by side.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceRequest {
    pub text: String,
    pub drivers: Vec<DriverKind>,
    #[serde(default)]
    pub models: Vec<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceCandidateResult {
    pub driver: DriverKind,
    pub model: String,
    pub reply_text: String,
    pub duration_ms: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceResponse {
    pub race_id: Uuid,
    pub prompt: String,
    pub results: Vec<RaceCandidateResult>,
}

/// Commit a race result into the chat either by picking a winner or asking a judge to merge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceResolveRequest {
    pub prompt: String,
    /// `"pick"` or `"merge"`.
    pub mode: String,
    #[serde(default)]
    pub winner_index: Option<usize>,
    #[serde(default)]
    pub judge_driver: Option<DriverKind>,
    #[serde(default)]
    pub judge_model: Option<String>,
    pub results: Vec<RaceCandidateResult>,
}

/// Planner -> workers run: planner decomposes a goal into subtasks, each worker runs in its
/// own git worktree on a chosen (cheaper) driver, and changes merge back with a diff to review.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanRunRequest {
    pub goal: String,
    #[serde(default)]
    pub planner_driver: Option<DriverKind>,
    pub worker_driver: DriverKind,
    #[serde(default)]
    pub worker_model: Option<String>,
    #[serde(default)]
    pub max_workers: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerTaskReport {
    pub task_id: String,
    pub title: String,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    pub driver: DriverKind,
    pub model: String,
    pub summary: String,
    pub diff: String,
    pub merged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanRunResponse {
    pub plan_id: Uuid,
    pub goal: String,
    pub tasks: Vec<WorkerTaskReport>,
    pub combined_diff: String,
}

/// Full-text search hit across native and imported sessions (SQLite FTS5).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub session_id: Uuid,
    pub title: String,
    pub snippet: String,
}

/// One unified-diff hunk that can be staged (accepted) or reverted (rejected) individually.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunk {
    pub id: String,
    pub file: String,
    pub header: String,
    pub patch: String,
    pub preview: String,
}

/// Cron-like scheduled agent job persisted in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledAgent {
    pub id: Uuid,
    pub name: String,
    /// e.g. `"every 30m"`, `"every 6h"`, `"daily 09:00"`, or `"0 9 * * *"`.
    pub schedule: String,
    pub prompt: String,
    pub repo_path: String,
    pub driver: DriverKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_summary: Option<String>,
    /// The machine that runs it (like a chat's home). `None` = not pinned yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<ChatHome>,
    /// IANA time zone its clock times are written in, e.g. `America/Vancouver`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    /// Last edit, for syncing: the newer copy wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    /// A run is in progress on its home.
    #[serde(default)]
    pub running: bool,
    /// Its folder on the other machine, kept while it runs here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_repo_path: Option<String>,
    /// Deleted at this time; kept so an older copy from the other machine does not revive it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<DateTime<Utc>>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub endpoint: String,
    pub args: Vec<String>,
    pub enabled: bool,
    pub description: String,
    pub tool_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceBackendKind {
    LocalWhisper,
    LocalPiper,
    LocalKokoro,
    OsNative,
    GeminiCloud,
    GroqCloud,
    OpenAiCloud,
    ElevenLabsCloud,
    CustomOpenAiCompatible,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub stt_backend: VoiceBackendKind,
    pub stt_model: String,
    pub stt_endpoint: Option<String>,
    pub tts_backend: VoiceBackendKind,
    pub tts_voice: String,
    pub tts_endpoint: Option<String>,
    pub speak_status_updates: bool,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            stt_backend: VoiceBackendKind::LocalWhisper,
            stt_model: "base.en".to_string(),
            stt_endpoint: None,
            tts_backend: VoiceBackendKind::OsNative,
            tts_voice: "default".to_string(),
            tts_endpoint: None,
            speak_status_updates: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: Uuid,
    pub repo_path: String,
    pub key: String,
    pub value: String,
    pub source_driver: DriverKind,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedPort {
    pub port: u16,
    pub url: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalTheme {
    pub id: String,
    pub name: String,
    pub description: String,
    pub backdrop: String,
    pub schemes: Vec<ExternalColorScheme>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalColorScheme {
    pub name: String,
    pub accent: String,
    pub background: String,
    pub foreground: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalAgentProfile {
    pub id: String,
    pub name: String,
    pub driver: DriverKind,
    pub model: String,
    pub system_prompt: String,
    /// Assistant card fields (all optional, so older agent files and clients still work).
    #[serde(default)]
    pub specialty: String,
    #[serde(default)]
    pub tagline: String,
    /// A built-in avatar id (see `ui/js/assistants.js`).
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub starters: Vec<String>,
    /// Shipped with OXIDE: read-only, duplicate to edit.
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionsCatalog {
    pub root_dir: String,
    pub themes: Vec<ExternalTheme>,
    pub skills: Vec<ExternalSkill>,
    pub agents: Vec<ExternalAgentProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    pub name: Option<String>,
    pub repo_path: String,
    pub driver: DriverKind,
    pub model: Option<String>,
    pub autonomy: Option<AutonomyMode>,
    pub isolate_worktree: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendPromptRequest {
    pub text: String,
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveApprovalRequest {
    pub decision: ApprovalDecision,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchDriverRequest {
    pub driver: DriverKind,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateAutonomyRequest {
    pub autonomy: AutonomyMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertMemoryRequest {
    pub repo_path: String,
    pub key: String,
    pub value: String,
    pub source_driver: DriverKind,
}

/// User-configurable API keys, base URLs, and per-driver model overrides
/// persisted in SQLite so users never have to manually export env vars.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSettings {
    pub groq_api_key: String,
    pub groq_model: String,
    pub openai_api_key: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub codex_model: String,
    pub claude_model: String,
    pub local_base_url: String,
    pub local_model: String,
    /// Ordered fallback chain used by `DriverKind::Auto` when picking or failing over drivers.
    #[serde(default = "default_auto_fallback_order")]
    pub auto_fallback_order: Vec<DriverKind>,
}

pub fn default_auto_fallback_order() -> Vec<DriverKind> {
    vec![
        DriverKind::ClaudeCli,
        DriverKind::CodexCli,
        DriverKind::AntigravityCli,
        DriverKind::GeminiCli,
        DriverKind::GroqApi,
    ]
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            groq_api_key: String::new(),
            groq_model: "llama-3.3-70b-versatile".into(),
            openai_api_key: String::new(),
            openai_base_url: "https://api.openai.com/v1".into(),
            openai_model: "gpt-4.1".into(),
            gemini_api_key: String::new(),
            gemini_model: String::new(),
            codex_model: String::new(),
            claude_model: String::new(),
            local_base_url: "http://127.0.0.1:8000/v1".into(),
            local_model: "qwen2.5-coder-32b".into(),
            auto_fallback_order: default_auto_fallback_order(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_protocol_serialization() {
        let req = CreateSessionRequest {
            name: Some("auth-fix".into()),
            repo_path: ".".into(),
            driver: DriverKind::ClaudeCli,
            model: Some("sonnet".into()),
            autonomy: Some(AutonomyMode::Ask),
            isolate_worktree: Some(true),
        };
        let json = serde_json::to_string(&req).expect("serialize");
        let back: CreateSessionRequest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.driver, DriverKind::ClaudeCli);
        assert!(back.driver.is_subscription_backed());
        assert!(!DriverKind::GroqApi.is_subscription_backed());
    }
}
