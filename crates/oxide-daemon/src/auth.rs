//! Request guard for the local daemon.
//!
//! Three independent checks run on every request:
//!
//! 1. **Host allow-list** – the `Host` header must name a loopback host (or a host the
//!    user explicitly allowed). This defeats DNS-rebinding, where a hostile site points
//!    its own domain at 127.0.0.1 to become "same-origin" with the daemon.
//! 2. **Origin match** – if the browser sends an `Origin` header it must be exactly the
//!    daemon's own origin. Browsers always send it on cross-site `fetch`, form posts and
//!    WebSocket handshakes, so another web page can never drive the API.
//! 3. **Bearer token** – `/api/*` and `/ws` require the per-launch secret, either as
//!    `Authorization: Bearer <token>` or (WebSocket only, browsers can't set headers there)
//!    as `?token=<token>`. The UI receives the token injected into `index.html`; the `ox`
//!    CLI reads it from `~/.oxide/daemon.token`.

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{path::Path, sync::Arc};

/// Hostnames always accepted in the `Host` header.
const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

#[derive(Debug, Clone)]
pub struct AuthConfig {
    token: Arc<str>,
    /// Extra hostnames (without port) accepted besides loopback, e.g. a Tailscale name.
    extra_hosts: Arc<[String]>,
}

impl AuthConfig {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: Arc::from(token.into()),
            extra_hosts: Arc::from(Vec::new()),
        }
    }

    pub fn with_extra_hosts(mut self, hosts: Vec<String>) -> Self {
        self.extra_hosts = Arc::from(hosts);
        self
    }

    /// Creates a fresh random 64-hex-char token (two v4 UUIDs, ~244 bits of OS randomness).
    pub fn generate() -> Self {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        Self::new(token)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// Writes the token to `path` so local tools (`ox`) can authenticate.
    pub fn persist(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.token.as_bytes())
    }

    fn host_allowed(&self, host_header: &str) -> bool {
        let name = strip_port(host_header);
        LOOPBACK_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(name))
            || self.extra_hosts.iter().any(|h| h.eq_ignore_ascii_case(name))
    }

    fn token_matches(&self, candidate: &str) -> bool {
        constant_time_eq(self.token.as_bytes(), candidate.as_bytes())
    }
}

/// `host:port` / `[v6]:port` / `host` -> host part.
fn strip_port(host: &str) -> &str {
    if host.starts_with('[') {
        return match host.find(']') {
            Some(end) => &host[..=end],
            None => host,
        };
    }
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The event socket and terminal sockets (`/api/term/{id}/ws`).
fn is_socket_path(path: &str) -> bool {
    path == "/ws"
        || path == "/api/browser/ws"
        || (path.starts_with("/api/term/") && path.ends_with("/ws"))
}

fn query_token(query: Option<&str>) -> Option<&str> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("token="))
}

fn reject(status: StatusCode, msg: &str) -> Response {
    (status, axum::Json(serde_json::json!({ "error": msg }))).into_response()
}

pub async fn guard(State(auth): State<AuthConfig>, req: Request, next: Next) -> Response {
    let headers = req.headers();

    // 1. Host allow-list (DNS-rebinding defence).
    let Some(host) = header_str(headers, header::HOST) else {
        return reject(StatusCode::BAD_REQUEST, "missing Host header");
    };
    if !auth.host_allowed(host) {
        return reject(StatusCode::FORBIDDEN, "host not allowed");
    }

    // 2. Cross-origin browser requests are refused outright.
    if let Some(origin) = header_str(headers, header::ORIGIN) {
        let origin_host = origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .unwrap_or("");
        if !origin_host.eq_ignore_ascii_case(host) {
            return reject(StatusCode::FORBIDDEN, "cross-origin request refused");
        }
    }

    // 3. Token for the API and the event socket.
    let path = req.uri().path();
    let protected = path == "/ws" || path.starts_with("/api/") || path == "/api";
    if protected {
        let bearer = header_str(headers, header::AUTHORIZATION)
            .and_then(|v| v.strip_prefix("Bearer "));
        let presented = bearer.or_else(|| {
            // Browsers cannot set headers on a WebSocket, so sockets take `?token=`.
            if is_socket_path(path) {
                query_token(req.uri().query())
            } else {
                None
            }
        });
        match presented {
            Some(t) if auth.token_matches(t) => {}
            _ => return reject(StatusCode::UNAUTHORIZED, "missing or invalid token"),
        }
    }

    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ports() {
        assert_eq!(strip_port("127.0.0.1:4096"), "127.0.0.1");
        assert_eq!(strip_port("localhost"), "localhost");
        assert_eq!(strip_port("[::1]:4096"), "[::1]");
    }

    #[test]
    fn host_allow_list() {
        let a = AuthConfig::new("t").with_extra_hosts(vec!["my-pc.tailnet.ts.net".into()]);
        assert!(a.host_allowed("127.0.0.1:4096"));
        assert!(a.host_allowed("LOCALHOST:1"));
        assert!(a.host_allowed("my-pc.tailnet.ts.net:4096"));
        assert!(!a.host_allowed("evil.example:4096"));
        assert!(!a.host_allowed("127.0.0.1.evil.example"));
    }

    #[test]
    fn token_compare() {
        let a = AuthConfig::new("abc");
        assert!(a.token_matches("abc"));
        assert!(!a.token_matches("abd"));
        assert!(!a.token_matches("ab"));
        assert_eq!(query_token(Some("x=1&token=abc")), Some("abc"));
        assert!(is_socket_path("/ws"));
        assert!(is_socket_path("/api/term/5f0c/ws"));
        assert!(is_socket_path("/api/browser/ws"));
        assert!(!is_socket_path("/api/sessions"));
        assert!(!is_socket_path("/api/term/5f0c/input"));
    }
}
