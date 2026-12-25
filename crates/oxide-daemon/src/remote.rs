//! Remote access: everything a phone app or a web client needs, without building either.
//!
//! - **Pairing**: the desktop shows a QR code holding the daemon's addresses, its TLS
//!   certificate fingerprint and a one-time code. The device trades the code for its own
//!   token (`POST /api/pair`), which the owner can revoke at any time.
//! - **Remote listener**: off by default. LAN mode binds all interfaces; Tailscale mode binds
//!   only the Tailscale address. Tailscale mode asks Tailscale for a real HTTPS certificate
//!   for the PC's `*.ts.net` name (renewed daily), so a phone browser trusts it. Otherwise,
//!   and if that fails, the listener uses a self-signed certificate the device pins by
//!   fingerprint (from the QR code).
//! - **Phone page**: the listener serves `ui/phone/` at `/phone/`, an installable web app
//!   that pairs with the QR code. It never serves the desktop page or its owner token.
//! - **Sync**: every engine event gets a sequence number in an in-memory log, so a device
//!   that was offline asks for "events since N" instead of reloading everything.
//! - **Outbox**: prompts queued on a device while offline are delivered once, even if the
//!   device retries (`client_msg_id` makes them idempotent).
//! - **Push**: optional ntfy topic for "needs approval" and "finished" notifications.
//!
//! The protocol is described in `docs/REMOTE.md`.

use oxide_core::quiet::Quiet;
use crate::auth::{AuthConfig, Devices, Scope, now_ms};
use oxide_protocol::{OxideEvent, SessionStatus};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Events kept for `GET /api/sync/events`. Older ones mean the device must reload.
const LOG_CAP: usize = 2000;
/// Outbox message ids remembered for de-duplication.
const OUTBOX_SEEN_CAP: usize = 1000;
const PAIR_CODE_TTL: Duration = Duration::from_secs(5 * 60);
/// Wrong pairing codes allowed per minute before `/api/pair` answers 429.
const PAIR_FAILS_PER_MIN: usize = 10;
/// No 0/O/1/I/L: the code may be typed by hand when a camera isn't available.
const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMode {
    #[default]
    Off,
    /// All interfaces: phones on the same Wi-Fi.
    Lan,
    /// Only the Tailscale address: reachable from anywhere on the user's tailnet, nowhere else.
    Tailscale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfig {
    #[serde(default)]
    pub mode: RemoteMode,
    #[serde(default = "default_port")]
    pub port: u16,
    /// ntfy topic for push notifications; empty = off.
    #[serde(default)]
    pub ntfy_topic: String,
    #[serde(default = "default_ntfy")]
    pub ntfy_server: String,
}

fn default_port() -> u16 {
    4100
}
fn default_ntfy() -> String {
    "https://ntfy.sh".into()
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self { mode: RemoteMode::Off, port: default_port(), ntfy_topic: String::new(), ntfy_server: default_ntfy() }
    }
}

/// Which certificate the remote listener presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CertKind {
    /// OXIDE's own certificate: apps pin it, browsers warn once.
    #[default]
    SelfSigned,
    /// Let's Encrypt certificate for the PC's `*.ts.net` name, issued through Tailscale.
    Tailscale,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct RemoteStatus {
    pub running: bool,
    /// Addresses a device can use (https).
    pub urls: Vec<String>,
    /// SHA-256 of the TLS certificate (hex), pinned by devices.
    pub fingerprint: String,
    pub cert: CertKind,
    /// Something the owner may want to fix, e.g. why the Tailscale certificate is not in use.
    pub note: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PairOffer {
    pub code: String,
    pub expires_at: i64,
    pub scope: Scope,
    /// The JSON encoded in the QR code.
    pub payload: serde_json::Value,
    /// The QR code as an SVG document.
    pub qr_svg: String,
}

struct PairCode {
    code: String,
    scope: Scope,
    expires: Instant,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoggedEvent {
    pub seq: u64,
    pub ts: i64,
    pub event: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct SyncPage {
    /// Changes when the daemon restarts; sequence numbers start over then.
    pub boot_id: Uuid,
    pub latest_seq: u64,
    /// True when `since` is older than the log: reload sessions, then sync from `latest_seq`.
    pub reset: bool,
    pub events: Vec<LoggedEvent>,
}

#[derive(Default)]
struct EventLog {
    next_seq: u64,
    events: VecDeque<LoggedEvent>,
}

struct Running {
    server: JoinHandle<()>,
    acceptor: JoinHandle<()>,
    renew: Option<JoinHandle<()>>,
}

pub struct RemoteHub {
    home: PathBuf,
    pub devices: Arc<Devices>,
    boot_id: Uuid,
    config: Mutex<RemoteConfig>,
    status: Arc<Mutex<RemoteStatus>>,
    pairing: Mutex<Vec<PairCode>>,
    pair_failures: Mutex<VecDeque<Instant>>,
    log: Mutex<EventLog>,
    outbox_seen: Mutex<VecDeque<String>>,
    running: Mutex<Option<Running>>,
    /// The PC holds its alerts while linked to its server, which alerts for every chat.
    quiet: std::sync::atomic::AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl RemoteHub {
    pub fn load(home: &Path) -> Self {
        let config = std::fs::read_to_string(home.join("remote.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let outbox_seen = std::fs::read_to_string(home.join("remote").join("outbox_seen.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            home: home.to_path_buf(),
            devices: Arc::new(Devices::load(home.join("devices.json"))),
            boot_id: Uuid::new_v4(),
            config: Mutex::new(config),
            status: Arc::new(Mutex::new(RemoteStatus::default())),
            pairing: Mutex::new(Vec::new()),
            pair_failures: Mutex::new(VecDeque::new()),
            log: Mutex::new(EventLog::default()),
            outbox_seen: Mutex::new(outbox_seen),
            running: Mutex::new(None),
            quiet: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Holds (true) or resumes (false) push alerts; events are still recorded.
    pub fn set_alerts_quiet(&self, on: bool) {
        self.quiet.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// An ntfy topic is set, so this machine sends phone alerts.
    pub fn alerts_set_up(&self) -> bool {
        !lock(&self.config).ntfy_topic.trim().is_empty()
    }

    #[cfg(test)]
    pub(crate) fn set_ntfy_topic_for_test(&self, topic: &str) {
        lock(&self.config).ntfy_topic = topic.into();
    }

    pub fn alerts_quiet(&self) -> bool {
        self.quiet.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// For tests: nothing is read from or written to disk except under `home`.
    pub fn in_memory(home: &Path) -> Self {
        Self::load(home)
    }

    pub fn config(&self) -> RemoteConfig {
        lock(&self.config).clone()
    }

    pub fn status(&self) -> RemoteStatus {
        let mut st = lock(&self.status).clone();
        if st.fingerprint.is_empty() {
            st.fingerprint = cert_fingerprint(&self.home).unwrap_or_default();
        }
        st
    }

    pub fn boot_id(&self) -> Uuid {
        self.boot_id
    }

    /// Saves the config and (re)starts or stops the remote listener to match it.
    pub async fn apply(&self, config: RemoteConfig, auth: &AuthConfig, state: crate::AppState) -> RemoteStatus {
        let config = RemoteConfig { port: config.port.max(1024), ..config };
        let previous = std::mem::replace(&mut *lock(&self.config), config.clone());
        if let Ok(json) = serde_json::to_string_pretty(&config) {
            let _ = std::fs::write(self.home.join("remote.json"), json);
        }
        // Only a new mode or port needs the listener restarted (not e.g. the ntfy topic).
        let running = lock(&self.running).is_some();
        if running && previous.mode == config.mode && previous.port == config.port {
            return self.status();
        }
        self.stop();
        let status = match self.start(&config, auth, state).await {
            Ok(st) => st,
            Err(e) => RemoteStatus { error: Some(e.to_string()), ..Default::default() },
        };
        *lock(&self.status) = status.clone();
        self.status()
    }

    fn stop(&self) {
        if let Some(r) = lock(&self.running).take() {
            r.acceptor.abort();
            r.server.abort();
            if let Some(renew) = r.renew {
                renew.abort();
            }
        }
    }

    async fn start(&self, config: &RemoteConfig, auth: &AuthConfig, state: crate::AppState) -> anyhow::Result<RemoteStatus> {
        let (bind_ip, mut urls, ts_name): (IpAddr, Vec<String>, Option<String>) = match config.mode {
            RemoteMode::Off => return Ok(RemoteStatus::default()),
            RemoteMode::Lan => {
                let ip = lan_ip().ok_or_else(|| anyhow::anyhow!("no LAN address found (is Wi-Fi/Ethernet connected?)"))?;
                (IpAddr::V4(Ipv4Addr::UNSPECIFIED), vec![format!("https://{ip}:{}", config.port)], None)
            }
            RemoteMode::Tailscale => {
                let (ip, name) = tailscale_identity().await?;
                let mut urls = vec![];
                if let Some(name) = &name {
                    urls.push(format!("https://{name}:{}", config.port));
                }
                urls.push(format!("https://{ip}:{}", config.port));
                (IpAddr::V4(ip), urls, name)
            }
        };
        urls.dedup();

        let mut note = None;
        let mut cert = CertKind::SelfSigned;
        let issued = match &ts_name {
            Some(name) => match tailscale_cert(&self.home, name).await {
                Ok(ck) => {
                    cert = CertKind::Tailscale;
                    // The certificate names the PC, not its 100.x address.
                    urls.retain(|u| u.contains(name.as_str()));
                    Some(ck)
                }
                Err(e) => {
                    note = Some(format!(
                        "Using OXIDE's own certificate, so a phone browser warns once. For a trusted one, turn on \
                         MagicDNS and HTTPS Certificates in the Tailscale admin console (DNS page), then switch \
                         TAILSCALE off and on. Tailscale said: {e}"
                    ));
                    None
                }
            },
            None if config.mode == RemoteMode::Tailscale => {
                note = Some("MagicDNS is off in Tailscale, so the phone uses the 100.x address and a browser warns once.".into());
                None
            }
            None => None,
        };
        let (key, fingerprint) = match issued {
            Some(ck) => ck,
            None => self_signed(&self.home)?,
        };
        let slot = Arc::new(CertSlot(std::sync::RwLock::new(Arc::new(key))));
        let local = self.serve_tls(SocketAddr::new(bind_ip, config.port), Arc::clone(&slot), auth, state).await?;
        if cert == CertKind::Tailscale
            && let Some(name) = ts_name
            && let Some(running) = lock(&self.running).as_mut()
        {
            running.renew = Some(self.spawn_renewal(slot, name));
        }
        tracing::info!("OXIDE remote listener on {local} ({:?}, {:?} certificate)", config.mode, cert);
        Ok(RemoteStatus { running: true, urls, fingerprint, cert, note, error: None })
    }

    /// Asks Tailscale for the certificate once a day. Tailscale only reissues it when it is
    /// close to expiry, and open connections keep working across the swap.
    fn spawn_renewal(&self, slot: Arc<CertSlot>, name: String) -> JoinHandle<()> {
        let home = self.home.clone();
        let status = Arc::clone(&self.status);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
                match tailscale_cert(&home, &name).await {
                    Ok((key, fp)) => {
                        if let Ok(mut current) = slot.0.write() {
                            *current = Arc::new(key);
                        }
                        lock(&status).fingerprint = fp;
                    }
                    Err(e) => tracing::warn!("Tailscale certificate renewal failed: {e}"),
                }
            }
        })
    }

    /// Serves the API over TLS on `addr` with remote-listener rules.
    async fn serve_tls(
        &self,
        addr: SocketAddr,
        slot: Arc<CertSlot>,
        auth: &AuthConfig,
        state: crate::AppState,
    ) -> anyhow::Result<SocketAddr> {
        let tls = server_config(slot)?;
        let tcp = TcpListener::bind(addr)
            .await
            .map_err(|e| anyhow::anyhow!("could not listen on port {}: {e}", addr.port()))?;
        let local = tcp.local_addr()?;
        let (tx, rx) = mpsc::channel(64);
        let acceptor = tokio::spawn(accept_tls(tcp, tokio_rustls::TlsAcceptor::from(tls), tx));
        let remote_state = crate::AppState { auth: auth.for_remote(), ..state };
        let app = crate::build_router(remote_state);
        let server = tokio::spawn(async move {
            let _ = axum::serve(TlsIncoming { rx, local }, app).await;
        });
        *lock(&self.running) = Some(Running { server, acceptor, renew: None });
        Ok(local)
    }

    #[cfg(test)]
    pub(crate) async fn serve_tls_for_test(&self, auth: &AuthConfig, state: crate::AppState) -> anyhow::Result<SocketAddr> {
        let (key, _) = self_signed(&self.home)?;
        let slot = Arc::new(CertSlot(std::sync::RwLock::new(Arc::new(key))));
        self.serve_tls(SocketAddr::from(([127, 0, 0, 1], 0)), slot, auth, state).await
    }

    /// A one-time pairing code and its QR code.
    pub fn new_pairing(&self, scope: Scope) -> anyhow::Result<PairOffer> {
        let code = random_code(10);
        let expires_at = now_ms() + PAIR_CODE_TTL.as_millis() as i64;
        {
            let mut codes = lock(&self.pairing);
            codes.retain(|c| c.expires > Instant::now());
            codes.push(PairCode { code: code.clone(), scope, expires: Instant::now() + PAIR_CODE_TTL });
        }
        let status = self.status();
        // With an address, the QR code is a link: the phone's camera opens the phone page,
        // which pairs by itself. The code rides in the `#fragment`, which never leaves the phone.
        let pair_url = status.urls.first().map(|u| {
            let scope_name = serde_json::to_value(scope).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            format!("{u}/phone/#pair={code}&scope={scope_name}&fp={}", status.fingerprint)
        });
        let payload = serde_json::json!({
            "v": 1,
            "app": "oxide",
            "urls": status.urls,
            "fp": status.fingerprint,
            "trusted": status.cert == CertKind::Tailscale,
            "code": code,
            "scope": scope,
            "expires_at": expires_at,
            "pair_url": pair_url,
        });
        let qr_text = pair_url.clone().unwrap_or_else(|| payload.to_string());
        let qr = qrcode::QrCode::new(qr_text.as_bytes()).map_err(|e| anyhow::anyhow!("QR code: {e:?}"))?;
        let qr_svg = qr
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(220, 220)
            .quiet_zone(true)
            .build();
        Ok(PairOffer { code, expires_at, scope, payload, qr_svg })
    }

    /// Trades a pairing code for a device token. Codes work once.
    pub fn redeem(&self, code: &str, name: &str, platform: &str) -> Result<(crate::auth::Device, String), PairError> {
        {
            let mut fails = lock(&self.pair_failures);
            while fails.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
                fails.pop_front();
            }
            if fails.len() >= PAIR_FAILS_PER_MIN {
                return Err(PairError::TooManyAttempts);
            }
        }
        let wanted = code.trim().to_ascii_uppercase().replace(['-', ' '], "");
        let scope = {
            let mut codes = lock(&self.pairing);
            codes.retain(|c| c.expires > Instant::now());
            let pos = codes.iter().position(|c| crate::auth::constant_time_eq(c.code.as_bytes(), wanted.as_bytes()));
            pos.map(|i| codes.remove(i).scope)
        };
        let Some(scope) = scope else {
            lock(&self.pair_failures).push_back(Instant::now());
            return Err(PairError::BadCode);
        };
        let name = if name.trim().is_empty() { "Unnamed device" } else { name };
        Ok(self.devices.add(name, platform, scope))
    }

    /// Adds an engine event to the sync log. Streaming deltas are skipped (the finished turn
    /// arrives as a timeline entry) and session timelines are left out (fetched on demand).
    pub fn record(&self, event: &OxideEvent) {
        if matches!(event, OxideEvent::ThinkingDelta { .. } | OxideEvent::AssistantDelta { .. }) {
            return;
        }
        let Ok(mut value) = serde_json::to_value(event) else { return };
        if let Some(session) = value.get_mut("session").and_then(|s| s.as_object_mut())
            && let Some(tl) = session.get("timeline").and_then(|t| t.as_array()).map(|t| t.len())
        {
            session.insert("timeline".into(), serde_json::json!([]));
            session.insert("timeline_len".into(), serde_json::json!(tl));
            session.insert("timeline_lazy".into(), serde_json::json!(true));
        }
        let mut log = lock(&self.log);
        log.next_seq += 1;
        let seq = log.next_seq;
        log.events.push_back(LoggedEvent { seq, ts: now_ms(), event: value });
        if log.events.len() > LOG_CAP {
            log.events.pop_front();
        }
    }

    pub fn events_since(&self, since: u64, limit: usize) -> SyncPage {
        let log = lock(&self.log);
        let oldest = log.events.front().map(|e| e.seq).unwrap_or(log.next_seq + 1);
        let reset = since + 1 < oldest && since < log.next_seq;
        let events = log
            .events
            .iter()
            .filter(|e| e.seq > since)
            .take(limit.clamp(1, 1000))
            .cloned()
            .collect();
        SyncPage { boot_id: self.boot_id, latest_seq: log.next_seq, reset, events }
    }

    /// True the first time an outbox id is seen.
    pub fn outbox_first_time(&self, client_msg_id: &str) -> bool {
        let mut seen = lock(&self.outbox_seen);
        if seen.iter().any(|s| s == client_msg_id) {
            return false;
        }
        seen.push_back(client_msg_id.to_string());
        while seen.len() > OUTBOX_SEEN_CAP {
            seen.pop_front();
        }
        let dir = self.home.join("remote");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string(&*seen) {
            let _ = std::fs::write(dir.join("outbox_seen.json"), json);
        }
        true
    }

    /// Records every engine event and sends push notifications. Runs for the daemon's life.
    pub fn spawn_recorder(self: &Arc<Self>, mut rx: tokio::sync::broadcast::Receiver<OxideEvent>) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let http = reqwest::Client::new();
            let mut sessions: HashMap<Uuid, (String, SessionStatus)> = HashMap::new();
            loop {
                let event = match rx.recv().await {
                    Ok(e) => e,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                hub.record(&event);
                let note = push_note(&event, &mut sessions);
                let cfg = hub.config();
                if let Some((title, body)) = note
                    && !cfg.ntfy_topic.trim().is_empty()
                    && !hub.alerts_quiet()
                {
                    let url = format!("{}/{}", cfg.ntfy_server.trim_end_matches('/'), cfg.ntfy_topic.trim());
                    let req = http.post(url).header("Title", title).header("Tags", "robot").body(body);
                    tokio::spawn(async move {
                        let _ = req.timeout(Duration::from_secs(10)).send().await;
                    });
                }
            }
        });
    }
}

#[derive(Debug)]
pub enum PairError {
    BadCode,
    TooManyAttempts,
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadCode => "pairing code is wrong or expired",
            Self::TooManyAttempts => "too many wrong pairing codes; wait a minute",
        })
    }
}

/// What to tell the phone, if anything. Only titles and kinds: no commands or file contents
/// leave the PC through the push service.
fn push_note(event: &OxideEvent, sessions: &mut HashMap<Uuid, (String, SessionStatus)>) -> Option<(String, String)> {
    match event {
        OxideEvent::SessionCreated { session } | OxideEvent::SessionUpdated { session } => {
            let prev = sessions.insert(session.id, (session.name.clone(), session.status));
            let was_busy = prev.is_some_and(|(_, s)| matches!(s, SessionStatus::Thinking | SessionStatus::Running));
            match session.status {
                SessionStatus::Idle | SessionStatus::ReadyToReview if was_busy => {
                    Some(("OXIDE: finished".into(), format!("{} is done", session.name)))
                }
                SessionStatus::Error if was_busy => Some(("OXIDE: error".into(), format!("{} stopped with an error", session.name))),
                _ => None,
            }
        }
        OxideEvent::ApprovalRequested { request } => {
            let title = sessions.get(&request.session_id).map(|(t, _)| t.as_str()).unwrap_or("A chat");
            Some(("OXIDE: needs approval".into(), format!("{title} is waiting at the gate ({:?})", request.kind)))
        }
        OxideEvent::PcControlHalted { .. } => Some(("OXIDE: PC control halted".into(), "PC control was turned off".into())),
        _ => None,
    }
}

fn random_code(len: usize) -> String {
    // UUID v4 bytes come from the OS RNG; one byte per character, rejection-free is fine
    // because 256 % 31 bias is negligible next to the 5-minute lifetime and rate limit.
    let mut out = String::with_capacity(len);
    while out.len() < len {
        for b in Uuid::new_v4().as_bytes() {
            if out.len() == len {
                break;
            }
            out.push(CODE_ALPHABET[usize::from(*b) % CODE_ALPHABET.len()] as char);
        }
    }
    out
}

/// The address other machines on the LAN reach this PC at (no packet is sent).
fn lan_ip() -> Option<IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

fn tailscale_bin() -> anyhow::Result<PathBuf> {
    oxide_core::drivers::resolve_cli_binary("tailscale")
        .or_else(|| {
            let p = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
            p.exists().then_some(p)
        })
        .ok_or_else(|| anyhow::anyhow!("Tailscale is not installed (https://tailscale.com/download)"))
}

/// Tailscale IPv4 and MagicDNS name, from the `tailscale` CLI.
async fn tailscale_identity() -> anyhow::Result<(Ipv4Addr, Option<String>)> {
    let bin = tailscale_bin()?;
    let out = tokio::process::Command::new(&bin).quiet().args(["ip", "-4"]).output().await?;
    let ip: Ipv4Addr = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .and_then(|l| l.trim().parse().ok())
        .ok_or_else(|| anyhow::anyhow!("Tailscale is not connected (no 100.x address). Sign in to Tailscale first."))?;
    let name = tokio::process::Command::new(&bin).quiet()
        .args(["status", "--json"])
        .output()
        .await
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .and_then(|v| v.pointer("/Self/DNSName").and_then(|n| n.as_str()).map(|s| s.trim_end_matches('.').to_string()))
        .filter(|n| !n.is_empty());
    Ok((ip, name))
}

/// The certificate the listener presents. Swapped in place when Tailscale renews it.
struct CertSlot(std::sync::RwLock<Arc<rustls::sign::CertifiedKey>>);

impl std::fmt::Debug for CertSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CertSlot")
    }
}

impl rustls::server::ResolvesServerCert for CertSlot {
    fn resolve(&self, _hello: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
        self.0.read().ok().map(|k| Arc::clone(&k))
    }
}

fn certified_key(
    chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
) -> anyhow::Result<(rustls::sign::CertifiedKey, String)> {
    let leaf = chain.first().ok_or_else(|| anyhow::anyhow!("empty certificate chain"))?;
    let fingerprint = crate::auth::sha256_hex(leaf);
    let signer = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| anyhow::anyhow!("TLS key: {e}"))?;
    Ok((rustls::sign::CertifiedKey::new(chain, signer), fingerprint))
}

fn server_config(slot: Arc<CertSlot>) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(slot);
    Ok(Arc::new(config))
}

/// This machine's name: `COMPUTERNAME` on Windows, `HOSTNAME` or `/etc/hostname` on Linux.
pub fn machine_name() -> String {
    machine_name_from(
        std::env::var("COMPUTERNAME").ok(),
        std::env::var("HOSTNAME").ok(),
        std::fs::read_to_string("/etc/hostname").ok(),
    )
}

fn machine_name_from(computername: Option<String>, hostname: Option<String>, etc_hostname: Option<String>) -> String {
    [computername, hostname, etc_hostname]
        .into_iter()
        .flatten()
        .map(|n| n.trim().to_string())
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| "oxide".into())
}

/// Loads (or creates once) the self-signed certificate devices pin.
fn self_signed(home: &Path) -> anyhow::Result<(rustls::sign::CertifiedKey, String)> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let dir = home.join("remote");
    let (cert_path, key_path) = (dir.join("cert.der"), dir.join("key.der"));
    if !cert_path.exists() || !key_path.exists() {
        std::fs::create_dir_all(&dir)?;
        let host = machine_name();
        let ck = rcgen::generate_simple_self_signed(vec![host.to_lowercase(), "localhost".into()])?;
        std::fs::write(&key_path, ck.signing_key.serialize_der())?;
        std::fs::write(&cert_path, ck.cert.der())?;
    }
    let cert = std::fs::read(&cert_path)?;
    let key = std::fs::read(&key_path)?;
    certified_key(vec![CertificateDer::from(cert)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
}

/// A Let's Encrypt certificate for `name` (the PC's `*.ts.net` name) through `tailscale cert`.
/// Needs MagicDNS and HTTPS Certificates turned on for the tailnet.
async fn tailscale_cert(home: &Path, name: &str) -> anyhow::Result<(rustls::sign::CertifiedKey, String)> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let bin = tailscale_bin()?;
    let dir = home.join("remote").join("tailscale");
    std::fs::create_dir_all(&dir)?;
    let (crt, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    let run = tokio::process::Command::new(&bin).quiet()
        .arg("cert")
        .arg("--cert-file")
        .arg(&crt)
        .arg("--key-file")
        .arg(&key)
        .arg(name)
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .map_err(|_| anyhow::anyhow!("`tailscale cert` took longer than 90 s"))??;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        let msg = msg.trim();
        anyhow::bail!("{}", if msg.is_empty() { "`tailscale cert` failed" } else { msg });
    }
    let chain = CertificateDer::pem_file_iter(&crt)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", crt.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", crt.display()))?;
    let key = PrivateKeyDer::from_pem_file(&key).map_err(|e| anyhow::anyhow!("reading {}: {e}", key.display()))?;
    certified_key(chain, key)
}

fn cert_fingerprint(home: &Path) -> Option<String> {
    std::fs::read(home.join("remote").join("cert.der")).ok().map(|c| crate::auth::sha256_hex(&c))
}

type TlsConn = (tokio_rustls::server::TlsStream<TcpStream>, SocketAddr);

/// Accepts TCP and runs each TLS handshake in its own task, so one slow client can't
/// hold up the others.
async fn accept_tls(tcp: TcpListener, acceptor: tokio_rustls::TlsAcceptor, tx: mpsc::Sender<TlsConn>) {
    loop {
        let Ok((stream, addr)) = tcp.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let (acceptor, tx) = (acceptor.clone(), tx.clone());
        tokio::spawn(async move {
            if let Ok(Ok(tls)) = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await {
                let _ = tx.send((tls, addr)).await;
            }
        });
    }
}

struct TlsIncoming {
    rx: mpsc::Receiver<TlsConn>,
    local: SocketAddr,
}

impl axum::serve::Listener for TlsIncoming {
    type Io = tokio_rustls::server::TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.rx.recv().await {
            Some(conn) => conn,
            // The acceptor stopped: never yield another connection.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_name_prefers_windows_then_linux_names() {
        assert_eq!(machine_name_from(Some("DESKTOP-1".into()), Some("srv".into()), None), "DESKTOP-1");
        assert_eq!(machine_name_from(None, Some("oxide-server".into()), Some("etc".into())), "oxide-server");
        assert_eq!(machine_name_from(None, None, Some("vmi123
".into())), "vmi123");
        assert_eq!(machine_name_from(None, Some("  ".into()), None), "oxide");
    }

    fn hub() -> (RemoteHub, PathBuf) {
        let dir = std::env::temp_dir().join(format!("oxide-remote-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        (RemoteHub::in_memory(&dir), dir)
    }

    /// A stand-in ntfy server: counts the alerts it receives.
    async fn ntfy_counter() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                use tokio::io::AsyncWriteExt;
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await;
            }
        });
        (format!("http://{addr}"), hits)
    }

    #[tokio::test]
    async fn quiet_hub_sends_no_alert() {
        let (hub, _dir) = hub();
        let hub = Arc::new(hub);
        let (url, hits) = ntfy_counter().await;
        *lock(&hub.config) = RemoteConfig { ntfy_topic: "t".into(), ntfy_server: url, ..RemoteConfig::default() };
        let (tx, rx) = tokio::sync::broadcast::channel(8);
        hub.spawn_recorder(rx);
        hub.set_alerts_quiet(true);
        tx.send(OxideEvent::PcControlHalted { reason: "x".into() }).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "quiet: the server alerts instead");
        hub.set_alerts_quiet(false);
        tx.send(OxideEvent::PcControlHalted { reason: "x".into() }).unwrap();
        for _ in 0..30 {
            if hits.load(std::sync::atomic::Ordering::SeqCst) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn pairing_codes_work_once() {
        let (hub, dir) = hub();
        let offer = hub.new_pairing(Scope::Chat).expect("offer");
        assert_eq!(offer.code.len(), 10);
        assert!(offer.qr_svg.contains("<svg"));
        let pretty = format!("{}-{}", &offer.code[..5], offer.code[5..].to_lowercase());
        let (dev, token) = hub.redeem(&pretty, "Pixel", "android").expect("redeem");
        assert_eq!(dev.scope, Scope::Chat);
        assert!(token.starts_with("oxd_"));
        assert!(matches!(hub.redeem(&offer.code, "x", "y"), Err(PairError::BadCode)));
        // Persisted (hash only) and reloadable.
        let raw = std::fs::read_to_string(dir.join("devices.json")).unwrap();
        assert!(!raw.contains(&token));
        assert_eq!(Devices::load(dir.join("devices.json")).list().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wrong_codes_are_rate_limited() {
        let (hub, dir) = hub();
        for _ in 0..PAIR_FAILS_PER_MIN {
            assert!(matches!(hub.redeem("NOPE", "x", "y"), Err(PairError::BadCode)));
        }
        let offer = hub.new_pairing(Scope::Full).unwrap();
        assert!(matches!(hub.redeem(&offer.code, "x", "y"), Err(PairError::TooManyAttempts)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sync_log_pages_and_resets() {
        let (hub, dir) = hub();
        for _ in 0..(LOG_CAP + 10) {
            hub.record(&OxideEvent::PcControlHalted { reason: "x".into() });
        }
        hub.record(&OxideEvent::AssistantDelta { session_id: Uuid::nil(), chunk: "skip".into() });
        let page = hub.events_since(0, 50);
        assert!(page.reset, "seq 0 fell out of the log");
        let latest = page.latest_seq;
        assert_eq!(latest, (LOG_CAP + 10) as u64);
        let page = hub.events_since(latest - 3, 50);
        assert!(!page.reset);
        assert_eq!(page.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![latest - 2, latest - 1, latest]);
        assert!(hub.events_since(latest, 50).events.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outbox_ids_dedupe() {
        let (hub, dir) = hub();
        assert!(hub.outbox_first_time("a"));
        assert!(!hub.outbox_first_time("a"));
        assert!(hub.outbox_first_time("b"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tls_cert_is_created_once_and_pinned() {
        let (_, dir) = hub();
        let (_, fp1) = self_signed(&dir).expect("tls");
        let (_, fp2) = self_signed(&dir).expect("tls");
        assert_eq!(fp1, fp2);
        assert_eq!(fp1.len(), 64);
        let _ = std::fs::remove_dir_all(dir);
    }
}
