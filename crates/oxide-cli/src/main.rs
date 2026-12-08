use anyhow::Result;
use clap::{Parser, Subcommand};
use oxide_protocol::{CreateSessionRequest, DriverKind, SendPromptRequest, Session};
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "ox", about = "OXIDE companion CLI for the local Rust multi-agent daemon")]
struct Cli {
    #[arg(long, default_value = "http://127.0.0.1:4096")]
    daemon: String,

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
}

fn parse_driver(s: &str) -> DriverKind {
    match s.to_lowercase().as_str() {
        "claude" => DriverKind::ClaudeCli,
        "codex" => DriverKind::CodexCli,
        "gemini" => DriverKind::GeminiCli,
        "opencode" => DriverKind::OpenCodeCli,
        "groq" => DriverKind::GroqApi,
        "local" => DriverKind::LocalServer,
        "openai" => DriverKind::OpenAiCompatible,
        _ => DriverKind::Mock,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let client = reqwest::Client::new();
    let base = cli.daemon.trim_end_matches('/');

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
    }

    Ok(())
}
