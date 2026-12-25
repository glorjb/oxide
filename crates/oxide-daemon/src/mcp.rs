//! OXIDE's MCP server (Streamable HTTP, JSON responses) for the CLI drivers.
//!
//! `POST /mcp/{chat}` takes JSON-RPC: `initialize`, `tools/list`, `tools/call`, `ping`.
//! The auth guard has already checked the chat's token (see `oxide_core::mcp`), and calls
//! are only accepted while that chat has a turn running. Tools:
//!
//! - `browser_*`: the shared agent browser the user can watch in the WEB tab;
//! - `terminal_run`, `terminal_read`: the chat's own terminal, visible in the TERM tab;
//! - `pc_*`: listed only while the user has PC control turned on.
//!
//! Acting tools ask at the Execution Gate per the chat's autonomy mode, exactly like the
//! API drivers, and every call shows up in the chat's timeline.

use crate::AppState;
use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use oxide_core::drivers::PERMISSION_TOOL;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

const PROTOCOL_VERSION: &str = "2025-06-18";
/// Longest output returned to the model from a terminal.
const TERM_OUTPUT_CHARS: usize = 8000;

pub async fn post(State(st): State<AppState>, Path(chat): Path<Uuid>, body: Bytes) -> Response {
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Json(rpc_error(Value::Null, -32700, "parse error")).into_response();
    };
    if let Value::Array(batch) = msg {
        let mut out = Vec::new();
        for m in batch {
            if let Some(r) = handle(&st, chat, m).await {
                out.push(r);
            }
        }
        return if out.is_empty() { StatusCode::ACCEPTED.into_response() } else { Json(Value::Array(out)).into_response() };
    }
    match handle(&st, chat, msg).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// No server-initiated stream: clients fall back to plain request/response.
pub async fn get() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn handle(st: &AppState, chat: Uuid, msg: Value) -> Option<Value> {
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let Some(id) = msg.get("id").cloned() else {
        // Notifications (`notifications/initialized`, cancellations…) need no answer.
        return None;
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSION)
                .to_string();
            rpc_ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "oxide", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "OXIDE's tools: a browser and a terminal the user can watch, and (when turned on) the user's screen, mouse and keyboard. Acting tools may wait for the user's approval."
                }),
            )
        }
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({ "tools": tool_list(st) })),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(st, chat, &name, &args).await {
                Ok(result) => rpc_ok(id, result),
                Err(e) => rpc_ok(id, tool_text(&e, false)),
            }
        }
        _ => rpc_error(id, -32601, "method not found"),
    })
}

fn tool_text(text: &str, ok: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": !ok })
}

fn tool_list(st: &AppState) -> Vec<Value> {
    let mut tools: Vec<Value> = oxide_core::drivers::agent_tool_definitions(st.engine.pc().is_armed())
        .into_iter()
        .filter_map(|t| {
            let f = t.get("function")?;
            Some(json!({
                "name": f.get("name")?,
                "description": f.get("description")?,
                "inputSchema": f.get("parameters")?,
            }))
        })
        .collect();
    tools.push(json!({
        "name": "terminal_run",
        "description": "Run a command in this chat's terminal, which the user can see and use in OXIDE's TERM tab. The shell stays open, so this suits dev servers and long-running commands. Returns the output produced within `wait_seconds` (default 5); call terminal_read later for more.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": { "type": "string" },
                "wait_seconds": { "type": "integer", "minimum": 1, "maximum": 60 }
            },
            "required": ["command"]
        }
    }));
    tools.push(json!({
        "name": "terminal_read",
        "description": "Read the recent output of this chat's terminal (for example a dev server started with terminal_run).",
        "inputSchema": { "type": "object", "properties": {} }
    }));
    tools.push(json!({
        "name": PERMISSION_TOOL,
        "description": "Claude Code itself calls this to ask the user for permission. Never call it directly.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "tool_name": { "type": "string" },
                "input": { "type": "object" },
                "tool_use_id": { "type": "string" }
            },
            "required": ["tool_name", "input"]
        }
    }));
    tools
}

/// Answers Claude Code's `--permission-prompt-tool` in the shape it expects.
async fn ask_permission(st: &AppState, chat: Uuid, args: &Value) -> Result<Value, String> {
    let tool = args.get("tool_name").and_then(|t| t.as_str()).unwrap_or("");
    let input = args.get("input").cloned().unwrap_or_else(|| json!({}));
    let deny = |why: &str| json!({ "behavior": "deny", "message": why });
    let answer = if matches!(tool, "AskUserQuestion" | "ExitPlanMode") {
        // These draw their own dialog in a terminal; in a chat the question is just text.
        deny("Write this in your reply instead and stop there; the user will answer in the chat.")
    } else if st.engine.ask_permission(chat, tool, &input).await.map_err(|e| e.to_string())? {
        // Older versions want the input back; very long answers are cut, so leave it out there.
        if input.to_string().len() < 30_000 { json!({ "behavior": "allow", "updatedInput": input }) } else { json!({ "behavior": "allow" }) }
    } else {
        deny("The user said no to this. Do not try it another way; ask what they want instead.")
    };
    Ok(tool_text(&answer.to_string(), true))
}

async fn call_tool(st: &AppState, chat: Uuid, name: &str, args: &Value) -> Result<Value, String> {
    let engine = &st.engine;
    if !engine.mcp_turn_active(chat).await {
        return Err("OXIDE only accepts tool calls while this chat has a turn running.".into());
    }
    let args_json = args.to_string();
    match name {
        PERMISSION_TOOL => ask_permission(st, chat, args).await,
        "terminal_run" => terminal_run(st, chat, args, &args_json).await,
        "terminal_read" => {
            let Some(id) = st.terms.chat_terminal(chat) else {
                return Ok(tool_text("This chat has no terminal yet. Start one with terminal_run.", false));
            };
            let text = tail(&strip_ansi(&st.terms.snapshot(id).unwrap_or_default()), TERM_OUTPUT_CHARS);
            engine.mcp_record(chat, name, "read terminal", &text, 0, true).await;
            Ok(tool_text(if text.trim().is_empty() { "(no output yet)" } else { &text }, true))
        }
        n if n.starts_with("browser_") || n.starts_with("pc_") => {
            let r = engine.mcp_call_agent_tool(chat, n, &args_json).await.map_err(|e| e.to_string())?;
            let mut content = vec![json!({ "type": "text", "text": r.text })];
            if let Some(img) = r.image_jpeg_b64 {
                content.push(json!({ "type": "image", "data": img, "mimeType": "image/jpeg" }));
            }
            Ok(json!({ "content": content, "isError": !r.ok }))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

async fn terminal_run(st: &AppState, chat: Uuid, args: &Value, args_json: &str) -> Result<Value, String> {
    let command = args.get("command").and_then(|c| c.as_str()).unwrap_or("").trim().to_string();
    if command.is_empty() {
        return Ok(tool_text("terminal_run needs a command", false));
    }
    let wait = args.get("wait_seconds").and_then(|w| w.as_u64()).unwrap_or(5).clamp(1, 60);
    if !st.engine.mcp_gate(chat, "terminal_run", args_json).await.map_err(|e| e.to_string())? {
        return Ok(tool_text("The user denied this command.", false));
    }
    let cwd = st.engine.get_session(chat).await.map_err(|e| e.to_string())?.repo_path;
    let id = st.terms.terminal_for_chat(chat, &cwd).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let mark = st.terms.output_mark(id);
    if !st.terms.write(id, format!("{command}\r").as_bytes()) {
        return Ok(tool_text("Could not write to the terminal.", false));
    }
    // Wait for output to settle (1.5 s quiet), or the full `wait_seconds`. A new shell prints
    // its banner and then loads for a while, so quiet only counts once the command shows up.
    let typed: String = squash(&command).chars().take(24).collect();
    let mut echoed = false;
    let deadline = Duration::from_secs(wait);
    let (mut last_len, mut last_change) = (0u64, Instant::now());
    while t0.elapsed() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let now = st.terms.output_mark(id);
        if now != last_len {
            (last_len, last_change) = (now, Instant::now());
            echoed = echoed || squash(&strip_ansi(&st.terms.output_since(id, mark))).contains(&typed);
        } else if echoed && t0.elapsed() > Duration::from_secs(1) && last_change.elapsed() > Duration::from_millis(1500) {
            break;
        }
    }
    let out = tail(&strip_ansi(&st.terms.output_since(id, mark)), TERM_OUTPUT_CHARS);
    st.engine
        .mcp_record(chat, "terminal_run", &command, &out, t0.elapsed().as_millis() as u64, true)
        .await;
    let text = format!(
        "{}\n\n(The command keeps running in the chat's terminal if it hasn't finished; use terminal_read for later output.)",
        if out.trim().is_empty() { "(no output yet)" } else { out.trim_end() }
    );
    Ok(tool_text(&text, true))
}

/// Text without whitespace: a narrow terminal wraps the command it echoes.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn tail(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        s.to_string()
    } else {
        format!("…{}", s.chars().skip(n - max_chars).collect::<String>())
    }
}

/// Terminal output → plain text: drops escape sequences and carriage returns.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                // CSI: parameters, then one final byte in @..~
                Some('[') => {
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: until BEL or ESC \
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_terminal_codes() {
        let raw = "\u{1b}[32mok\u{1b}[0m\r\n\u{1b}]0;title\u{7}PS C:\\> \u{1b}[?25hdone";
        assert_eq!(strip_ansi(raw), "ok\nPS C:\\> done");
    }
}
