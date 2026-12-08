use anyhow::Result;
use clap::{Parser, Subcommand};
use oxide_protocol::{CreateSessionRequest, DriverKind, SendPromptRequest, Session};
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "ox", about = "OXIDE companion CLI for the local Rust multi-agent daemon")]
struct Cli {
    /// Daemon URL (defaults to ~/.oxide/daemon.url written by the daemon, then http://127.0.0.1:4096)
    #[arg(long, env = "OXIDE_DAEMON")]
    daemon: Option<String>,

    /// API token (defaults to $OXIDE_TOKEN, then ~/.oxide/daemon.token written by the daemon)
    #[arg(long, env = "OXIDE_TOKEN", hide_env_values = true)]
    token: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Check daemon health and uptime
    Status,
    /// List active OXIDE sessions
    List,
    /// Create a new session and optionally run an initial prompt
    New {
        #[arg(short, long)]
        name: Option<String>,
        #[arg(short, long, default_value = ".")]
        repo: String,
        #[arg(short, long, default_value = "mock")]
        driver: String,
        #[arg(short, long)]
        prompt: Option<String>,
    },
    /// Export a session as a PR-ready Markdown report
    Export { session_id: Uuid },
    /// Trigger the global PC Control emergency kill switch
    HaltPc,
    /// Create a pairing code (and a QR code to scan) for a phone or for your PC
    Pair {
        /// `chat` for a phone, `full` for a trusted device, `peer` for your PC syncing with this server
        #[arg(short, long, default_value = "chat")]
        scope: String,
    },
    /// Turn remote access off, on for the local network, or on for Tailscale only
    Remote {
        /// off | lan | tailscale
        mode: String,
    },
    /// List paired devices
    Devices,
}

/// The `PUT /api/remote` body: the current settings with only the mode changed.
fn remote_body(current: &serde_json::Value, mode: &str) -> Result<serde_json::Value> {
    let mode = mode.trim().to_ascii_lowercase();
    if !matches!(mode.as_str(), "off" | "lan" | "tailscale") {
        anyhow::bail!("mode must be off, lan or tailscale");
    }
    let mut body = current.clone();
    if !body.is_object() {
        body = serde_json::json!({});
    }
    body["mode"] = serde_json::Value::String(mode);
    Ok(body)
}

/// Human-readable text for a pairing offer from `POST /api/devices/pair`.
fn pair_summary(offer: &serde_json::Value) -> String {
    let p = &offer["payload"];
    let mut out = format!(
        "Pairing code: {}  (scope: {}, valid for a few minutes)
",
        offer["code"].as_str().unwrap_or("?"),
        offer["scope"].as_str().unwrap_or("?")
    );
    if let Some(urls) = p["urls"].as_array() {
        for u in urls.iter().filter_map(|u| u.as_str()) {
            out.push_str(&format!("Server address: {u}
"));
        }
    }
    if let Some(fp) = p["fp"].as_str() {
        out.push_str(&format!("Certificate fingerprint: {fp}
"));
    }
    if let Some(link) = p["pair_url"].as_str() {
        out.push_str(&format!("Phone link: {link}
"));
    }
    out
}

/// A QR code drawn with block characters, for scanning straight off an SSH terminal.
fn terminal_qr(text: &str) -> Option<String> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::unicode::Dense1x2>()
            .dark_color(qrcode::render::unicode::Dense1x2::Light)
            .light_color(qrcode::render::unicode::Dense1x2::Dark)
            .build(),
    )
}

fn parse_driver(s: &str) -> DriverKind {
    match s.to_lowercase().as_str() {
        "auto" => DriverKind::Auto,
        "claude" => DriverKind::ClaudeCli,
        "codex" => DriverKind::CodexCli,
        "gemini" => DriverKind::GeminiCli,
        "antigravity" | "agy" => DriverKind::AntigravityCli,
        "opencode" => DriverKind::OpenCodeCli,
        "groq" => DriverKind::GroqApi,
        "local" => DriverKind::LocalServer,
        "openai" => DriverKind::OpenAiCompatible,
        _ => DriverKind::Mock,
    }
}

fn oxide_home() -> std::path::PathBuf {
    if let Ok(custom) = std::env::var("OXIDE_HOME") {
        return custom.into();
    }
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(|h| std::path::PathBuf::from(h).join(".oxide"))
        .unwrap_or_else(|_| ".oxide".into())
}

fn resolve_token(explicit: Option<String>) -> Result<String> {
    if let Some(t) = explicit.filter(|t| !t.trim().is_empty()) {
        return Ok(t.trim().to_string());
    }
    let path = oxide_home().join("daemon.token");
    let t = std::fs::read_to_string(&path).map_err(|e| {
        anyhow::anyhow!("no daemon token at {} ({e}); is OXIDE running?", path.display())
    })?;
    Ok(t.trim().to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let token = resolve_token(cli.token.clone())?;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {token}").parse()?,
    );
    let client = reqwest::Client::builder().default_headers(headers).build()?;
    let daemon = cli
        .daemon
        .clone()
        .or_else(|| std::fs::read_to_string(oxide_home().join("daemon.url")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:4096".into());
    let base = daemon.trim_end_matches('/');

    match cli.command {
        Commands::Status => {
            let resp: serde_json::Value = client.get(format!("{base}/api/health")).send().await?.json().await?;
            println!("{}", serde_json::to_string_pretty(&resp)?);
        }
        Commands::List => {
            let sessions: Vec<Session> = client.get(format!("{base}/api/sessions")).send().await?.json().await?;
            if sessions.is_empty() {
                println!("No active sessions.");
            } else {
                for s in sessions {
                    println!("{}  {:<22}  {:<12}  {:?}", s.id, s.name, s.branch, s.status);
                }
            }
        }
        Commands::New {
            name,
            repo,
            driver,
            prompt,
        } => {
            let created: Session = client
                .post(format!("{base}/api/sessions"))
                .json(&CreateSessionRequest {
                    name,
                    repo_path: repo,
                    driver: parse_driver(&driver),
                    model: None,
                    autonomy: None,
                    isolate_worktree: Some(true),
                })
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            println!("Created session {} ({})", created.name, created.id);
            if let Some(text) = prompt {
                let updated: Session = client
                    .post(format!("{base}/api/sessions/{}/prompt", created.id))
                    .json(&SendPromptRequest {
                        text,
                        attachments: vec![],
                    })
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                println!("Completed turn -> status: {:?}", updated.status);
            }
        }
        Commands::Export { session_id } => {
            let resp: serde_json::Value = client
                .get(format!("{base}/api/sessions/{session_id}/report"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            if let Some(md) = resp.get("markdown").and_then(|v| v.as_str()) {
                println!("{md}");
            }
        }
        Commands::HaltPc => {
            client.post(format!("{base}/api/pc-control/halt")).send().await?.error_for_status()?;
            println!("PC Control emergency kill switch engaged.");
        }
        Commands::Pair { scope } => {
            let offer: serde_json::Value = client
                .post(format!("{base}/api/devices/pair"))
                .json(&serde_json::json!({ "scope": scope.trim().to_ascii_lowercase() }))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            print!("{}", pair_summary(&offer));
            if let Some(qr) = offer["payload"]["pair_url"].as_str().and_then(terminal_qr) {
                println!("
Scan with your phone's camera:
{qr}");
            }
        }
        Commands::Remote { mode } => {
            let current: serde_json::Value = client
                .get(format!("{base}/api/remote"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let body = remote_body(&current["config"], &mode)?;
            let resp: serde_json::Value = client
                .put(format!("{base}/api/remote"))
                .json(&body)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            println!("{}", serde_json::to_string_pretty(&resp["status"])?);
        }
        Commands::Devices => {
            let devices: Vec<serde_json::Value> = client
                .get(format!("{base}/api/devices"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            if devices.is_empty() {
                println!("No paired devices.");
            }
            for d in devices {
                println!(
                    "{}  {:<20}  {:<8}  {}",
                    d["id"].as_str().unwrap_or("?"),
                    d["name"].as_str().unwrap_or(""),
                    d["scope"].as_str().unwrap_or(""),
                    d["platform"].as_str().unwrap_or("")
                );
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_body_changes_only_the_mode() {
        let current = serde_json::json!({ "mode": "off", "port": 4100, "ntfy_topic": "t", "ntfy_server": "s" });
        let body = remote_body(&current, "tailscale").expect("valid mode");
        assert_eq!(body["mode"], "tailscale");
        assert_eq!(body["port"], 4100);
        assert_eq!(body["ntfy_topic"], "t");
        assert!(remote_body(&current, "everywhere").is_err());
    }

    #[test]
    fn pair_summary_shows_code_link_and_fingerprint() {
        let offer = serde_json::json!({
            "code": "ABC123",
            "scope": "peer",
            "payload": { "urls": ["https://oxide-server.tail.ts.net:4100"], "fp": "aa:bb", "pair_url": "https://x/phone/#pair=ABC123" }
        });
        let text = pair_summary(&offer);
        assert!(text.contains("ABC123"));
        assert!(text.contains("https://oxide-server.tail.ts.net:4100"));
        assert!(text.contains("aa:bb"));
        assert!(text.contains("https://x/phone/#pair=ABC123"));
    }
}
