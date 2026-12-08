use std::{net::SocketAddr, path::PathBuf};
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "oxide_daemon=info,oxide_core=info".into()),
        )
        .init();

    let ui_dir = std::env::var("OXIDE_UI_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("ui"));

    let port: u16 = std::env::var("OXIDE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(4096);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let role = match std::env::var("OXIDE_ROLE") {
        Ok(r) if r.trim().eq_ignore_ascii_case("server") => oxide_protocol::MachineRole::Server,
        _ => oxide_protocol::MachineRole::Pc,
    };
    let (bound, handle) = oxide_daemon::spawn_daemon_with_role(addr, ui_dir, role).await?;
    info!("OXIDE daemon listening on http://{bound}");
    handle.await?;
    Ok(())
}
