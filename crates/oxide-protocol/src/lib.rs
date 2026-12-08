use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Supported AI execution backends: subscription CLIs, cloud APIs, and local servers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverKind {
    ClaudeCli,
    CodexCli,
    GeminiCli,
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
            Self::ClaudeCli => "Claude Code (5h / Weekly)",
            Self::CodexCli => "Codex CLI (5h / Weekly)",
            Self::GeminiCli => "Gemini CLI (Rolling)",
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
            Self::ClaudeCli | Self::CodexCli | Self::GeminiCli | Self::OpenCodeCli
        )
    }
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
    pub driver: DriverKind,
    pub model: String,
    pub autonomy: AutonomyMode,
    pub status: SessionStatus,
    #[serde(default)]
    pub archived: bool,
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
    LocalKokoro,
    OsNative,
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
