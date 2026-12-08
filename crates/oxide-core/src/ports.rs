use oxide_protocol::DetectedPort;
use std::time::Duration;
use tokio::net::TcpStream;

const COMMON_DEV_PORTS: &[(u16, &str)] = &[
    (3000, "Web App"),
    (3001, "API / Web"),
    (4000, "Dev Server"),
    (4173, "Vite Preview"),
    (5173, "Vite Dev"),
    (8000, "Local Server / vLLM"),
    (8080, "HTTP Server"),
    (8787, "Workers Dev"),
    (11434, "Ollama"),
];

/// Non-blocking localhost port scanner for auto-detecting active dev servers
/// so OXIDE can surface 1-click "Open in WEB Browser Tab" pills.
pub async fn scan_local_dev_ports() -> Vec<DetectedPort> {
    let mut handles = Vec::with_capacity(COMMON_DEV_PORTS.len());

    for &(port, label) in COMMON_DEV_PORTS {
        handles.push(tokio::spawn(async move {
            let addr = format!("127.0.0.1:{port}");
            let is_open = tokio::time::timeout(Duration::from_millis(80), TcpStream::connect(&addr))
                .await
                .map(|r| r.is_ok())
                .unwrap_or(false);
            if is_open {
                Some(DetectedPort {
                    port,
                    url: format!("http://localhost:{port}"),
                    label: label.to_string(),
                })
            } else {
                None
            }
        }));
    }

    let mut found = Vec::new();
    for handle in handles {
        if let Ok(Some(dp)) = handle.await {
            found.push(dp);
        }
    }
    found.sort_by_key(|p| p.port);
    found
}
