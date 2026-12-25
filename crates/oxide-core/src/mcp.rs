//! OXIDE as an MCP server for the CLI drivers.
//!
//! Claude Code and Codex run as subprocesses, so they can't call OXIDE's tools directly the
//! way the API drivers' tool loop does. Instead each CLI turn gets OXIDE's MCP endpoint for
//! its chat (`/mcp/<chat id>` on the daemon) and a token derived from the daemon's secret
//! and the chat id. The token is checked by recomputing it, so nothing is stored, and the
//! endpoint refuses calls unless that chat has a turn running right now.

use crate::quiet::Quiet;
use oxide_protocol::{McpServerConfig, McpTransport};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;

/// The bearer token for one chat's MCP endpoint.
pub fn session_token(secret: &str, session_id: Uuid) -> String {
    let digest = Sha256::digest(format!("oxide-mcp:{secret}:{session_id}").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("oxm_{hex}")
}

/// A tool result in MCP form.
#[derive(Debug, Clone)]
pub struct McpToolResult {
    pub text: String,
    pub ok: bool,
    /// Base64 JPEG (from `pc_screenshot`).
    pub image_jpeg_b64: Option<String>,
}

/// A tool discovered from an external MCP server (stdio or HTTP).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMcpTool {
    pub server_id: String,
    pub server_name: String,
    pub tool_name: String,
    /// OpenAI-safe function name: `mcp__<server>__<tool>`.
    pub qualified_name: String,
    pub description: String,
    pub input_schema: Value,
}

fn sanitize_ident(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    cleaned.trim_matches('_').chars().take(24).collect()
}

/// OpenAI function-calling schema for an external MCP tool.
pub fn to_openai_tool_def(tool: &ExternalMcpTool) -> Value {
    let params = if tool.input_schema.is_object() {
        tool.input_schema.clone()
    } else {
        json!({ "type": "object", "properties": {} })
    };
    json!({
        "type": "function",
        "function": {
            "name": tool.qualified_name,
            "description": format!("[MCP: {}] {}", tool.server_name, tool.description),
            "parameters": params
        }
    })
}

/// Discovers tools exposed by an external MCP server (`initialize` -> `tools/list`).
pub async fn list_server_tools(cfg: &McpServerConfig) -> Result<Vec<ExternalMcpTool>, String> {
    let resp = match cfg.transport {
        McpTransport::Http => http_rpc(&cfg.endpoint, "tools/list", json!({})).await?,
        McpTransport::Stdio => stdio_rpc(&cfg.endpoint, &cfg.args, "tools/list", json!({})).await?,
    };
    let tools = resp
        .pointer("/result/tools")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let srv_slug = sanitize_ident(&cfg.id);
    Ok(tools
        .into_iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?.to_string();
            let desc = t
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("External MCP tool")
                .to_string();
            let schema = t
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            let qualified_name = format!("mcp__{}__{}", srv_slug, sanitize_ident(&name));
            Some(ExternalMcpTool {
                server_id: cfg.id.clone(),
                server_name: cfg.name.clone(),
                tool_name: name,
                qualified_name,
                description: desc,
                input_schema: schema,
            })
        })
        .collect())
}

/// Calls a tool on an external MCP server (`initialize` -> `tools/call`).
pub async fn call_server_tool(
    cfg: &McpServerConfig,
    tool_name: &str,
    arguments: Value,
) -> Result<McpToolResult, String> {
    let params = json!({
        "name": tool_name,
        "arguments": if arguments.is_object() { arguments } else { json!({}) }
    });
    let resp = match cfg.transport {
        McpTransport::Http => http_rpc(&cfg.endpoint, "tools/call", params).await?,
        McpTransport::Stdio => stdio_rpc(&cfg.endpoint, &cfg.args, "tools/call", params).await?,
    };
    if let Some(err) = resp.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("MCP RPC error");
        return Ok(McpToolResult {
            text: msg.to_string(),
            ok: false,
            image_jpeg_b64: None,
        });
    }
    let is_error = resp
        .pointer("/result/isError")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut texts = Vec::new();
    let mut img = None;
    if let Some(arr) = resp.pointer("/result/content").and_then(|v| v.as_array()) {
        for item in arr {
            match item.get("type").and_then(|v| v.as_str()) {
                Some("text") => {
                    if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                        texts.push(t.to_string());
                    }
                }
                Some("image") => {
                    if let Some(d) = item.get("data").and_then(|v| v.as_str()) {
                        img = Some(d.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    let text = if texts.is_empty() {
        resp.get("result")
            .map(|r| r.to_string())
            .unwrap_or_else(|| "(empty MCP response)".into())
    } else {
        texts.join("\n")
    };
    Ok(McpToolResult {
        text,
        ok: !is_error,
        image_jpeg_b64: img,
    })
}

fn parse_http_mcp_body(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|e| format!("invalid MCP JSON: {e}"));
    }
    // Streamable HTTP SSE: extract the last `data: {...}` line.
    for line in trimmed.lines().rev() {
        if let Some(data) = line.strip_prefix("data:").map(str::trim)
            && data.starts_with('{')
            && let Ok(v) = serde_json::from_str::<Value>(data)
        {
            return Ok(v);
        }
    }
    Err(format!("unrecognized MCP HTTP response: {}", trimmed.chars().take(180).collect::<String>()))
}

async fn http_rpc(endpoint: &str, method: &str, params: Value) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| e.to_string())?;

    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "oxide", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let init_resp = client
        .post(endpoint)
        .header("Accept", "application/json, text/event-stream")
        .json(&init_body)
        .send()
        .await
        .map_err(|e| format!("MCP HTTP initialize failed: {e}"))?;
    let session_id = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let _ = init_resp.text().await;

    let call_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    let mut req = client
        .post(endpoint)
        .header("Accept", "application/json, text/event-stream")
        .json(&call_body);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("MCP HTTP {method} failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("MCP HTTP {method} returned {status}: {text}"));
    }
    parse_http_mcp_body(&text)
}

async fn stdio_rpc(
    command: &str,
    args: &[String],
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let mut cmd = Command::new(command).quiet();
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn MCP stdio `{command}`: {e}"))?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "MCP stdio child has no stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "MCP stdio child has no stdout".to_string())?;

    let init = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "oxide", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    let call = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    let payload = format!("{init}\n{notif}\n{call}\n");
    stdin
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| format!("MCP stdio write failed: {e}"))?;
    let _ = stdin.flush().await;
    drop(stdin);

    let mut reader = BufReader::new(stdout).lines();
    let read_res = tokio::time::timeout(Duration::from_secs(8), async {
        while let Ok(Some(line)) = reader.next_line().await {
            let t = line.trim();
            if !t.starts_with('{') {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(t)
                && v.get("id").and_then(|id| id.as_i64()) == Some(2)
            {
                return Ok(v);
            }
        }
        Err(format!("MCP stdio server closed before answering `{method}`"))
    })
    .await;

    let _ = child.kill().await;
    match read_res {
        Ok(res) => res,
        Err(_) => Err(format!("MCP stdio `{command}` timed out on `{method}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_differ_per_chat_and_secret() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(session_token("s", a), session_token("s", a));
        assert_ne!(session_token("s", a), session_token("s", b));
        assert_ne!(session_token("s", a), session_token("t", a));
        assert!(session_token("s", a).starts_with("oxm_"));
    }

    #[tokio::test]
    async fn mcp_http_client_lists_and_calls_tools() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let body = req_str.split("\r\n\r\n").nth(1).unwrap_or("");
                let v: Value = serde_json::from_str(body).unwrap_or_default();
                let id = v.get("id").cloned().unwrap_or(json!(1));
                let resp = match v.get("method").and_then(|m| m.as_str()) {
                    Some("initialize") => json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": "2024-11-05" } }),
                    Some("tools/list") => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [{
                                "name": "echo",
                                "description": "Echo text",
                                "inputSchema": { "type": "object", "properties": { "msg": { "type": "string" } } }
                            }]
                        }
                    }),
                    Some("tools/call") => {
                        let msg = v.pointer("/params/arguments/msg").and_then(|x| x.as_str()).unwrap_or("");
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "content": [{ "type": "text", "text": format!("echo:{msg}") }] }
                        })
                    }
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                let resp_str = resp.to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_str.len(),
                    resp_str
                );
                let _ = sock.write_all(http.as_bytes()).await;
            }
        });

        let cfg = McpServerConfig {
            id: "demo-http".into(),
            name: "Demo HTTP".into(),
            transport: McpTransport::Http,
            endpoint: format!("http://{addr}/mcp"),
            args: vec![],
            enabled: true,
            description: "test".into(),
            tool_count: 0,
        };
        let tools = list_server_tools(&cfg).await.expect("list_server_tools");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].qualified_name, "mcp__demo_http__echo");

        let res = call_server_tool(&cfg, "echo", json!({ "msg": "oxide" }))
            .await
            .expect("call_server_tool");
        assert!(res.ok);
        assert_eq!(res.text, "echo:oxide");
        srv.abort();
    }
}
