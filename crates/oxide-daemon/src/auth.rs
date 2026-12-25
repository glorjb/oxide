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
//! 3. **Bearer token** – `/api/*` and `/ws` require a token, either as
//!    `Authorization: Bearer <token>` or (sockets only, browsers can't set headers there)
//!    as `?token=<token>`. Two kinds exist:
//!    - the **owner token**: per-launch secret, injected into the local UI's `index.html`
//!      and written to `~/.oxide/daemon.token` for the `ox` CLI. Accepted on loopback only.
//!    - **device tokens**: issued once at pairing (phone, web client), stored only as a
//!      SHA-256 hash, revocable, and limited by scope (see [`Scope`]).
//!
//! The remote listener (LAN / Tailscale, TLS) serves the API only, never the UI page that
//! carries the owner token, and accepts device tokens only.

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use uuid::Uuid;

/// Hostnames always accepted in the `Host` header.
const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// What a paired device may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Chats, approvals, sync, the outbox and the PC-control HALT. No terminal, files,
    /// shell, browser or PC input.
    Chat,
    /// Everything except managing devices, remote access and API keys (owner only).
    Full,
    /// The user's PC syncing chats with this server: the peer link and nothing else.
    Peer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: Uuid,
    pub name: String,
    pub platform: String,
    pub scope: Scope,
    /// Unix milliseconds.
    pub created_at: i64,
    #[serde(default)]
    pub last_seen: Option<i64>,
    /// Hex SHA-256 of the device token. The token itself is never stored.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    token_sha256: String,
}

/// Who made a request (added to request extensions by the guard).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Owner,
    Device { id: Uuid, scope: Scope },
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Paired devices, persisted as JSON (hashes only) next to the database.
#[derive(Debug, Default)]
pub struct Devices {
    path: Option<PathBuf>,
    list: RwLock<Vec<Device>>,
}

impl Devices {
    pub fn load(path: PathBuf) -> Self {
        let list = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { path: Some(path), list: RwLock::new(list) }
    }

    /// Devices without their token hashes, newest first.
    pub fn list(&self) -> Vec<Device> {
        let mut out: Vec<Device> = self
            .read()
            .iter()
            .map(|d| Device { token_sha256: String::new(), ..d.clone() })
            .collect();
        out.sort_by_key(|d| std::cmp::Reverse(d.created_at));
        out
    }

    /// Registers a device and returns it with its token (shown to the device once).
    pub fn add(&self, name: &str, platform: &str, scope: Scope) -> (Device, String) {
        let token = format!("oxd_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let device = Device {
            id: Uuid::new_v4(),
            name: name.chars().take(60).collect::<String>().trim().to_string(),
            platform: platform.chars().take(30).collect(),
            scope,
            created_at: now_ms(),
            last_seen: None,
            token_sha256: sha256_hex(token.as_bytes()),
        };
        self.write().push(device.clone());
        self.save();
        (Device { token_sha256: String::new(), ..device }, token)
    }

    pub fn revoke(&self, id: Uuid) -> bool {
        let removed = {
            let mut list = self.write();
            let before = list.len();
            list.retain(|d| d.id != id);
            list.len() != before
        };
        if removed {
            self.save();
        }
        removed
    }

    fn find(&self, token: &str) -> Option<(Uuid, Scope)> {
        if !token.starts_with("oxd_") {
            return None;
        }
        let hash = sha256_hex(token.as_bytes());
        self.read()
            .iter()
            .find(|d| constant_time_eq(d.token_sha256.as_bytes(), hash.as_bytes()))
            .map(|d| (d.id, d.scope))
    }

    /// Records activity; written to disk at most every five minutes per device.
    fn touch(&self, id: Uuid) {
        let now = now_ms();
        let persist = {
            let mut list = self.write();
            let Some(d) = list.iter_mut().find(|d| d.id == id) else { return };
            let stale = d.last_seen.is_none_or(|t| now - t > 5 * 60_000);
            d.last_seen = Some(now);
            stale
        };
        if persist {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let json = serde_json::to_string_pretty(&*self.read()).unwrap_or_else(|_| "[]".into());
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, json);
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<Device>> {
        self.list.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Vec<Device>> {
        self.list.write().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Debug, Clone)]
pub struct AuthConfig {
    token: Arc<str>,
    /// Extra hostnames (without port) accepted besides loopback, e.g. a Tailscale name.
    extra_hosts: Arc<[String]>,
    devices: Arc<Devices>,
    /// True on the LAN/Tailscale listener: API only, device tokens only.
    remote: bool,
}

impl AuthConfig {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: Arc::from(token.into()),
            extra_hosts: Arc::from(Vec::new()),
            devices: Arc::default(),
            remote: false,
        }
    }

    pub fn with_devices(mut self, devices: Arc<Devices>) -> Self {
        self.devices = devices;
        self
    }

    pub fn devices(&self) -> &Arc<Devices> {
        &self.devices
    }

    /// The same credentials, for the remote listener.
    pub fn for_remote(&self) -> Self {
        Self { remote: true, ..self.clone() }
    }

    pub fn is_remote(&self) -> bool {
        self.remote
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

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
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
        || path == PEER_WS
        || path == "/api/browser/ws"
        || (path.starts_with("/api/term/") && path.ends_with("/ws"))
}

/// Device management, remote access and API keys stay with the owner (the local UI).
/// The chat-sync link between the PC and the server.
pub const PEER_WS: &str = "/api/peer/ws";

fn owner_only(path: &str) -> bool {
    ["/api/devices", "/api/remote", "/api/providers", "/api/peer/link"]
        .iter()
        .any(|p| path == *p || path.starts_with(&format!("{p}/")))
}

/// What a `Scope::Chat` device may reach.
fn chat_allowed(path: &str) -> bool {
    path == "/ws"
        || path == "/api/pc-control/halt"
        || [
            "/api/health",
            "/api/sessions",
            "/api/gates",
            "/api/sync",
            "/api/outbox",
            "/api/quotas",
            "/api/models",
            "/api/workspaces",
            "/api/prompts",
            "/api/peer/status",
            "/api/schedules",
        ]
        .iter()
        .any(|p| path == *p || path.starts_with(&format!("{p}/")))
}

fn query_token(query: Option<&str>) -> Option<&str> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("token="))
}

fn reject(status: StatusCode, msg: &str) -> Response {
    (status, axum::Json(serde_json::json!({ "error": msg }))).into_response()
}

/// What the remote listener serves without a token: the phone page (`/` redirects to it).
/// It holds no secrets; the device token lives on the phone.
pub fn is_phone_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.contains("..") || lower.contains('\\') || lower.contains("%2e") || lower.contains("%5c") || lower.contains("%2f") {
        return false;
    }
    path == "/" || path == "/index.html" || path == "/phone" || path.starts_with("/phone/")
}

pub async fn guard(State(auth): State<AuthConfig>, mut req: Request, next: Next) -> Response {
    let headers = req.headers();

    // 1. Host allow-list (DNS-rebinding defence). The remote listener is reached by IP or
    //    Tailscale name and never serves the owner token, so any host may ask it.
    let Some(host) = header_str(headers, header::HOST) else {
        return reject(StatusCode::BAD_REQUEST, "missing Host header");
    };
    if !auth.remote && !auth.host_allowed(host) {
        return reject(StatusCode::FORBIDDEN, "host not allowed");
    }

    // 2. Cross-origin browser requests are refused outright.
    // Sandboxed preview pages have an opaque origin ("null"); they may load their own files.
    let preview_path = req.uri().path().starts_with("/preview/");
    if let Some(origin) = header_str(headers, header::ORIGIN).filter(|o| !(preview_path && *o == "null")) {
        let origin_host = origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .unwrap_or("");
        if !origin_host.eq_ignore_ascii_case(host) {
            return reject(StatusCode::FORBIDDEN, "cross-origin request refused");
        }
    }

    let path = req.uri().path().to_string();
    let protected = path == "/ws" || path.starts_with("/api/") || path == "/api";
    if auth.remote && !protected && !is_phone_path(&path) {
        return reject(StatusCode::NOT_FOUND, "OXIDE remote API. Pair this device in OXIDE → Settings → DEVICES.");
    }
    // The MCP endpoint for CLI drivers (loopback only, see above): each chat has its own
    // token derived from the owner token, recomputed here so nothing is stored.
    if let Some(rest) = path.strip_prefix("/mcp/") {
        let bearer = header_str(headers, header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer "));
        let ok = match (rest.parse::<uuid::Uuid>(), bearer) {
            (Ok(sid), Some(t)) => {
                constant_time_eq(t.as_bytes(), oxide_core::mcp::session_token(auth.token(), sid).as_bytes())
            }
            _ => false,
        };
        if !ok {
            return reject(StatusCode::UNAUTHORIZED, "missing or invalid token");
        }
        return next.run(req).await;
    }
    // Pairing is how a device gets a token, so it needs none (the one-time code is the secret).
    if path == "/api/pair" {
        return next.run(req).await;
    }

    // 3. Token for the API and the sockets.
    if protected {
        let bearer = header_str(headers, header::AUTHORIZATION)
            .and_then(|v| v.strip_prefix("Bearer "));
        let presented = bearer.or_else(|| {
            // Browsers cannot set headers on a WebSocket, so sockets take `?token=`.
            if is_socket_path(&path) {
                query_token(req.uri().query())
            } else {
                None
            }
        });
        let caller = match presented {
            Some(t) if !auth.remote && auth.token_matches(t) => Caller::Owner,
            Some(t) => match auth.devices.find(t) {
                Some((id, scope)) => Caller::Device { id, scope },
                None => return reject(StatusCode::UNAUTHORIZED, "missing or invalid token"),
            },
            None => return reject(StatusCode::UNAUTHORIZED, "missing or invalid token"),
        };
        if let Caller::Device { id, scope } = caller {
            if owner_only(&path) {
                return reject(StatusCode::FORBIDDEN, "only the OXIDE desktop app can do this");
            }
            if scope == Scope::Peer && path != PEER_WS {
                return reject(StatusCode::FORBIDDEN, "this device is paired for chat sync only");
            }
            if scope != Scope::Peer && path == PEER_WS {
                return reject(StatusCode::FORBIDDEN, "only a PC paired for chat sync can open this");
            }
            if scope == Scope::Chat && !chat_allowed(&path) {
                return reject(StatusCode::FORBIDDEN, "this device is paired for chat only");
            }
            auth.devices.touch(id);
        }
        req.extensions_mut().insert(caller);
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

    #[test]
    fn device_tokens_are_hashed_scoped_and_revocable() {
        let devices = Devices::default();
        let (dev, token) = devices.add("Pixel", "android", Scope::Chat);
        assert!(token.starts_with("oxd_") && token.len() > 60);
        assert!(devices.list()[0].token_sha256.is_empty(), "hash is never listed");
        assert_eq!(devices.find(&token), Some((dev.id, Scope::Chat)));
        assert_eq!(devices.find("oxd_wrong"), None);
        assert_eq!(devices.find(&token[..token.len() - 1]), None);
        assert!(devices.revoke(dev.id));
        assert_eq!(devices.find(&token), None);
        assert!(!devices.revoke(dev.id));
    }

    #[test]
    fn phone_paths() {
        assert!(is_phone_path("/"));
        assert!(is_phone_path("/phone/"));
        assert!(is_phone_path("/phone/app.js"));
        assert!(!is_phone_path("/js/core.js"));
        assert!(!is_phone_path("/phone/../js/core.js"));
        assert!(!is_phone_path("/phone/%2e%2e/js/core.js"));
        assert!(!is_phone_path("/phone/..%5cjs"));
        assert!(!is_phone_path("/phonebook"));
    }

    #[test]
    fn scopes() {
        assert!(owner_only("/api/devices/pair"));
        assert!(owner_only("/api/providers"));
        assert!(!owner_only("/api/devicesx"));
        assert!(chat_allowed("/api/sessions/1/prompt"));
        assert!(chat_allowed("/api/pc-control/halt"));
        assert!(chat_allowed("/ws"));
        assert!(!chat_allowed("/api/pc-control/action"));
        assert!(!chat_allowed("/api/term"));
        assert!(!chat_allowed("/api/shell/run"));
        assert!(!chat_allowed("/api/fs/read"));
        assert!(chat_allowed("/api/schedules"), "the phone manages scheduled tasks");
        assert!(chat_allowed("/api/schedules/1/run"));
    }
}
