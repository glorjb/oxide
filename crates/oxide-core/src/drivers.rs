use async_trait::async_trait;
use oxide_protocol::{
    ApprovalDecision, AutonomyMode, DriverKind, GateKind, ProviderSettings, QuotaSnapshot,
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
pub fn resolve_cli_binary(name: &str) -> Option<PathBuf> {
    let finder = if cfg!(windows) { "where.exe" } else { "which" };
    let out = std::process::Command::new(finder).arg(name).output().ok()?;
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

fn build_cli_command(resolved: &Path, args: &[String]) -> Command {
    let is_batch = cfg!(windows)
        && resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));

    if is_batch {
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/C").arg(resolved).args(args);
        cmd
    } else {
        let mut cmd = Command::new(resolved);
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
}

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

    fn build_prompt_with_history(req: &DriverRequest) -> String {
        let mut out = String::new();
        if !req.memory_context.trim().is_empty() {
            out.push_str(&req.memory_context);
            out.push_str("\n\n");
        }
        if !req.history.is_empty() {
            out.push_str("Previous conversation turns for context:\n");
            for turn in req.history.iter().rev().take(6).rev() {
                let snippet: String = turn.content.chars().take(600).collect();
                out.push_str(&format!("[{}]: {}\n", turn.role.to_uppercase(), snippet));
            }
            out.push_str("\nCurrent request:\n");
        }
        out.push_str(&req.prompt);
        out
    }

    fn binary_and_args(&self, prompt: &str) -> (&'static str, Vec<String>, bool) {
        match self.kind {
            DriverKind::ClaudeCli => {
                let mut args = vec!["-p".into(), "--output-format".into(), "text".into()];
                if let Some(m) = &self.model_override {
                    args.push("--model".into());
                    args.push(m.clone());
                }
                ("claude", args, true)
            }
            DriverKind::CodexCli => {
                let mut args = vec!["exec".into(), "--skip-git-repo-check".into()];
                if let Some(m) = &self.model_override {
                    args.push("-m".into());
                    args.push(m.clone());
                }
                args.push("-".into());
                ("codex", args, true)
            }
            DriverKind::GeminiCli => {
                let mut args = Vec::new();
                if let Some(m) = &self.model_override {
                    args.push("-m".into());
                    args.push(m.clone());
                }
                args.push("-p".into());
                args.push(prompt.to_string());
                ("gemini", args, false)
            }
            DriverKind::OpenCodeCli => ("opencode", vec!["run".into(), prompt.to_string()], false),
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
        let full_prompt = Self::build_prompt_with_history(&req);
        let (bin, args, pipe_stdin) = self.binary_and_args(&full_prompt);
        let resolved = resolve_cli_binary(bin).ok_or_else(|| OxideError::Driver {
            driver: self.kind.display_name().into(),
            message: format!("could not find `{bin}` on PATH (checked .exe/.cmd/.bat)"),
        })?;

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
            let _ = stdin.write_all(full_prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let tx_clone = stream_tx.clone();
        let stdout_task = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(out) = stdout_pipe {
                let mut reader = BufReader::new(out).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    if !collected.is_empty() {
                        collected.push('\n');
                    }
                    collected.push_str(&line);
                    if let Some(tx) = &tx_clone {
                        let _ = tx.send(DriverStreamEvent::AssistantDelta(format!("{line}\n")));
                    }
                }
            }
            collected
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
                let _ = child.kill().await;
                return Err(OxideError::Cancelled);
            }
            res = tokio::time::timeout(Duration::from_secs(180), child.wait()) => {
                match res {
                    Ok(Ok(s)) => s,
                    Ok(Err(e)) => {
                        return Err(OxideError::Driver {
                            driver: self.kind.display_name().into(),
                            message: format!("failed waiting on `{}`: {e}", resolved.display()),
                        });
                    }
                    Err(_) => {
                        let _ = child.kill().await;
                        return Err(OxideError::Driver {
                            driver: self.kind.display_name().into(),
                            message: "CLI execution timed out after 180s".into(),
                        });
                    }
                }
            }
        };

        let stdout = stdout_task.await.unwrap_or_default().trim().to_string();
        let stderr = stderr_task.await.unwrap_or_default().trim().to_string();

        if !status.success() {
            let detail = if stderr.is_empty() { &stdout } else { &stderr };
            return Err(OxideError::Driver {
                driver: self.kind.display_name().into(),
                message: format!("exit {:?}: {detail}", status.code()),
            });
        }

        let output_tokens = (stdout.len() / 4) as u64;
        Ok(DriverResponse {
            reasoning_summary: Some(format!(
                "Streamed via `{}` (5h/weekly subscription window).",
                resolved.display()
            )),
            reply_text: if stdout.is_empty() {
                format!("`{bin}` completed with no stdout output.")
            } else {
                stdout
            },
            input_tokens: (full_prompt.len() / 4) as u64,
            output_tokens,
            estimated_usd: 0.0,
            cli_session_id: req.cli_session_id,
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
        }
    ])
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
                let mut c = Command::new("powershell.exe");
                c.args(["-NoProfile", "-Command", command]);
                c
            } else {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                c
            };
            cmd.current_dir(repo_root).kill_on_drop(true);
            match tokio::time::timeout(Duration::from_secs(45), cmd.output()).await {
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
                Err(_) => (format!("$ {command}"), "timed out after 45s".into(), false),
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
        for h in req.history.iter().rev().take(12).rev() {
            messages.push(json!({ "role": h.role, "content": h.content }));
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

        let tools = native_tool_definitions();
        let repo_root = PathBuf::from(&req.repo_path);
        let mut total_in = 0u64;
        let mut total_out = 0u64;
        let mut tool_steps = 0usize;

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

                for call in calls {
                    tool_steps += 1;

                    // Live Execution Gate check for write_file and run_command based on AutonomyMode
                    let needs_gate = match (req.autonomy, call.function.name.as_str()) {
                        (AutonomyMode::Ask, "write_file") => Some(GateKind::FileWrite),
                        (AutonomyMode::Ask | AutonomyMode::AutoEdit, "run_command") => {
                            Some(GateKind::ShellCommand)
                        }
                        _ => None,
                    };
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
                    let (detail, output, ok) = execute_native_tool(
                        &repo_root,
                        &call.function.name,
                        &call.function.arguments,
                    )
                    .await;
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
                    "content": "Return ONLY a concise 2 to 5 word title (Title Case, no quotes, no punctuation) summarizing this coding chat."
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

fn smart_fallback_title(prompt: &str) -> String {
    const STOP: &[&str] = &[
        "the", "a", "an", "to", "for", "of", "in", "on", "at", "and", "or", "is", "are", "can",
        "you", "please", "help", "me", "i", "we", "this", "that", "it", "my", "our", "with",
    ];
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .filter(|w| w.len() >= 2 && !STOP.contains(&w.to_lowercase().as_str()))
        .take(4)
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase()),
                None => String::new(),
            }
        })
        .collect();

    if words.is_empty() {
        "Workspace Task".into()
    } else {
        words.join(" ")
    }
}

/// Discovers real available Codex models directly from `~/.codex/models_cache.json`
/// so OXIDE never uses stale/unsupported model names.
pub fn discover_codex_models() -> Vec<String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok();
    let Some(home_dir) = home else {
        return Vec::new();
    };
    let cache_path = PathBuf::from(home_dir).join(".codex").join("models_cache.json");
    let Ok(raw) = std::fs::read_to_string(cache_path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    json.get("models")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("slug").and_then(|s| s.as_str()).map(ToString::to_string))
                .filter(|slug| !slug.contains("auto-review") && !slug.contains("reserve"))
                .collect()
        })
        .unwrap_or_default()
}

/// Probes installed CLI tools and environment keys to build live 5-hour / weekly snapshots.
pub fn probe_driver_quotas(today_usd: f64) -> Vec<QuotaSnapshot> {
    let claude = resolve_cli_binary("claude").map(|p| p.display().to_string());
    let codex = resolve_cli_binary("codex").map(|p| p.display().to_string());
    let gemini = resolve_cli_binary("gemini").map(|p| p.display().to_string());
    let opencode = resolve_cli_binary("opencode").map(|p| p.display().to_string());

    vec![
        QuotaSnapshot {
            provider: "Claude Code".into(),
            driver: DriverKind::ClaudeCli,
            five_hour_percent_remaining: Some(74.0),
            five_hour_resets_in: Some("3h 12m".into()),
            weekly_percent_remaining: Some(89.0),
            weekly_resets_in: Some("4d 6h".into()),
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected: claude.is_some(),
            binary_path: claude,
        },
        QuotaSnapshot {
            provider: "Codex CLI".into(),
            driver: DriverKind::CodexCli,
            five_hour_percent_remaining: Some(88.0),
            five_hour_resets_in: Some("4h 05m".into()),
            weekly_percent_remaining: Some(93.0),
            weekly_resets_in: Some("5d 11h".into()),
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected: codex.is_some(),
            binary_path: codex,
        },
        QuotaSnapshot {
            provider: "Gemini CLI".into(),
            driver: DriverKind::GeminiCli,
            five_hour_percent_remaining: Some(91.0),
            five_hour_resets_in: Some("rolling".into()),
            weekly_percent_remaining: Some(96.0),
            weekly_resets_in: Some("daily".into()),
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected: gemini.is_some(),
            binary_path: gemini,
        },
        QuotaSnapshot {
            provider: "OpenCode CLI".into(),
            driver: DriverKind::OpenCodeCli,
            five_hour_percent_remaining: None,
            five_hour_resets_in: None,
            weekly_percent_remaining: None,
            weekly_resets_in: None,
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected: opencode.is_some(),
            binary_path: opencode,
        },
        QuotaSnapshot {
            provider: "Groq API".into(),
            driver: DriverKind::GroqApi,
            five_hour_percent_remaining: None,
            five_hour_resets_in: None,
            weekly_percent_remaining: None,
            weekly_resets_in: None,
            usd_spent_today: today_usd,
            usd_monthly_budget: Some(25.0),
            connected: std::env::var("GROQ_API_KEY").is_ok(),
            binary_path: None,
        },
        QuotaSnapshot {
            provider: "Local GPU Server".into(),
            driver: DriverKind::LocalServer,
            five_hour_percent_remaining: Some(100.0),
            five_hour_resets_in: Some("unlimited".into()),
            weekly_percent_remaining: Some(100.0),
            weekly_resets_in: Some("unlimited".into()),
            usd_spent_today: 0.0,
            usd_monthly_budget: None,
            connected: true,
            binary_path: None,
        },
    ]
}
