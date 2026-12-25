use crate::quiet::Quiet;
use async_trait::async_trait;
use oxide_protocol::{
    ApprovalDecision, AutonomyMode, DriverKind, GateKind, McpServerConfig, ProviderSettings,
    QuotaSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::error::{OxideError, OxideResult};

pub type GateChecker = Arc<
    dyn Fn(GateKind, String, String) -> Pin<Box<dyn Future<Output = OxideResult<ApprovalDecision>> + Send>>
        + Send
        + Sync,
>;

/// Resolves a CLI binary across Windows (`.exe`, `.cmd`, `.bat`) and Unix (`which`).
/// Results are cached for a minute: each lookup spawns `where`/`which`, and the usage
/// panel asks for several binaries on every refresh.
pub fn resolve_cli_binary(name: &str) -> Option<PathBuf> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration as StdDuration, Instant};
    type Cache = Mutex<HashMap<String, (Instant, Option<PathBuf>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(map) = cache.lock()
        && let Some((at, hit)) = map.get(name)
        && at.elapsed() < StdDuration::from_secs(60)
    {
        return hit.clone();
    }
    let found = resolve_cli_binary_uncached(name);
    if let Ok(mut map) = cache.lock() {
        map.insert(name.to_string(), (Instant::now(), found.clone()));
    }
    found
}

fn resolve_cli_binary_uncached(name: &str) -> Option<PathBuf> {
    let finder = if cfg!(windows) { "where.exe" } else { "which" };
    let out = std::process::Command::new(finder).quiet().arg(name).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let candidates: Vec<PathBuf> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();

    if cfg!(windows) {
        if let Some(exe) = candidates.iter().find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        }) {
            return Some(exe.clone());
        }
        if let Some(cmd) = candidates.iter().find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        }) {
            return Some(cmd.clone());
        }
    }

    candidates.into_iter().next()
}

fn is_batch_file(resolved: &Path) -> bool {
    cfg!(windows)
        && resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

pub(crate) fn build_cli_command(resolved: &Path, args: &[String]) -> Command {
    if is_batch_file(resolved) {
        let mut cmd = Command::new("cmd.exe").quiet();
        cmd.arg("/C").arg(resolved).args(args);
        cmd
    } else {
        let mut cmd = Command::new(resolved).quiet();
        cmd.args(args);
        cmd
    }
}

#[derive(Debug, Clone)]
pub struct HistoryMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone)]
pub struct DriverRequest {
    pub prompt: String,
    pub history: Vec<HistoryMessage>,
    pub model: String,
    pub repo_path: String,
    pub memory_context: String,
    pub system_rules: Option<String>,
    pub cli_session_id: Option<String>,
    pub autonomy: AutonomyMode,
    pub gate_checker: Option<GateChecker>,
    /// The shared agent browser, for the `browser_*` tools.
    pub browser: Option<Arc<crate::browser::AgentBrowser>>,
    /// PC control, for the `pc_*` tools (offered only while the user has it armed).
    pub pc: Option<Arc<crate::pc::PcControl>>,
    /// OXIDE's MCP server for this chat, given to CLI drivers so they get the same tools.
    pub mcp: Option<McpAccess>,
    /// Enabled external MCP servers (stdio/HTTP) exposed as tools to API drivers via the Execution Gate.
    pub external_mcps: Vec<McpServerConfig>,
}

/// Where a CLI reaches OXIDE's tools: a per-chat URL and a token that works only during
/// this chat's running turn.
#[derive(Debug, Clone)]
pub struct McpAccess {
    pub url: String,
    pub token: String,
}

/// Env var the CLIs read the MCP token from (so it never appears in a command line).
pub const MCP_TOKEN_ENV: &str = "OXIDE_MCP_TOKEN";

#[derive(Debug, Clone)]
pub enum DriverStreamEvent {
    Thinking(String),
    AssistantDelta(String),
    ToolCall {
        tool_name: String,
        detail: String,
        output: String,
        duration_ms: u64,
        ok: bool,
    },
}

#[derive(Debug, Clone)]
pub struct DriverResponse {
    pub reasoning_summary: Option<String>,
    pub reply_text: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
    pub cli_session_id: Option<String>,
}

#[async_trait]
pub trait AgentDriver: Send + Sync {
    fn kind(&self) -> DriverKind;
    async fn execute(
        &self,
        req: DriverRequest,
        stream_tx: Option<mpsc::UnboundedSender<DriverStreamEvent>>,
        cancel: CancellationToken,
    ) -> OxideResult<DriverResponse>;
}

const MCP_PROMPT_NOTE: &str = "\n\n(OXIDE note: the `oxide` MCP server gives you a browser the user can watch (browser_open, browser_read, browser_click, browser_type), a terminal the user can see (terminal_run, terminal_read: use it for dev servers and long-running commands), and, when the user has turned it on, their screen, mouse and keyboard (pc_*). Some of these ask the user for approval first.)";

/// The MCP tool through which Claude Code asks the user for permission.
pub const PERMISSION_TOOL: &str = "ask_permission";

/// `--mcp-config` for Claude Code. The token is read from the environment, not the command line.
fn claude_mcp_args(mcp: &McpAccess) -> Vec<String> {
    let cfg = json!({
        "mcpServers": {
            "oxide": {
                "type": "http",
                "url": mcp.url,
                "headers": { "Authorization": format!("Bearer ${{{MCP_TOKEN_ENV}}}") },
                // An approval may wait for hours; the default gives up after five minutes.
                "timeout": 86_400_000
            }
        }
    });
    // OXIDE's own gate asks the user, so Claude Code may call these without asking again.
    // Everything else it would ask about in a terminal goes to the same gate.
    vec![
        "--mcp-config".into(),
        cfg.to_string(),
        "--allowedTools".into(),
        "mcp__oxide".into(),
        "--permission-prompt-tool".into(),
        format!("mcp__oxide__{PERMISSION_TOOL}"),
    ]
}

/// `-c mcp_servers.oxide.*` for Codex (streamable HTTP with a bearer token from the env).
fn codex_mcp_args(mcp: &McpAccess) -> Vec<String> {
    vec![
        "-c".into(),
        format!("mcp_servers.oxide.url={}", toml_string(&mcp.url)),
        "-c".into(),
        format!("mcp_servers.oxide.bearer_token_env_var={}", toml_string(MCP_TOKEN_ENV)),
        // `codex exec` can't ask, so it would refuse every tool; OXIDE's own gate asks instead.
        "-c".into(),
        format!("mcp_servers.oxide.default_tools_approval_mode={}", toml_string("approve")),
    ]
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Per-turn system settings JSON for Gemini CLI (`GEMINI_CLI_SYSTEM_SETTINGS_PATH`).
/// The bearer token is referenced via `$OXIDE_MCP_TOKEN` and supplied in the child env,
/// never written to disk or argv.
fn gemini_mcp_settings_json(mcp: &McpAccess) -> String {
    json!({
        "mcpServers": {
            "oxide": {
                "httpUrl": mcp.url,
                "headers": { "Authorization": format!("Bearer ${MCP_TOKEN_ENV}") },
                "trust": true
            }
        }
    })
    .to_string()
}

/// Inline JSON config for OpenCode (`OPENCODE_CONFIG_CONTENT`).
/// Expands `{env:OXIDE_MCP_TOKEN}` at load time so the token never appears in argv or on disk.
/// OpenCode cannot ask without a terminal, so what a mode would ask about is denied; its
/// commands can still go through Oxide's terminal, which does ask.
fn opencode_config_json(mcp: Option<&McpAccess>, autonomy: AutonomyMode) -> String {
    let denied: &[&str] = match autonomy {
        AutonomyMode::Ask => &["edit", "shell"],
        AutonomyMode::AutoEdit => &["shell", "external_directory"],
        AutonomyMode::FullAuto => &[],
    };
    let rules: Vec<Value> =
        denied.iter().map(|a| json!({ "action": a, "resource": "*", "effect": "deny" })).collect();
    let mut cfg = json!({ "permissions": rules });
    if let Some(mcp) = mcp {
        cfg["mcp"] = json!({
            "oxide": {
                "type": "remote",
                "url": mcp.url,
                "headers": { "Authorization": format!("Bearer {{env:{MCP_TOKEN_ENV}}}") }
            }
        });
    }
    cfg.to_string()
}

/// Accumulates streaming NDJSON events emitted by Claude, Codex, Antigravity, Gemini, and OpenCode.
#[derive(Default)]
struct CliStreamState {
    session_id: Option<String>,
    streamed_text: String,
    final_result: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    saw_json: bool,
    /// The last error the agent reported in its stream.
    error: Option<String>,
}

/// A safety net for runs nobody is watching. Real work, and approvals, may take hours.
const TURN_LIMIT: Duration = Duration::from_secs(12 * 3600);

/// Ends a CLI and everything it started. npm installs agents as `.cmd` files, so on Windows
/// the process we hold is only the shell around the real one.
async fn kill_tree(child: &mut tokio::process::Child) {
    if cfg!(windows)
        && let Some(pid) = child.id()
    {
        let _ = Command::new("taskkill.exe").quiet().args(["/PID", &pid.to_string(), "/T", "/F"]).output().await;
    }
    let _ = child.kill().await;
}

/// The readable part of an error event. Codex puts the API's JSON answer inside a string.
fn error_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(inner @ Value::Object(_)) => error_text(&inner).or_else(|| Some(s.clone())),
            _ => Some(s.clone()).filter(|s| !s.trim().is_empty()),
        },
        Value::Object(o) => o.get("error").and_then(error_text).or_else(|| o.get("message").and_then(error_text)),
        _ => None,
    }
}

/// One `agy --output-format stream-json` event: `init`, `step_update` (text deltas and tool
/// steps) or `result`.
fn parse_agy_event(
    ev: &str,
    val: &Value,
    state: &mut CliStreamState,
    tx: Option<&mpsc::UnboundedSender<DriverStreamEvent>>,
) {
    let body = val.get(ev).unwrap_or(&Value::Null);
    if let Some(id) = body.get("conversation_id").and_then(|v| v.as_str())
        && !id.is_empty()
    {
        state.session_id = Some(id.to_string());
    }
    if let Some(u) = body.get("usage") {
        if let Some(i) = u.get("input_tokens").and_then(|v| v.as_u64()) {
            state.input_tokens = state.input_tokens.max(i);
        }
        if let Some(o) = u.get("output_tokens").and_then(|v| v.as_u64()) {
            state.output_tokens = state.output_tokens.max(o);
        }
    }
    let field = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match ev {
        "step_update" => match field("step_type") {
            "agent_response" => {
                let t = field("text_delta");
                if !t.is_empty() {
                    state.streamed_text.push_str(t);
                    if let Some(tx) = tx {
                        let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                    }
                }
            }
            "tool" if matches!(field("state"), "DONE" | "ERROR") => {
                let detail = match body.get("tool_info") {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) => v.to_string(),
                    None => String::new(),
                };
                if let Some(tx) = tx {
                    let _ = tx.send(DriverStreamEvent::ToolCall {
                        tool_name: if field("tool_name").is_empty() {
                            "tool"
                        } else {
                            field("tool_name")
                        }
                        .to_string(),
                        detail: detail.chars().take(180).collect(),
                        output: String::new(),
                        duration_ms: body
                            .get("duration_seconds")
                            .and_then(|v| v.as_f64())
                            .map(|s| (s * 1000.0) as u64)
                            .unwrap_or(0),
                        ok: field("state") == "DONE",
                    });
                }
            }
            _ => {}
        },
        "result" => {
            let response = field("response").trim();
            if !response.is_empty() {
                state.final_result = Some(response.to_string());
            } else if field("status") == "ERROR" && !field("error").is_empty() {
                state.final_result = Some(format!("Antigravity error: {}", field("error")));
            }
            if state.streamed_text.is_empty()
                && let (Some(r), Some(tx)) = (&state.final_result, tx)
            {
                let _ = tx.send(DriverStreamEvent::AssistantDelta(r.clone()));
            }
        }
        _ => {}
    }
}

/// Parses one stdout line from any CLI JSON streaming mode, emitting live `DriverStreamEvent`s
/// and capturing `session_id` / `thread_id` / `conversation_id` for native resume on the next turn.
fn parse_cli_stream_line(
    line: &str,
    state: &mut CliStreamState,
    tx: Option<&mpsc::UnboundedSender<DriverStreamEvent>>,
) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        // Non-JSON line (e.g. plain text fallback): stream directly.
        if !state.streamed_text.is_empty() {
            state.streamed_text.push('\n');
        }
        state.streamed_text.push_str(line);
        if let Some(tx) = tx {
            let _ = tx.send(DriverStreamEvent::AssistantDelta(format!("{line}\n")));
        }
        return;
    };

    state.saw_json = true;

    // Capture session / thread / conversation ID across all 5 CLIs.
    for key in ["session_id", "thread_id", "conversation_id", "sessionID"] {
        if let Some(id) = val.get(key).and_then(|v| v.as_str())
            && !id.is_empty()
        {
            state.session_id = Some(id.to_string());
        }
    }

    // Capture token usage if present.
    if let Some(u) = val.get("usage") {
        if let Some(i) = u.get("input_tokens").and_then(|v| v.as_u64()) {
            state.input_tokens = state.input_tokens.max(i);
        }
        if let Some(o) = u.get("output_tokens").and_then(|v| v.as_u64()) {
            state.output_tokens = state.output_tokens.max(o);
        }
    }

    // Antigravity CLI (`agy`) tags its events with "event" instead of "type".
    if let Some(ev) = val.get("event").and_then(|v| v.as_str()) {
        parse_agy_event(ev, &val, state, tx);
        return;
    }

    let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if matches!(ev_type, "error" | "turn.failed")
        && let Some(e) = error_text(&val)
    {
        state.error = Some(e);
        return;
    }
    match ev_type {
        // Claude Code / Anthropic stream-json partial deltas
        "stream_event" => {
            if let Some(delta) = val.pointer("/event/delta") {
                if let Some(t) = delta.get("text").and_then(|v| v.as_str()) {
                    state.streamed_text.push_str(t);
                    if let Some(tx) = tx {
                        let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                    }
                } else if let Some(th) = delta.get("thinking").and_then(|v| v.as_str())
                    && let Some(tx) = tx
                {
                    let _ = tx.send(DriverStreamEvent::Thinking(th.to_string()));
                }
            }
        }
        // Claude Code / agy assistant turn blocks (tool_use + text)
        "assistant" => {
            if let Some(blocks) = val.pointer("/message/content").and_then(|v| v.as_array()) {
                for b in blocks {
                    let bt = b.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if bt == "tool_use" {
                        let name = b.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
                        let detail = b
                            .get("input")
                            .map(|v| v.to_string())
                            .unwrap_or_default()
                            .chars()
                            .take(180)
                            .collect();
                        if let Some(tx) = tx {
                            let _ = tx.send(DriverStreamEvent::ToolCall {
                                tool_name: name.to_string(),
                                detail,
                                output: String::new(),
                                duration_ms: 0,
                                ok: true,
                            });
                        }
                    } else if bt == "text"
                        && state.streamed_text.is_empty()
                        && let Some(t) = b.get("text").and_then(|v| v.as_str())
                    {
                        state.streamed_text.push_str(t);
                        if let Some(tx) = tx {
                            let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                        }
                    }
                }
            }
        }
        // Final result event (Claude, Gemini, agy)
        "result" => {
            if let Some(r) = val.get("result").and_then(|v| v.as_str())
                && !r.is_empty()
            {
                state.final_result = Some(r.to_string());
                if state.streamed_text.is_empty()
                    && let Some(tx) = tx
                {
                    let _ = tx.send(DriverStreamEvent::AssistantDelta(r.to_string()));
                }
            }
        }
        // Codex CLI `--json` items
        "item.completed" | "item.started" => {
            if let Some(item) = val.get("item") {
                let it = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match it {
                    "agent_message" if ev_type == "item.completed" => {
                        if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                            if !state.streamed_text.is_empty() {
                                state.streamed_text.push('\n');
                            }
                            state.streamed_text.push_str(t);
                            if let Some(tx) = tx {
                                let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                            }
                        }
                    }
                    "reasoning" => {
                        if let Some(t) = item.get("text").and_then(|v| v.as_str())
                            && let Some(tx) = tx
                        {
                            let _ = tx.send(DriverStreamEvent::Thinking(t.to_string()));
                        }
                    }
                    "command_execution" | "mcp_tool_call" | "file_change"
                        if ev_type == "item.completed" =>
                    {
                        let tool_name = item
                            .get("tool")
                            .or_else(|| item.get("name"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(it);
                        let detail = item
                            .get("command")
                            .or_else(|| item.get("path"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let output = item
                            .get("aggregated_output")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .chars()
                            .take(1200)
                            .collect();
                        let ok = item.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(0) == 0;
                        if let Some(tx) = tx {
                            let _ = tx.send(DriverStreamEvent::ToolCall {
                                tool_name: tool_name.to_string(),
                                detail,
                                output,
                                duration_ms: 0,
                                ok,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        // Gemini CLI `stream-json` message & tool_use events
        "message" => {
            if val.get("role").and_then(|v| v.as_str()) == Some("assistant")
                && let Some(t) = val.get("content").and_then(|v| v.as_str())
            {
                state.streamed_text.push_str(t);
                if let Some(tx) = tx {
                    let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                }
            }
        }
        "tool_use" => {
            let name = val
                .get("tool_name")
                .or_else(|| val.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("tool");
            let detail = val
                .get("parameters")
                .or_else(|| val.get("input"))
                .map(|v| v.to_string())
                .unwrap_or_default()
                .chars()
                .take(180)
                .collect();
            if let Some(tx) = tx {
                let _ = tx.send(DriverStreamEvent::ToolCall {
                    tool_name: name.to_string(),
                    detail,
                    output: String::new(),
                    duration_ms: 0,
                    ok: true,
                });
            }
        }
        // OpenCode `--format json` events (`text`, `tool_use`, `step_finish`)
        "text" => {
            if let Some(t) = val
                .pointer("/part/text")
                .or_else(|| val.get("text"))
                .and_then(|v| v.as_str())
            {
                state.streamed_text.push_str(t);
                if let Some(tx) = tx {
                    let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                }
            }
        }
        _ => {
            // Generic fallback for agy / future delta shapes (`delta`, `content`)
            if let Some(t) = val
                .get("delta")
                .and_then(|v| v.as_str())
                .or_else(|| val.get("text").and_then(|v| v.as_str()))
            {
                state.streamed_text.push_str(t);
                if let Some(tx) = tx {
                    let _ = tx.send(DriverStreamEvent::AssistantDelta(t.to_string()));
                }
            }
        }
    }
}

/// Removes a per-turn temp config file automatically when the turn finishes or is cancelled.
struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_gemini_mcp_temp_file(mcp: &McpAccess) -> OxideResult<TempFileGuard> {
    let dir = crate::extensions::default_oxide_home().join("tmp");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("gemini-mcp-{}.json", uuid::Uuid::new_v4()));
    std::fs::write(&path, gemini_mcp_settings_json(mcp))?;
    Ok(TempFileGuard(path))
}

/// Subscription / CLI-backed driver for Claude Code, Codex CLI, Gemini CLI, and OpenCode.
/// Streams stdout lines in real time and passes multi-turn context / session resume cleanly.
pub struct CliAgentDriver {
    kind: DriverKind,
    model_override: Option<String>,
    extra_env: Vec<(String, String)>,
}

impl CliAgentDriver {
    pub fn new(
        kind: DriverKind,
        model_override: Option<String>,
        extra_env: Vec<(String, String)>,
    ) -> Self {
        Self {
            kind,
            model_override: model_override.filter(|m| !m.trim().is_empty()),
            extra_env,
        }
    }

    pub(crate) fn build_prompt_with_history(req: &DriverRequest, resuming_natively: bool) -> String {
        let mut out = String::new();
        if !req.memory_context.trim().is_empty() && !resuming_natively {
            out.push_str(&req.memory_context);
            out.push_str("\n\n");
        }
        if !resuming_natively && !req.history.is_empty() {
            out.push_str("Previous conversation turns for context:\n");
            for (role, text) in history_window(&req.history, 12_000, 2_500) {
                out.push_str(&format!("[{}]: {}\n", role.to_uppercase(), text));
            }
            out.push_str("\nCurrent request:\n");
        }
        out.push_str(&req.prompt);
        out
    }

    /// What goes to the CLI's stdin: the plain prompt, or one NDJSON user message for agy.
    fn stdin_payload(&self, prompt: &str) -> String {
        match self.kind {
            DriverKind::AntigravityCli => {
                format!(
                    "{}
",
                    json!({ "event": "user", "message": { "content": prompt } })
                )
            }
            _ => prompt.to_string(),
        }
    }

    fn binary_and_args(
        &self,
        prompt: &str,
        mcp: Option<&McpAccess>,
        resume_id: Option<&str>,
        autonomy: AutonomyMode,
    ) -> (&'static str, Vec<String>, bool) {
        let resume = resume_id.filter(|s| !s.trim().is_empty());
        match self.kind {
            DriverKind::ClaudeCli => {
                let mut args = vec![
                    "-p".into(),
                    "--output-format".into(),
                    "stream-json".into(),
                    "--verbose".into(),
                    "--include-partial-messages".into(),
                ];
                if let Some(id) = resume {
                    args.push("--resume".into());
                    args.push(id.to_string());
                }
                if let Some(m) = &self.model_override {
                    args.push("--model".into());
                    args.push(m.clone());
                }
                // Always said out loud: the user's own Claude settings may default to more.
                match autonomy {
                    AutonomyMode::Ask => {
                        args.extend(["--permission-mode".into(), "default".into()])
                    }
                    AutonomyMode::AutoEdit => {
                        args.extend(["--permission-mode".into(), "acceptEdits".into()])
                    }
                    AutonomyMode::FullAuto => {
                        args.extend(["--permission-mode".into(), "bypassPermissions".into()])
                    }
                }
                if let Some(mcp) = mcp {
                    args.extend(claude_mcp_args(mcp));
                }
                ("claude", args, true)
            }
            DriverKind::CodexCli => {
                let mut args = vec!["exec".into()];
                if resume.is_some() {
                    args.push("resume".into());
                }
                args.push("--json".into());
                args.push("--skip-git-repo-check".into());
                if let Some(m) = &self.model_override {
                    args.push("-m".into());
                    args.push(m.clone());
                }
                // Said out loud in every mode, because the user's config.toml may allow more.
                // `-c` works for both `exec` and `exec resume` (`resume` has no `-s` flag).
                match autonomy {
                    AutonomyMode::Ask => args.extend([
                        "-c".into(),
                        format!("sandbox_mode={}", toml_string("read-only")),
                    ]),
                    AutonomyMode::AutoEdit => args.extend([
                        "-c".into(),
                        format!("sandbox_mode={}", toml_string("workspace-write")),
                    ]),
                    AutonomyMode::FullAuto => args.extend([
                        "-c".into(),
                        format!("sandbox_mode={}", toml_string("danger-full-access")),
                    ]),
                }
                if let Some(mcp) = mcp {
                    args.extend(codex_mcp_args(mcp));
                }
                if let Some(id) = resume {
                    args.push(id.to_string());
                }
                args.push("-".into());
                ("codex", args, true)
            }
            DriverKind::GeminiCli => {
                let mut args = vec!["-o".into(), "stream-json".into()];
                if let Some(id) = resume {
                    args.push("-r".into());
                    args.push(id.to_string());
                }
                if let Some(m) = &self.model_override {
                    args.push("-m".into());
                    args.push(m.clone());
                }
                // Without a terminal, Gemini refuses whatever its mode would ask about.
                let mode = match autonomy {
                    AutonomyMode::Ask => "default",
                    AutonomyMode::AutoEdit => "auto_edit",
                    AutonomyMode::FullAuto => "yolo",
                };
                args.extend(["--approval-mode".into(), mode.into()]);
                if mcp.is_some() {
                    args.push("--allowed-mcp-server-names".into());
                    args.push("oxide".into());
                }
                args.push("-p".into());
                args.push(String::new());
                ("gemini", args, true)
            }
            DriverKind::AntigravityCli => {
                // The prompt goes over stdin as one NDJSON message (see `stdin_payload`), so it never
                // lands in argv. `-p` would take the next argument as the prompt.
                let mut args = vec![
                    "--input-format".into(),
                    "stream-json".into(),
                    "--output-format".into(),
                    "stream-json".into(),
                ];
                if let Some(id) = resume {
                    args.push("--conversation".into());
                    args.push(id.to_string());
                }
                if let Some(m) = &self.model_override
                    && m != "default"
                {
                    args.push("--model".into());
                    args.push(m.clone());
                }
                // Headless agy auto-denies anything that needs review.
                match autonomy {
                    AutonomyMode::Ask => {}
                    AutonomyMode::AutoEdit => args.extend(["--mode".into(), "accept-edits".into()]),
                    AutonomyMode::FullAuto => args.push("--dangerously-skip-permissions".into()),
                }
                // agy's `--settings` has no MCP key and `agy mcp add` is permanent, so agy runs with
                // its own built-in browser and terminal tools instead of OXIDE's MCP server.
                ("agy", args, true)
            }
            DriverKind::OpenCodeCli => {
                let mut args = vec!["run".into(), "--format".into(), "json".into()];
                if let Some(id) = resume {
                    args.push("--session".into());
                    args.push(id.to_string());
                }
                // `--auto` never overrides a deny; what this mode denies is in the config that
                // goes with it (see `opencode_config_json`). The shared background service would
                // not see that config, hence `--standalone`.
                args.push("--standalone".into());
                args.push("--auto".into());
                if let Some(m) = &self.model_override
                    && m != "opencode-default"
                {
                    args.push("-m".into());
                    args.push(m.clone());
                }
                ("opencode", args, true)
            }
            _ => ("echo", vec![prompt.to_string()], false),
        }
    }
}

#[async_trait]
impl AgentDriver for CliAgentDriver {
    fn kind(&self) -> DriverKind {
        self.kind.clone()
    }

    async fn execute(
        &self,
        req: DriverRequest,
        stream_tx: Option<mpsc::UnboundedSender<DriverStreamEvent>>,
        cancel: CancellationToken,
    ) -> OxideResult<DriverResponse> {
        let resume_id = req.cli_session_id.as_deref().filter(|s| !s.trim().is_empty());
        let mut full_prompt = Self::build_prompt_with_history(&req, resume_id.is_some());
        let mcp = req.mcp.as_ref().filter(|_| {
            matches!(
                self.kind,
                DriverKind::ClaudeCli
                    | DriverKind::CodexCli
                    | DriverKind::GeminiCli
                    | DriverKind::OpenCodeCli
            )
        });
        if mcp.is_some() {
            full_prompt.push_str(MCP_PROMPT_NOTE);
        }
        let rules = req.system_rules.as_deref().filter(|r| !r.trim().is_empty());
        if let Some(r) = rules.filter(|_| self.kind != DriverKind::ClaudeCli && resume_id.is_none()) {
            full_prompt = with_assistant_rules(r, &full_prompt);
        }
        let (bin, mut args, pipe_stdin) =
            self.binary_and_args(&full_prompt, mcp, resume_id, req.autonomy);
        let resolved = resolve_cli_binary(bin).ok_or_else(|| OxideError::Driver {
            driver: self.kind.display_name().into(),
            message: format!("could not find `{bin}` on PATH (checked .exe/.cmd/.bat)"),
        })?;

        if let Some(r) = rules.filter(|_| self.kind == DriverKind::ClaudeCli) {
            // A multi-line argument does not survive cmd.exe (npm .cmd shims), so there
            // the instructions ride in the piped prompt instead, like the other CLIs.
            if !is_batch_file(&resolved) {
                args.extend(["--append-system-prompt".into(), r.to_string()]);
            } else if resume_id.is_none() {
                full_prompt = with_assistant_rules(r, &full_prompt);
            }
        }
        let mut cmd = build_cli_command(&resolved, &args);
        cmd.current_dir(&req.repo_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in &self.extra_env {
            if !v.trim().is_empty() {
                cmd.env(k, v);
            }
        }
        if self.kind == DriverKind::OpenCodeCli {
            cmd.env("OPENCODE_CONFIG_CONTENT", opencode_config_json(mcp, req.autonomy));
        }
        let _temp_guard: Option<TempFileGuard> = if let Some(mcp) = mcp {
            cmd.env(MCP_TOKEN_ENV, &mcp.token);
            match self.kind {
                DriverKind::GeminiCli => {
                    let guard = write_gemini_mcp_temp_file(mcp)?;
                    cmd.env("GEMINI_CLI_SYSTEM_SETTINGS_PATH", &guard.0);
                    Some(guard)
                }
                _ => None,
            }
        } else {
            None
        };
        if pipe_stdin {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }

        let mut child = cmd.spawn().map_err(|e| OxideError::Driver {
            driver: self.kind.display_name().into(),
            message: format!("failed to spawn `{}`: {e}", resolved.display()),
        })?;

        if pipe_stdin && let Some(mut stdin) = child.stdin.take() {
            let _ = stdin
                .write_all(self.stdin_payload(&full_prompt).as_bytes())
                .await;
            let _ = stdin.shutdown().await;
        }

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let tx_clone = stream_tx.clone();
        let stdout_task = tokio::spawn(async move {
            let mut st = CliStreamState::default();
            if let Some(out) = stdout_pipe {
                let mut reader = BufReader::new(out).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    parse_cli_stream_line(&line, &mut st, tx_clone.as_ref());
                }
            }
            st
        });

        let stderr_task = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(err) = stderr_pipe {
                let mut reader = BufReader::new(err).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    if !collected.is_empty() {
                        collected.push('\n');
                    }
                    collected.push_str(&line);
                }
            }
            collected
        });

        let status = tokio::select! {
            _ = cancel.cancelled() => {
                kill_tree(&mut child).await;
                return Err(OxideError::Cancelled);
            }
            res = tokio::time::timeout(TURN_LIMIT, child.wait()) => {
                match res {
                    Ok(Ok(s)) => s,
                    Ok(Err(e)) => {
                        return Err(OxideError::Driver {
                            driver: self.kind.display_name().into(),
                            message: format!("failed waiting on `{}`: {e}", resolved.display()),
                        });
                    }
                    Err(_) => {
                        kill_tree(&mut child).await;
                        return Err(OxideError::Driver {
                            driver: self.kind.display_name().into(),
                            message: "stopped after running for 12 hours".into(),
                        });
                    }
                }
            }
        };

        let parsed_stream = stdout_task.await.unwrap_or_default();
        let stderr = stderr_task.await.unwrap_or_default().trim().to_string();

        let reply_raw = if !parsed_stream.streamed_text.trim().is_empty() {
            parsed_stream.streamed_text.trim().to_string()
        } else {
            parsed_stream.final_result.unwrap_or_default().trim().to_string()
        };

        if !status.success() {
            // What the agent itself reported says more than its log output.
            let detail = [parsed_stream.error.as_deref().unwrap_or(""), &stderr, &reply_raw]
                .into_iter()
                .find(|s| !s.trim().is_empty())
                .map_or_else(|| format!("it stopped with code {}", status.code().unwrap_or(-1)), str::to_string);
            return Err(OxideError::Driver { driver: self.kind.display_name().into(), message: detail });
        }
        if reply_raw.is_empty()
            && let Some(message) = parsed_stream.error
        {
            return Err(OxideError::Driver { driver: self.kind.display_name().into(), message });
        }

        let output_tokens = if parsed_stream.output_tokens > 0 {
            parsed_stream.output_tokens
        } else {
            (reply_raw.len() / 4) as u64
        };
        let input_tokens = if parsed_stream.input_tokens > 0 {
            parsed_stream.input_tokens
        } else {
            (full_prompt.len() / 4) as u64
        };
        Ok(DriverResponse {
            reasoning_summary: Some(format!(
                "Streamed via `{}`{}.",
                resolved.display(),
                if resume_id.is_some() { " (native resume)" } else { "" }
            )),
            reply_text: if reply_raw.is_empty() {
                format!("`{bin}` completed with no stdout output.")
            } else {
                reply_raw
            },
            input_tokens,
            output_tokens,
            estimated_usd: 0.0,
            cli_session_id: parsed_stream.session_id.or(req.cli_session_id),
        })
    }
}

/// Direct HTTP driver for Groq, OpenAI-compatible cloud APIs, and local GPU servers (vLLM/Ollama)
/// featuring multi-turn memory AND a native Rust agentic tool-calling loop!
pub struct OpenAiCompatDriver {
    kind: DriverKind,
    base_url: String,
    api_key: Option<String>,
    api_key_env: Option<String>,
    client: reqwest::Client,
}

impl OpenAiCompatDriver {
    pub fn groq(api_key: Option<String>) -> Self {
        Self {
            kind: DriverKind::GroqApi,
            base_url: "https://api.groq.com/openai/v1".into(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            api_key_env: Some("GROQ_API_KEY".into()),
            client: reqwest::Client::new(),
        }
    }

    pub fn local_server(base_url: impl Into<String>) -> Self {
        Self {
            kind: DriverKind::LocalServer,
            base_url: base_url.into(),
            api_key: None,
            api_key_env: None,
            client: reqwest::Client::new(),
        }
    }

    pub fn custom(
        base_url: impl Into<String>,
        api_key: Option<String>,
        api_key_env: Option<String>,
    ) -> Self {
        Self {
            kind: DriverKind::OpenAiCompatible,
            base_url: base_url.into(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            api_key_env,
            client: reqwest::Client::new(),
        }
    }
}

#[derive(Deserialize)]
struct ChatResp {
    choices: Vec<ChatChoice>,
    usage: Option<ChatUsage>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatRespMsg,
}

#[derive(Deserialize)]
struct ChatRespMsg {
    content: Option<String>,
    tool_calls: Option<Vec<ToolCallItem>>,
}

#[derive(Deserialize, Serialize, Clone)]
struct ToolCallItem {
    id: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    function: ToolCallFunction,
}

#[derive(Deserialize, Serialize, Clone)]
struct ToolCallFunction {
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
struct ChatUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

fn native_tool_definitions() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "list_files",
                "description": "List files and subdirectories in the project workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative path inside repo (default '.')" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a text file from the workspace (up to 24KB).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative path to file" }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Create or overwrite a text file inside the workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative path to file" },
                        "content": { "type": "string", "description": "Full file contents" }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_files",
                "description": "Search for a text substring across workspace source files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Case-insensitive search text" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Run a shell command inside the workspace directory.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "Command to execute" }
                    },
                    "required": ["command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "browser_open",
                "description": "Open a web page in the agent browser (a separate headless browser the user can watch). Returns the page title and URL; call browser_read to get its text.",
                "parameters": {
                    "type": "object",
                    "properties": { "url": { "type": "string", "description": "http(s) URL or host, e.g. localhost:3000" } },
                    "required": ["url"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "browser_read",
                "description": "Read the visible text of the page open in the agent browser.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "browser_click",
                "description": "Click an element in the agent browser, by CSS selector or by its visible text (link or button label).",
                "parameters": {
                    "type": "object",
                    "properties": { "target": { "type": "string", "description": "CSS selector or visible text" } },
                    "required": ["target"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "browser_type",
                "description": "Type text in the agent browser: into `target` (CSS selector or label) if given, else the focused field. `submit` presses Enter afterwards.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "target": { "type": "string" },
                        "submit": { "type": "boolean" }
                    },
                    "required": ["text"]
                }
            }
        }
    ])
}

/// Which tools ask the user first, per autonomy mode. Shared by the API drivers' tool loop
/// and the OXIDE MCP server the CLI drivers use.
pub fn tool_gate(autonomy: AutonomyMode, tool: &str) -> Option<GateKind> {
    match (autonomy, tool) {
        (AutonomyMode::Ask, "write_file") => Some(GateKind::FileWrite),
        (AutonomyMode::Ask | AutonomyMode::AutoEdit, "run_command" | "terminal_run") => Some(GateKind::ShellCommand),
        // Reading is free; acting on pages (opening, clicking, typing) asks first.
        (AutonomyMode::Ask | AutonomyMode::AutoEdit, "browser_open" | "browser_click" | "browser_type") => {
            Some(GateKind::BrowserAction)
        }
        // Seeing the screen was allowed by arming; acting on it asks each time.
        (AutonomyMode::Ask | AutonomyMode::AutoEdit, "pc_click" | "pc_type" | "pc_key" | "pc_scroll") => {
            Some(GateKind::PcControl)
        }
        // External MCP server tools go through the Execution Gate in Ask and AutoEdit modes.
        (AutonomyMode::Ask | AutonomyMode::AutoEdit, name) if name.starts_with("mcp__") => {
            Some(GateKind::McpTool)
        }
        _ => None,
    }
}

/// Browser tools (and PC tools when `with_pc`), in OpenAI function format.
pub fn agent_tool_definitions(with_pc: bool) -> Vec<Value> {
    let mut out: Vec<Value> = native_tool_definitions()
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t.pointer("/function/name").and_then(|n| n.as_str()).is_some_and(|n| n.starts_with("browser_")))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if with_pc && let Some(pc) = pc_tool_definitions().as_array() {
        out.extend(pc.iter().cloned());
    }
    out
}

/// Runs a browser or PC tool: (detail, output, ok, screenshot as base64 JPEG).
pub async fn run_agent_tool(
    browser: Option<&Arc<crate::browser::AgentBrowser>>,
    pc: Option<&Arc<crate::pc::PcControl>>,
    name: &str,
    args_json: &str,
) -> (String, String, bool, Option<String>) {
    if name.starts_with("pc_") {
        execute_pc_tool(pc, name, args_json).await
    } else if name.starts_with("browser_") {
        let (d, o, ok) = execute_browser_tool(browser, name, args_json).await;
        (d, o, ok, None)
    } else {
        (name.into(), format!("unknown tool {name}"), false, None)
    }
}

/// The `pc_*` tools. Offered to the model only while PC control is armed.
fn pc_tool_definitions() -> Value {
    let xy = json!({
        "x": { "type": "number", "description": "x in screenshot pixels" },
        "y": { "type": "number", "description": "y in screenshot pixels" }
    });
    json!([
        {
            "type": "function",
            "function": {
                "name": "pc_screenshot",
                "description": "See the user's primary screen. Returns its size; the image is attached after the tool results (needs a vision model). Coordinates for the other pc_* tools are pixels of this image.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pc_windows",
                "description": "List the open windows (title, app, focused, position and size in screenshot pixels). Works with any model.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pc_click",
                "description": "Click on the user's screen.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": xy["x"], "y": xy["y"],
                        "button": { "type": "string", "enum": ["left", "right", "middle"] },
                        "double": { "type": "boolean" }
                    },
                    "required": ["x", "y"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pc_type",
                "description": "Type text into whatever has keyboard focus on the user's PC.",
                "parameters": {
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pc_key",
                "description": "Press a key or combo on the user's PC, e.g. enter, esc, tab, ctrl+s, alt+tab, ctrl+shift+t, win.",
                "parameters": {
                    "type": "object",
                    "properties": { "combo": { "type": "string" } },
                    "required": ["combo"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pc_scroll",
                "description": "Scroll the mouse wheel by notches (positive = down), optionally at x, y.",
                "parameters": {
                    "type": "object",
                    "properties": { "dy": { "type": "integer" }, "x": xy["x"], "y": xy["y"] },
                    "required": ["dy"]
                }
            }
        }
    ])
}

/// Runs a `pc_*` tool: (detail, output, ok, screenshot as base64 JPEG).
async fn execute_pc_tool(
    pc: Option<&Arc<crate::pc::PcControl>>,
    name: &str,
    args_json: &str,
) -> (String, String, bool, Option<String>) {
    let Some(pc) = pc else {
        return (name.into(), "PC control is not available here.".into(), false, None);
    };
    let args: Value = serde_json::from_str(args_json).unwrap_or_else(|_| json!({}));
    let num = |k: &str| args.get(k).and_then(|v| v.as_f64());
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let res = match name {
        "pc_screenshot" => {
            return match pc.screenshot().await {
                Ok(shot) => (
                    format!("{}x{}", shot.width, shot.height),
                    format!(
                        "Screenshot taken: {}x{} pixels (screen {}x{}). The image is attached below.",
                        shot.width, shot.height, shot.screen_width, shot.screen_height
                    ),
                    true,
                    Some(shot.jpeg_b64),
                ),
                Err(e) => (name.into(), e.to_string(), false, None),
            };
        }
        "pc_windows" => pc.windows().await.map(|w| {
            let lines: Vec<String> = w
                .iter()
                .map(|w| {
                    format!(
                        "{}{} [{}] at {},{} size {}x{}{}",
                        if w.focused { "* " } else { "" },
                        w.title,
                        w.app,
                        w.x,
                        w.y,
                        w.width,
                        w.height,
                        if w.minimized { " (minimized)" } else { "" }
                    )
                })
                .collect();
            (format!("{} windows", w.len()), lines.join("\n"))
        }),
        "pc_click" => match (num("x"), num("y")) {
            (Some(x), Some(y)) => {
                let double = args.get("double").and_then(|v| v.as_bool()).unwrap_or(false);
                pc.click(x, y, &s("button"), double).await.map(|m| (format!("{x:.0},{y:.0}"), m))
            }
            _ => Err(crate::pc::PcError::Other("pc_click needs x and y".into())),
        },
        "pc_type" => {
            let text = s("text");
            pc.type_text(&text).await.map(|m| (crate::import::truncate_chars(&text, 60), m))
        }
        "pc_key" => pc.key(&s("combo")).await.map(|m| (s("combo"), m)),
        "pc_scroll" => {
            let dy = args.get("dy").and_then(|v| v.as_i64()).unwrap_or(3) as i32;
            let at = num("x").zip(num("y"));
            pc.scroll(dy, at).await.map(|m| (dy.to_string(), m))
        }
        _ => return (name.into(), format!("unknown tool {name}"), false, None),
    };
    match res {
        Ok((detail, output)) => (detail, output, true, None),
        Err(e) => (name.into(), e.to_string(), false, None),
    }
}

/// Runs a `browser_*` tool. Returns (detail, output, ok) like `execute_native_tool`.
async fn execute_browser_tool(
    browser: Option<&Arc<crate::browser::AgentBrowser>>,
    name: &str,
    args_json: &str,
) -> (String, String, bool) {
    let Some(b) = browser else {
        return (name.into(), "The agent browser is not available here.".into(), false);
    };
    let args: Value = serde_json::from_str(args_json).unwrap_or_else(|_| json!({}));
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let res = match name {
        "browser_open" => b
            .navigate(&s("url"))
            .await
            .map(|(url, title)| (url.clone(), format!("Opened \"{title}\" ({url}). Use browser_read for its text."))),
        "browser_read" => b.read_text().await.map(|t| ("page text".to_string(), t)),
        "browser_click" => b.click(&s("target")).await.map(|m| (s("target"), m)),
        "browser_type" => {
            let target = s("target");
            let submit = args.get("submit").and_then(|v| v.as_bool()).unwrap_or(false);
            b.type_text(Some(target.as_str()).filter(|t| !t.is_empty()), &s("text"), submit)
                .await
                .map(|m| (target.clone(), m))
        }
        _ => return (name.into(), format!("unknown tool {name}"), false),
    };
    match res {
        Ok((detail, output)) => (detail, output, true),
        Err(e) => (name.into(), e.to_string(), false),
    }
}

/// Safely resolves a path inside `repo_root`, rejecting `..` escapes outside the workspace.
fn safe_workspace_path(repo_root: &Path, rel: &str) -> Result<PathBuf, String> {
    let clean = rel.trim();
    if clean.is_empty() || clean == "." {
        return Ok(repo_root.to_path_buf());
    }
    let candidate = if Path::new(clean).is_absolute() {
        PathBuf::from(clean)
    } else {
        repo_root.join(clean)
    };
    let root_canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    if let Ok(cand_canon) = std::fs::canonicalize(&candidate) {
        if !cand_canon.starts_with(&root_canon) {
            return Err(format!("path escapes workspace root: {rel}"));
        }
        return Ok(cand_canon);
    }
    // For new files, verify parent is inside root
    if let Some(parent) = candidate.parent()
        && let Ok(parent_canon) = std::fs::canonicalize(parent)
        && !parent_canon.starts_with(&root_canon)
    {
        return Err(format!("path escapes workspace root: {rel}"));
    }
    Ok(candidate)
}

async fn execute_native_tool(repo_root: &Path, name: &str, args_json: &str) -> (String, String, bool) {
    let args: Value = serde_json::from_str(args_json).unwrap_or_else(|_| json!({}));
    match name {
        "list_files" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            match safe_workspace_path(repo_root, rel) {
                Ok(dir) => match std::fs::read_dir(&dir) {
                    Ok(entries) => {
                        let mut names: Vec<String> = entries
                            .flatten()
                            .filter_map(|e| {
                                let n = e.file_name().to_string_lossy().to_string();
                                if n == ".git" || n == "target" || n == "node_modules" {
                                    return None;
                                }
                                let is_dir = e.metadata().map(|m| m.is_dir()).unwrap_or(false);
                                Some(if is_dir { format!("{n}/") } else { n })
                            })
                            .collect();
                        names.sort();
                        (format!("listed {rel}"), names.join("\n"), true)
                    }
                    Err(e) => (format!("list_files {rel}"), e.to_string(), false),
                },
                Err(e) => (format!("list_files {rel}"), e, false),
            }
        }
        "read_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            match safe_workspace_path(repo_root, rel) {
                Ok(p) => match std::fs::read(&p) {
                    Ok(bytes) => {
                        let slice = if bytes.len() > 24_576 { &bytes[..24_576] } else { &bytes[..] };
                        (
                            format!("read {rel} ({} bytes)", bytes.len()),
                            String::from_utf8_lossy(slice).to_string(),
                            true,
                        )
                    }
                    Err(e) => (format!("read {rel}"), e.to_string(), false),
                },
                Err(e) => (format!("read {rel}"), e, false),
            }
        }
        "write_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            match safe_workspace_path(repo_root, rel) {
                Ok(p) => {
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match std::fs::write(&p, content) {
                        Ok(()) => (
                            format!("wrote {rel} ({} bytes)", content.len()),
                            "ok".into(),
                            true,
                        ),
                        Err(e) => (format!("write {rel}"), e.to_string(), false),
                    }
                }
                Err(e) => (format!("write {rel}"), e, false),
            }
        }
        "search_files" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            let mut hits = Vec::new();
            let mut stack = vec![repo_root.to_path_buf()];
            while let Some(dir) = stack.pop() {
                if hits.len() >= 40 {
                    break;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name == ".git" || name == "target" || name == "node_modules" {
                        continue;
                    }
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if let Ok(text) = std::fs::read_to_string(&path) {
                        for (idx, line) in text.lines().enumerate() {
                            if line.to_lowercase().contains(&query) {
                                let rel = path.strip_prefix(repo_root).unwrap_or(&path);
                                hits.push(format!("{}:{}: {}", rel.display(), idx + 1, line.trim()));
                                if hits.len() >= 40 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            (
                format!("search `{query}` ({} hits)", hits.len()),
                if hits.is_empty() { "no matches".into() } else { hits.join("\n") },
                true,
            )
        }
        "run_command" => {
            let command = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("powershell.exe").quiet();
                c.args(["-NoProfile", "-Command", command]);
                c
            } else {
                let mut c = Command::new("sh").quiet();
                c.args(["-c", command]);
                c
            };
            cmd.current_dir(repo_root).kill_on_drop(true);
            match tokio::time::timeout(Duration::from_secs(600), cmd.output()).await {
                Ok(Ok(out)) => {
                    let combined = format!(
                        "{}{}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                    let truncated: String = combined.chars().take(8000).collect();
                    (
                        format!("$ {command} (exit {:?})", out.status.code()),
                        truncated,
                        out.status.success(),
                    )
                }
                Ok(Err(e)) => (format!("$ {command}"), e.to_string(), false),
                Err(_) => (format!("$ {command}"), "stopped after 10 minutes".into(), false),
            }
        }
        other => (format!("unknown tool {other}"), "unsupported tool".into(), false),
    }
}

#[async_trait]
impl AgentDriver for OpenAiCompatDriver {
    fn kind(&self) -> DriverKind {
        self.kind.clone()
    }

    async fn execute(
        &self,
        req: DriverRequest,
        stream_tx: Option<mpsc::UnboundedSender<DriverStreamEvent>>,
        cancel: CancellationToken,
    ) -> OxideResult<DriverResponse> {
        let endpoint = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let system_prompt = format!(
            "You are OXIDE, an expert Rust coding agent operating in workspace `{}`. Use the provided tools when you need to inspect or edit files or run commands. Be concise.\n{}\n{}",
            req.repo_path,
            req.system_rules.as_deref().unwrap_or(""),
            req.memory_context
        );

        let mut messages: Vec<Value> = vec![json!({ "role": "system", "content": system_prompt })];
        for (role, text) in history_window(&req.history, 24_000, 4_000) {
            messages.push(json!({ "role": role, "content": text }));
        }
        messages.push(json!({ "role": "user", "content": req.prompt }));

        let auth_key = if let Some(key) = &self.api_key {
            Some(key.clone())
        } else if let Some(env_name) = &self.api_key_env {
            let key = std::env::var(env_name).map_err(|_| OxideError::Driver {
                driver: self.kind.display_name().into(),
                message: format!(
                    "missing API key: set it in [CFG] -> 00 / API KEYS & MODELS (or env `{env_name}`)"
                ),
            })?;
            Some(key)
        } else {
            None
        };

        let mut tools = native_tool_definitions();
        if let (Some(pc), Some(list)) = (&req.pc, tools.as_array_mut())
            && pc.is_armed()
            && let Some(pc_tools) = pc_tool_definitions().as_array()
        {
            list.extend(pc_tools.iter().cloned());
        }
        // Discover tools from enabled external MCP servers (stdio + HTTP) so API drivers can call them.
        let mut mcp_tool_map: std::collections::HashMap<String, (McpServerConfig, String)> =
            std::collections::HashMap::new();
        for srv in &req.external_mcps {
            if !srv.enabled {
                continue;
            }
            if let Ok(discovered) = crate::mcp::list_server_tools(srv).await {
                for t in discovered {
                    if let Some(list) = tools.as_array_mut() {
                        list.push(crate::mcp::to_openai_tool_def(&t));
                    }
                    mcp_tool_map.insert(t.qualified_name, (srv.clone(), t.tool_name));
                }
            }
        }
        let repo_root = PathBuf::from(&req.repo_path);
        let mut total_in = 0u64;
        let mut total_out = 0u64;
        let mut tool_steps = 0usize;

        let mut last_shot: Option<usize> = None;
        // Native Rust agentic tool-calling loop (up to 8 tool iterations per turn)
        for step in 0..8 {
            if let Some(tx) = &stream_tx {
                let _ = tx.send(DriverStreamEvent::Thinking(format!(
                    "Step {}: querying {} ({})...",
                    step + 1,
                    self.kind.display_name(),
                    req.model
                )));
            }

            let body = json!({
                "model": req.model,
                "messages": messages,
                "tools": tools,
                "tool_choice": "auto",
                "temperature": 0.2
            });

            let mut http = self.client.post(&endpoint).json(&body);
            if let Some(k) = &auth_key {
                http = http.bearer_auth(k);
            }

            let resp = tokio::select! {
                _ = cancel.cancelled() => return Err(OxideError::Cancelled),
                res = http.send() => res?,
            };

            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(OxideError::Driver {
                    driver: self.kind.display_name().into(),
                    message: format!("HTTP {status}: {text}"),
                });
            }

            let parsed: ChatResp = resp.json().await?;
            if let Some(u) = parsed.usage {
                total_in += u.prompt_tokens.unwrap_or(0);
                total_out += u.completion_tokens.unwrap_or(0);
            }

            let Some(choice) = parsed.choices.into_iter().next() else {
                break;
            };
            let msg = choice.message;

            if let Some(calls) = msg.tool_calls
                && !calls.is_empty()
            {
                messages.push(json!({
                    "role": "assistant",
                    "content": msg.content,
                    "tool_calls": calls
                }));

                let mut screenshot: Option<String> = None;
                for call in calls {
                    tool_steps += 1;

                    // Live Execution Gate check based on AutonomyMode
                    let needs_gate = tool_gate(req.autonomy, &call.function.name);
                    if let (Some(gate_kind), Some(checker)) = (needs_gate, &req.gate_checker) {
                        let summary = format!("{}: {}", call.function.name, call.function.arguments);
                        let decision = tokio::select! {
                            _ = cancel.cancelled() => return Err(OxideError::Cancelled),
                            res = checker(gate_kind, summary, call.function.arguments.clone()) => res?,
                        };
                        if decision == ApprovalDecision::Deny {
                            let denied_msg = "Action denied by user at Execution Gate.".to_string();
                            if let Some(tx) = &stream_tx {
                                let _ = tx.send(DriverStreamEvent::ToolCall {
                                    tool_name: call.function.name.clone(),
                                    detail: "denied by user".into(),
                                    output: denied_msg.clone(),
                                    duration_ms: 0,
                                    ok: false,
                                });
                            }
                            messages.push(json!({
                                "role": "tool",
                                "tool_call_id": call.id,
                                "content": denied_msg
                            }));
                            continue;
                        }
                    }

                    let t0 = Instant::now();
                    let (detail, output, ok) = if call.function.name.starts_with("pc_") {
                        let (d, o, ok, shot) =
                            execute_pc_tool(req.pc.as_ref(), &call.function.name, &call.function.arguments)
                                .await;
                        if shot.is_some() {
                            screenshot = shot;
                        }
                        (d, o, ok)
                    } else if call.function.name.starts_with("browser_") {
                        execute_browser_tool(
                            req.browser.as_ref(),
                            &call.function.name,
                            &call.function.arguments,
                        )
                        .await
                    } else if let Some((srv, raw_tool)) = mcp_tool_map.get(&call.function.name) {
                        let args_val: Value =
                            serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
                        match crate::mcp::call_server_tool(srv, raw_tool, args_val).await {
                            Ok(res) => {
                                if res.image_jpeg_b64.is_some() {
                                    screenshot = res.image_jpeg_b64;
                                }
                                (format!("mcp:{}:{}", srv.name, raw_tool), res.text, res.ok)
                            }
                            Err(e) => (format!("mcp:{}:{}", srv.name, raw_tool), e, false),
                        }
                    } else {
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(OxideError::Cancelled),
                            r = execute_native_tool(&repo_root, &call.function.name, &call.function.arguments) => r,
                        }
                    };
                    let dur = t0.elapsed().as_millis() as u64;
                    if let Some(tx) = &stream_tx {
                        let _ = tx.send(DriverStreamEvent::ToolCall {
                            tool_name: call.function.name.clone(),
                            detail,
                            output: output.clone(),
                            duration_ms: dur,
                            ok,
                        });
                    }
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": output
                    }));
                }
                // Tool results are text-only, so the latest screenshot follows as an image
                // message. Older screenshots are dropped to keep the request small.
                if let Some(jpeg) = screenshot.take() {
                    if let Some(old) = last_shot.take().and_then(|i| messages.get_mut(i)) {
                        *old = json!({ "role": "user", "content": "(earlier screenshot removed)" });
                    }
                    last_shot = Some(messages.len());
                    messages.push(json!({
                        "role": "user",
                        "content": [
                            { "type": "text", "text": "Screenshot from pc_screenshot:" },
                            { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{jpeg}") } }
                        ]
                    }));
                }
                continue;
            }

            let text = msg.content.unwrap_or_else(|| "(empty model response)".into());
            if let Some(tx) = &stream_tx {
                let _ = tx.send(DriverStreamEvent::AssistantDelta(text.clone()));
            }
            let usd = if self.kind == DriverKind::LocalServer {
                0.0
            } else {
                (total_in as f64 * 0.00000059) + (total_out as f64 * 0.00000079)
            };
            return Ok(DriverResponse {
                reasoning_summary: Some(format!(
                    "Completed via {} ({tool_steps} native tool calls).",
                    self.base_url
                )),
                reply_text: text,
                input_tokens: total_in,
                output_tokens: total_out,
                estimated_usd: usd,
                cli_session_id: None,
            });
        }

        Ok(DriverResponse {
            reasoning_summary: Some(format!("Reached max tool iterations ({tool_steps} calls).")),
            reply_text: "Completed tool execution steps.".into(),
            input_tokens: total_in,
            output_tokens: total_out,
            estimated_usd: 0.0,
            cli_session_id: None,
        })
    }
}

/// Deterministic built-in simulation driver for offline demos & zero-flake integration tests.
pub struct MockAgentDriver {
    pub delay_ms: u64,
}

impl Default for MockAgentDriver {
    fn default() -> Self {
        Self { delay_ms: 80 }
    }
}

#[async_trait]
impl AgentDriver for MockAgentDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::Mock
    }

    async fn execute(
        &self,
        req: DriverRequest,
        stream_tx: Option<mpsc::UnboundedSender<DriverStreamEvent>>,
        cancel: CancellationToken,
    ) -> OxideResult<DriverResponse> {
        tokio::select! {
            _ = cancel.cancelled() => return Err(OxideError::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(self.delay_ms)) => {}
        }

        let reply = format!(
            "[OXIDE Sim] Processed instruction: `{}` (history: {} prior msgs). Prepared changes in isolated worktree and saved a rewind checkpoint.",
            req.prompt,
            req.history.len()
        );
        if let Some(tx) = &stream_tx {
            let _ = tx.send(DriverStreamEvent::AssistantDelta(reply.clone()));
        }
        Ok(DriverResponse {
            reasoning_summary: Some(format!(
                "Analyzed workspace `{}` with {} prior history messages.",
                req.repo_path,
                req.history.len()
            )),
            reply_text: reply,
            input_tokens: ((req.prompt.len() / 4) as u64).max(32),
            output_tokens: 96,
            estimated_usd: 0.0,
            cli_session_id: None,
        })
    }
}

/// Generates a concise 3-5 word session title using an LLM (Groq/OpenAI/Local if configured)
/// with a fast smart keyword fallback so chats are never named raw user prompts.
pub async fn generate_session_title(
    prompt: &str,
    reply: &str,
    cfg: &ProviderSettings,
) -> String {
    let endpoint_and_key: Option<(String, Option<String>, String)> =
        if !cfg.groq_api_key.trim().is_empty() {
            Some((
                "https://api.groq.com/openai/v1/chat/completions".into(),
                Some(cfg.groq_api_key.clone()),
                "llama-3.1-8b-instant".into(),
            ))
        } else if !cfg.openai_api_key.trim().is_empty() {
            Some((
                format!("{}/chat/completions", cfg.openai_base_url.trim_end_matches('/')),
                Some(cfg.openai_api_key.clone()),
                "gpt-4.1-mini".into(),
            ))
        } else {
            None
        };

    if let Some((url, key, model)) = endpoint_and_key {
        let client = reqwest::Client::new();
        let body = json!({
            "model": model,
            "temperature": 0.2,
            "max_tokens": 20,
            "messages": [
                {
                    "role": "system",
                    "content": "Return ONLY a concise 2 to 5 word title (sentence case, no quotes, no punctuation) summarizing this coding chat."
                },
                {
                    "role": "user",
                    "content": format!("User: {}\nAssistant: {}", prompt.chars().take(280).collect::<String>(), reply.chars().take(240).collect::<String>())
                }
            ]
        });
        let mut req = client.post(url).json(&body);
        if let Some(k) = key {
            req = req.bearer_auth(k);
        }
        if let Ok(Ok(resp)) = tokio::time::timeout(Duration::from_secs(6), req.send()).await
            && resp.status().is_success()
            && let Ok(parsed) = resp.json::<ChatResp>().await
            && let Some(raw) = parsed.choices.first().and_then(|c| c.message.content.as_deref())
        {
            let cleaned = raw
                .trim()
                .trim_matches(|c: char| c == '"' || c == '\'' || c == '.' || c == '#')
                .trim();
            if !cleaned.is_empty() && cleaned.len() <= 48 {
                return cleaned.to_string();
            }
        }
    }

    smart_fallback_title(prompt)
}

/// The start of the first line of the prompt, cut at a word.
fn smart_fallback_title(prompt: &str) -> String {
    const MAX: usize = 48;
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line = line.trim_start_matches(['#', '-', '*', '/', ' ']).trim_end_matches(['.', ':', ',', ' ']);
    if line.is_empty() {
        return "New chat".into();
    }
    if line.chars().count() <= MAX {
        return line.to_string();
    }
    let head: String = line.chars().take(MAX).collect();
    let cut = head.rfind(' ').filter(|i| *i > MAX / 2).unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end())
}

/// The most recent history that fits in `budget` characters, oldest first, each message
/// cut to `per_message` characters. Lets a driver pick up a long (or imported) chat with
/// as much recent context as fits instead of a fixed handful of turns.
pub fn history_window(
    history: &[HistoryMessage],
    budget: usize,
    per_message: usize,
) -> Vec<(String, String)> {
    let mut picked = Vec::new();
    let mut used = 0usize;
    for h in history.iter().rev() {
        let mut text: String = h.content.chars().take(per_message).collect();
        if h.content.chars().count() > per_message {
            text.push_str(" …");
        }
        let cost = text.chars().count();
        if used + cost > budget && !picked.is_empty() {
            break;
        }
        used += cost;
        picked.push((h.role.clone(), text));
    }
    picked.reverse();
    picked
}

/// Detects whether a driver error message indicates a usage/rate/quota limit
/// so the `Auto` router can seamlessly fail over to the next driver mid-chat.
pub fn is_limit_error(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    [
        "rate limit",
        "rate_limit",
        "429",
        "usage limit",
        "quota exceeded",
        "hit your limit",
        "too many requests",
        "credits exhausted",
        "limit reached",
        "overloaded",
        "insufficient_quota",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Filters `order` down to connected drivers that still have remaining quota/budget,
/// preserving the user's configured fallback priority.
pub fn pick_auto_candidates(order: &[DriverKind], quotas: &[QuotaSnapshot]) -> Vec<DriverKind> {
    let mut out = Vec::new();
    for kind in order {
        if matches!(kind, DriverKind::Auto | DriverKind::Mock) {
            continue;
        }
        let Some(snap) = quotas.iter().find(|q| &q.driver == kind) else {
            continue;
        };
        if !snap.connected {
            continue;
        }
        let window_exhausted = snap
            .windows
            .iter()
            .filter_map(|w| w.percent_remaining)
            .any(|p| p <= 2.0);
        if window_exhausted {
            continue;
        }
        if let Some(budget) = snap.usd_monthly_budget
            && budget > 0.0
            && snap.usd_spent_today >= budget
        {
            continue;
        }
        if !out.contains(kind) {
            out.push(kind.clone());
        }
    }
    out
}

/// Codex models for the picker: the last model that actually worked for this account
/// first, then the models `~/.codex/models_cache.json` lists as visible.
///
/// The cache lists every model Codex knows, including ones a ChatGPT plan can't use
/// (they fail with `model_not_found`), so the cache order alone is not a safe default.
pub fn discover_codex_models() -> Vec<String> {
    let Some(home) = crate::usage::user_home() else {
        return Vec::new();
    };
    let mut out: Vec<String> = codex_last_working_model(&home).into_iter().collect();
    let cache_path = home.join(".codex").join("models_cache.json");
    let listed = std::fs::read(cache_path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|json| json.get("models").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default();
    for m in listed {
        let visible = m.get("visibility").and_then(|v| v.as_str()) != Some("hide");
        if let Some(slug) = m.get("slug").and_then(|s| s.as_str())
            && visible
            && !out.iter().any(|o| o == slug)
        {
            out.push(slug.to_string());
        }
    }
    out
}

/// The model of the newest Codex session that got a response (has a token count and no
/// `model_not_found` error).
pub fn codex_last_working_model(home: &Path) -> Option<String> {
    let dir = home.join(".codex").join("sessions");
    let mut files = Vec::new();
    collect_rollouts(&dir, 4, &mut files);
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files.into_iter().take(25).find_map(|(path, _)| {
        let raw = std::fs::read(&path).ok()?;
        let text = String::from_utf8_lossy(&raw);
        if text.contains("model_not_found") || !text.contains("\"token_count\"") {
            return None;
        }
        let at = text.rfind("\"model\":\"")? + 9;
        let end = text[at..].find('"')? + at;
        Some(text[at..end].to_string()).filter(|m| !m.is_empty())
    })
}

fn collect_rollouts(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, std::time::SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                collect_rollouts(&path, depth - 1, out);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        {
            out.push((path, meta.modified().unwrap_or(std::time::UNIX_EPOCH)));
        }
    }
}

#[cfg(test)]
mod mcp_cli_tests {
    use super::*;

    fn sample_mcp() -> McpAccess {
        McpAccess {
            url: "http://127.0.0.1:4097/mcp/test-chat-id".into(),
            token: "oxm_super_secret_token_do_not_leak".into(),
        }
    }

    #[test]
    fn a_chat_is_named_after_the_start_of_its_first_message() {
        assert_eq!(smart_fallback_title("Look at README.md and tidy it.\nThanks"), "Look at README.md and tidy it");
        assert_eq!(smart_fallback_title("\n\n"), "New chat");
        let long = smart_fallback_title(&"çok uzun bir istek ".repeat(9));
        assert!(long.ends_with('…') && long.chars().count() <= 49, "{long}");
    }

    #[test]
    fn gemini_mcp_config_and_args_keep_token_out_of_argv_and_file() {
        let mcp = sample_mcp();
        let json_str = gemini_mcp_settings_json(&mcp);
        assert!(
            !json_str.contains(&mcp.token),
            "MCP token must never be written into Gemini settings JSON"
        );
        let parsed: Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(parsed["mcpServers"]["oxide"]["httpUrl"], mcp.url);
        assert_eq!(
            parsed["mcpServers"]["oxide"]["headers"]["Authorization"],
            format!("Bearer ${MCP_TOKEN_ENV}")
        );
        assert_eq!(parsed["mcpServers"]["oxide"]["trust"], true);

        let drv = CliAgentDriver::new(DriverKind::GeminiCli, Some("gemini-2.5-pro".into()), vec![]);
        let (bin, args, pipe_stdin) = drv.binary_and_args("hello \"world\"\nline 2", Some(&mcp), Some("gem-sess-1"), AutonomyMode::AutoEdit);
        assert_eq!(bin, "gemini");
        assert!(pipe_stdin, "Gemini prompt should go over stdin");
        assert!(args.iter().all(|a| !a.contains(&mcp.token)));
        assert!(args.iter().all(|a| !a.contains("hello")));
        assert!(args.windows(2).any(|w| w == ["-o", "stream-json"]));
        assert!(args.windows(2).any(|w| w == ["-r", "gem-sess-1"]));
        assert!(args.windows(2).any(|w| w == ["--allowed-mcp-server-names", "oxide"]));
        assert!(args.windows(2).any(|w| w == ["-p", ""]));
        assert!(args.windows(2).any(|w| w == ["--approval-mode", "auto_edit"]));
    }

    #[test]
    fn opencode_mcp_config_and_args_keep_token_out_of_argv_and_config() {
        let mcp = sample_mcp();
        let json_str = opencode_config_json(Some(&mcp), AutonomyMode::AutoEdit);
        assert!(
            !json_str.contains(&mcp.token),
            "MCP token must never be embedded in OPENCODE_CONFIG_CONTENT"
        );
        let parsed: Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(parsed["mcp"]["oxide"]["type"], "remote");
        assert_eq!(parsed["mcp"]["oxide"]["url"], mcp.url);
        assert_eq!(
            parsed["mcp"]["oxide"]["headers"]["Authorization"],
            format!("Bearer {{env:{MCP_TOKEN_ENV}}}")
        );
        let denied = |mode| {
            let v: Value = serde_json::from_str(&opencode_config_json(None, mode)).unwrap();
            let rules = v["permissions"].as_array().unwrap().clone();
            rules.iter().map(|r| r["action"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(denied(AutonomyMode::Ask), ["edit", "shell"]);
        assert_eq!(denied(AutonomyMode::AutoEdit), ["shell", "external_directory"]);
        assert!(denied(AutonomyMode::FullAuto).is_empty());

        let drv = CliAgentDriver::new(DriverKind::OpenCodeCli, None, vec![]);
        let (bin, args, pipe_stdin) = drv.binary_and_args("multi\nline prompt", Some(&mcp), Some("oc-99"), AutonomyMode::AutoEdit);
        assert_eq!(bin, "opencode");
        assert!(pipe_stdin, "OpenCode prompt should go over stdin");
        assert!(args.iter().all(|a| !a.contains(&mcp.token)));
        assert!(args.iter().all(|a| !a.contains("multi")));
        assert!(args.windows(2).any(|w| w == ["--format", "json"]));
        assert!(args.windows(2).any(|w| w == ["--session", "oc-99"]));
        assert!(args.contains(&"--standalone".to_string()));
        assert!(args.contains(&"--auto".to_string()));
    }

    #[test]
    fn an_agents_own_error_is_readable() {
        let mut st = CliStreamState::default();
        let line = r#"{"type":"turn.failed","error":{"message":"{\"type\":\"error\",\"status\":400,\"error\":{\"message\":\"The model is not supported.\"}}"}}"#;
        parse_cli_stream_line(line, &mut st, None);
        assert_eq!(st.error.as_deref(), Some("The model is not supported."));
        parse_cli_stream_line(r#"{"type":"error","error":{"type":"unknown","message":"Transport: closed"}}"#, &mut st, None);
        assert_eq!(st.error.as_deref(), Some("Transport: closed"));
        assert!(st.streamed_text.is_empty());
    }

    #[test]
    fn antigravity_cli_reads_prompt_from_stdin_ndjson() {
        let mcp = sample_mcp();
        let drv = CliAgentDriver::new(
            DriverKind::AntigravityCli,
            Some("gemini-4-neon".into()),
            vec![],
        );
        let (bin, args, pipe_stdin) = drv.binary_and_args(
            "hello from oxide",
            Some(&mcp),
            Some("conv-42"),
            AutonomyMode::AutoEdit,
        );
        assert_eq!(bin, "agy");
        assert!(pipe_stdin);
        assert!(
            !args.contains(&"-p".to_string()),
            "-p would swallow the next flag as the prompt"
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--input-format", "stream-json"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--output-format", "stream-json"])
        );
        assert!(args.windows(2).any(|w| w == ["--conversation", "conv-42"]));
        assert!(args.windows(2).any(|w| w == ["--model", "gemini-4-neon"]));
        assert!(args.windows(2).any(|w| w == ["--mode", "accept-edits"]));
        assert!(
            !args.contains(&"--settings".to_string()),
            "agy --settings rejects mcpServers"
        );
        assert!(args.iter().all(|a| !a.contains(&mcp.token)));
        assert!(args.iter().all(|a| !a.contains("hello")));
        let payload: Value =
            serde_json::from_str(drv.stdin_payload("hi \"there\"").trim()).unwrap();
        assert_eq!(payload["event"], "user");
        assert_eq!(payload["message"]["content"], "hi \"there\"");
        let (_, ask_args, _) = drv.binary_and_args("x", None, None, AutonomyMode::Ask);
        assert!(!ask_args.contains(&"--mode".to_string()));
        let (_, full_args, _) = drv.binary_and_args("x", None, None, AutonomyMode::FullAuto);
        assert!(full_args.contains(&"--dangerously-skip-permissions".to_string()));
    }

    #[test]
    fn agy_stream_events_are_parsed() {
        let mut st = CliStreamState::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        for line in [
            r#"{"event":"init","conversation_id":"c-1","init":{"permission_mode":"request-review"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_type":"agent_response","state":"ACTIVE","text_delta":"PO"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_type":"tool","state":"DONE","tool_name":"write_file","tool_info":"{'name': 'write_file'}","duration_seconds":0.5}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_type":"agent_response","state":"DONE","text_delta":"NG"}}"#,
            r#"{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"PONG\n","usage":{"input_tokens":20,"output_tokens":3}}}"#,
        ] {
            parse_cli_stream_line(line, &mut st, Some(&tx));
        }
        assert_eq!(st.session_id.as_deref(), Some("c-1"));
        assert_eq!(st.streamed_text, "PONG");
        assert_eq!(st.final_result.as_deref(), Some("PONG"));
        assert_eq!((st.input_tokens, st.output_tokens), (20, 3));
        let mut tools = 0;
        while let Ok(ev) = rx.try_recv() {
            if let DriverStreamEvent::ToolCall {
                tool_name,
                ok,
                duration_ms,
                ..
            } = ev
            {
                assert_eq!(
                    (tool_name.as_str(), ok, duration_ms),
                    ("write_file", true, 500)
                );
                tools += 1;
            }
        }
        assert_eq!(tools, 1);
    }

    #[test]
    fn claude_and_codex_use_stream_json_and_native_resume() {
        let claude = CliAgentDriver::new(DriverKind::ClaudeCli, None, vec![]);
        let (_, c_args, _) =
            claude.binary_and_args("hi", None, Some("cl-abc"), AutonomyMode::AutoEdit);
        assert!(
            c_args
                .windows(2)
                .any(|w| w == ["--output-format", "stream-json"])
        );
        assert!(c_args.windows(2).any(|w| w == ["--resume", "cl-abc"]));
        assert!(
            c_args
                .windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"])
        );
        let (_, c_ask, _) = claude.binary_and_args("hi", None, None, AutonomyMode::Ask);
        assert!(c_ask.windows(2).any(|w| w == ["--permission-mode", "default"]));
        let (_, c_asks, _) = claude.binary_and_args("hi", Some(&sample_mcp()), None, AutonomyMode::Ask);
        assert!(c_asks.windows(2).any(|w| w == ["--permission-prompt-tool", "mcp__oxide__ask_permission"]));
        let (_, c_full, _) = claude.binary_and_args("hi", None, None, AutonomyMode::FullAuto);
        assert!(
            c_full
                .windows(2)
                .any(|w| w == ["--permission-mode", "bypassPermissions"])
        );

        let codex = CliAgentDriver::new(DriverKind::CodexCli, None, vec![]);
        let (_, x_args, _) =
            codex.binary_and_args("hi", None, Some("thr-123"), AutonomyMode::AutoEdit);
        assert!(
            x_args
                .windows(2)
                .any(|w| w == ["-c", "sandbox_mode=\"workspace-write\""])
        );
        let (_, x_ask, _) = codex.binary_and_args("hi", None, None, AutonomyMode::Ask);
        assert!(x_ask.contains(&"sandbox_mode=\"read-only\"".to_string()));
        assert_eq!(x_args[0], "exec");
        assert_eq!(x_args[1], "resume");
        assert!(x_args.contains(&"--json".to_string()));
        assert!(x_args.contains(&"thr-123".to_string()));
    }

    #[test]
    fn ndjson_stream_parser_extracts_session_ids_deltas_and_tool_calls() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut st = CliStreamState::default();

        // Claude stream-json
        parse_cli_stream_line(r#"{"type":"system","session_id":"cl-777"}"#, &mut st, Some(&tx));
        parse_cli_stream_line(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}}"#,
            &mut st,
            Some(&tx),
        );
        parse_cli_stream_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"path":"a.rs"}}]}}"#,
            &mut st,
            Some(&tx),
        );
        assert_eq!(st.session_id.as_deref(), Some("cl-777"));
        assert_eq!(st.streamed_text, "Hel");

        // Codex --json
        let mut cst = CliStreamState::default();
        parse_cli_stream_line(r#"{"type":"thread.started","thread_id":"th-999"}"#, &mut cst, Some(&tx));
        parse_cli_stream_line(
            r#"{"type":"item.completed","item":{"type":"command_execution","command":"cargo test","aggregated_output":"ok","exit_code":0}}"#,
            &mut cst,
            Some(&tx),
        );
        parse_cli_stream_line(
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"All green!"}}"#,
            &mut cst,
            Some(&tx),
        );
        assert_eq!(cst.session_id.as_deref(), Some("th-999"));
        assert_eq!(cst.streamed_text, "All green!");

        let mut saw_tool = 0;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, DriverStreamEvent::ToolCall { .. }) {
                saw_tool += 1;
            }
        }
        assert_eq!(saw_tool, 2);
    }

    #[test]
    fn auto_router_skips_exhausted_and_disconnected_drivers_and_detects_limits() {
        use oxide_protocol::{QuotaSource, QuotaWindow};
        let mk = |driver: DriverKind, connected: bool, pct: Option<f32>| QuotaSnapshot {
            provider: driver.display_name().into(),
            driver,
            plan: None,
            windows: pct
                .map(|p| {
                    vec![QuotaWindow {
                        label: "5h".into(),
                        window_minutes: 300,
                        percent_remaining: Some(p),
                        resets_at: None,
                        source: QuotaSource::Live,
                    }]
                })
                .unwrap_or_default(),
            window_tokens: None,
            note: None,
            five_hour_percent_remaining: pct,
            five_hour_resets_in: None,
            five_hour_resets_at: None,
            weekly_percent_remaining: None,
            weekly_resets_in: None,
            weekly_resets_at: None,
            source: QuotaSource::Live,
            observed_at: None,
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected,
            binary_path: None,
        };

        let quotas = vec![
            mk(DriverKind::ClaudeCli, true, Some(1.0)),       // exhausted (<= 2%)
            mk(DriverKind::CodexCli, false, Some(90.0)),      // disconnected
            mk(DriverKind::AntigravityCli, true, None),       // connected, unknown % -> eligible
            mk(DriverKind::GeminiCli, true, Some(65.0)),      // connected, 65% left -> eligible
        ];
        let order = vec![
            DriverKind::ClaudeCli,
            DriverKind::CodexCli,
            DriverKind::AntigravityCli,
            DriverKind::GeminiCli,
        ];
        let picked = pick_auto_candidates(&order, &quotas);
        assert_eq!(picked, vec![DriverKind::AntigravityCli, DriverKind::GeminiCli]);

        assert!(is_limit_error("HTTP 429: Too Many Requests"));
        assert!(is_limit_error("You have hit your usage limit until 5pm"));
        assert!(!is_limit_error("syntax error on line 12"));
    }
}

/// CLIs without a system-prompt flag get an assistant's instructions at the top of the first
/// prompt of a fresh session; on native resume the CLI already has them in its history.
pub fn with_assistant_rules(rules: &str, prompt: &str) -> String {
    format!(
        "[Assistant instructions — follow them for this whole chat]\n{}\n[End of instructions]\n\n{}",
        rules.trim(),
        prompt
    )
}

#[cfg(test)]
mod assistant_rule_tests {
    use super::with_assistant_rules;

    #[test]
    fn assistant_rules_wrap_the_prompt() {
        let p = with_assistant_rules("  Be a coach. ", "hello");
        assert!(p.starts_with("[Assistant instructions"));
        assert!(p.contains("Be a coach.\n[End of instructions]"));
        assert!(p.ends_with("\n\nhello"));
    }
}
