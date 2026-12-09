//! Chat sync between the user's PC and their always-on server (the "peer link").
//!
//! The PC opens one WebSocket to the server's [`crate::auth::PEER_WS`] with a `peer` device
//! token and keeps it open, reconnecting with backoff. The server never connects to the PC.
//! Over it both sides exchange whole chats (`Session` frames) and deletions (`Tombstone`);
//! [`oxide_core::sync::merge_sessions`] reconciles two copies.
//!
//! On every (re)connect each side sends a `Hello` with a digest per chat; each answers with
//! `Want` for the chats whose digest differs or that it lacks. After that, every chat write
//! is pushed within ~300 ms, skipped when the other side already has that exact version.
//!
//! Design: `docs/superpowers/specs/2026-12-08-server-chat-sync-design.md`.

use crate::AppState;
use axum::{
    extract::{
        Extension, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use oxide_core::storage::StoreChange;
use oxide_core::OxideEngine;
use oxide_protocol::{ApprovalDecision, AutonomyMode, ChatHome, CreateSessionRequest, MachineRole, OxideEvent, ScheduledAgent, SendPromptRequest, Session};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

/// Chats bigger than this (as JSON) are not synced; a warning is logged instead.
pub const DEFAULT_MAX_SESSION_BYTES: usize = 32 * 1024 * 1024;
const CONFIG_KEY: &str = "peer_link";
const TOKEN_KEY: &str = "peer_token";
const QUEUE_KEY: &str = "peer_queue";
const DEBOUNCE: Duration = Duration::from_millis(300);

/// One message on the peer link.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum PeerFrame {
    Hello { manifest: Vec<ManifestItem>, tombstones: Vec<(Uuid, DateTime<Utc>)> },
    Want { ids: Vec<Uuid> },
    Session { session: Box<Session> },
    Tombstone { id: Uuid, deleted_at: DateTime<Utc> },
    /// Run a prompt in a chat the receiver is home of. `client_msg_id` makes it run once.
    Run {
        client_msg_id: String,
        session_id: Uuid,
        text: String,
        #[serde(default)]
        attachments: Vec<String>,
        /// Ids of further queued prompts merged into this one (acknowledged together).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<String>,
    },
    /// The PC has the prompts with these ids; the server stops holding them.
    Ack { ids: Vec<String> },
    Stop { session_id: Uuid },
    ResolveGate { gate_id: Uuid, decision: ApprovalDecision },
    /// The emergency stop for PC control, pressed on the phone (server to PC).
    HaltPc { reason: String },
    /// Start a chat on the receiving machine.
    Create { request: Box<CreateSessionRequest> },
    MoveHome { session_id: Uuid, to: ChatHome },
    /// A live event of a chat the sender is home of (streaming text, tasks, gates).
    Live { event: Box<OxideEvent> },
    /// The sender's whole list of scheduled tasks, deletions included.
    Schedules { list: Vec<ScheduledAgent> },
    /// Run a scheduled task the receiver is home of, now.
    RunSchedule { id: Uuid },
    /// Whether the sender sends phone alerts (an ntfy topic is set). A PC linked to a server
    /// that does holds its own, so each alert arrives once.
    Alerts { on: bool },
}

/// A prompt the server holds for a PC chat while the PC is offline (kept in the database).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedPrompt {
    pub client_msg_id: String,
    pub session_id: Uuid,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    pub queued_at: DateTime<Utc>,
    /// Sent over the current link and not yet acknowledged: kept, and sent again after a
    /// reconnect if the acknowledgement never comes (the PC runs each id once).
    #[serde(default)]
    pub sent: bool,
}

/// What became of a prompt for a chat: run here, sent to its home, or held until it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    Local,
    Forwarded,
    Queued,
    /// The PC cannot reach the server, which is home of the chat.
    Unreachable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestItem {
    pub id: Uuid,
    pub digest: String,
}

/// Where the PC finds its server (stored on the PC; the token is kept separately as a secret).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PeerLinkConfig {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

enum Out {
    Frame(String),
    Close,
}

#[derive(Default)]
struct Inner {
    connected: bool,
    last_sync_at: Option<DateTime<Utc>>,
    error: Option<String>,
    link: Option<(u64, mpsc::UnboundedSender<Out>)>,
    next_conn: u64,
    /// The version of each chat the other side is known to have (hex digest).
    known: HashMap<Uuid, String>,
    client: Option<tokio::task::JoinHandle<()>>,
}

/// Peer-link state shared by the HTTP handlers and the link tasks.
pub struct PeerHub {
    inner: Mutex<Inner>,
    max_bytes: AtomicUsize,
    /// Serialises read-modify-write of the stored queue.
    queue: Mutex<()>,
    /// Ping interval and how long a silent link may stay before it is dropped.
    heartbeat: Mutex<(Duration, Duration)>,
    #[cfg(test)]
    drop_runs: std::sync::atomic::AtomicBool,
}

impl Default for PeerHub {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            max_bytes: AtomicUsize::new(DEFAULT_MAX_SESSION_BYTES),
            queue: Mutex::new(()),
            heartbeat: Mutex::new((Duration::from_secs(15), Duration::from_secs(60))),
            #[cfg(test)]
            drop_runs: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

fn lock(m: &Mutex<Inner>) -> std::sync::MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PeerHub {
    pub fn set_heartbeat(&self, every: Duration, dead_after: Duration) {
        *self.heartbeat.lock().unwrap_or_else(|e| e.into_inner()) = (every, dead_after);
    }

    fn heartbeat(&self) -> (Duration, Duration) {
        *self.heartbeat.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Test hook: Run frames vanish as if the socket were already dead.
    #[cfg(test)]
    pub fn drop_runs_for_test(&self, on: bool) {
        self.drop_runs.store(on, Ordering::SeqCst);
    }

    pub fn set_max_session_bytes(&self, n: usize) {
        self.max_bytes.store(n, Ordering::SeqCst);
    }

    /// Closes the current link, if any (the PC reconnects by itself).
    pub fn disconnect(&self) {
        let mut g = lock(&self.inner);
        g.connected = false;
        if let Some((_, tx)) = g.link.take() {
            let _ = tx.send(Out::Close);
        }
    }

    pub fn is_connected(&self) -> bool {
        lock(&self.inner).connected
    }

    fn sender(&self) -> Option<mpsc::UnboundedSender<Out>> {
        let g = lock(&self.inner);
        if g.connected { g.link.as_ref().map(|(_, tx)| tx.clone()) } else { None }
    }

    /// Sends a frame to the other machine; false when the link is down.
    pub fn send_frame(&self, frame: &PeerFrame) -> bool {
        #[cfg(test)]
        if matches!(frame, PeerFrame::Run { .. }) && self.drop_runs.load(Ordering::SeqCst) {
            return self.is_connected();
        }
        match self.sender() {
            Some(tx) => {
                send(&tx, frame);
                true
            }
            None => false,
        }
    }

    fn attach(&self, tx: mpsc::UnboundedSender<Out>) -> u64 {
        let mut g = lock(&self.inner);
        if let Some((_, old)) = g.link.take() {
            let _ = old.send(Out::Close);
        }
        g.next_conn += 1;
        let id = g.next_conn;
        g.link = Some((id, tx));
        g.connected = true;
        g.error = None;
        g.known.clear();
        id
    }

    fn detach(&self, id: u64) {
        let mut g = lock(&self.inner);
        if g.link.as_ref().is_some_and(|(cur, _)| *cur == id) {
            g.link = None;
            g.connected = false;
        }
    }

    fn set_error(&self, e: impl Into<String>) {
        let mut g = lock(&self.inner);
        g.error = Some(e.into());
        g.connected = false;
    }

    fn synced_now(&self) {
        lock(&self.inner).last_sync_at = Some(Utc::now());
    }

    fn knows(&self, id: Uuid, digest: &str) -> bool {
        lock(&self.inner).known.get(&id).is_some_and(|d| d == digest)
    }

    fn remember(&self, id: Uuid, digest: String) {
        lock(&self.inner).known.insert(id, digest);
    }

    fn forget(&self, id: Uuid) {
        lock(&self.inner).known.remove(&id);
    }

    fn stop_client(&self) {
        if let Some(h) = lock(&self.inner).client.take() {
            h.abort();
        }
        self.disconnect();
        let mut g = lock(&self.inner);
        g.connected = false;
        g.error = None;
    }
}

/* ===== The sync protocol (both sides) ===== */

/// The chat as sent to the other machine: always with an explicit home.
fn outbound(st: &AppState, mut s: Session) -> Session {
    if s.home.is_none() {
        s.home = Some(st.engine.role_home());
    }
    s
}

fn digest_hex(s: &Session) -> String {
    oxide_core::sync::session_digest(s).iter().map(|b| format!("{b:02x}")).collect()
}

fn send(tx: &mpsc::UnboundedSender<Out>, frame: &PeerFrame) {
    if let Ok(json) = serde_json::to_string(frame) {
        let _ = tx.send(Out::Frame(json));
    }
}

/// Sends one chat unless the other side already has this exact version or it is too big.
async fn send_session(st: &AppState, tx: &mpsc::UnboundedSender<Out>, id: Uuid) {
    let Ok(s) = st.engine.get_session(id).await else { return };
    let s = outbound(st, s);
    let digest = digest_hex(&s);
    if st.peer.knows(id, &digest) {
        return;
    }
    let frame = PeerFrame::Session { session: Box::new(s) };
    let Ok(json) = serde_json::to_string(&frame) else { return };
    let max = st.peer.max_bytes.load(Ordering::SeqCst);
    if json.len() > max {
        tracing::warn!("chat {id} not synced: {} bytes is over the {max}-byte limit", json.len());
        return;
    }
    st.peer.remember(id, digest);
    let _ = tx.send(Out::Frame(json));
}

/// Pushes local chat writes and deletions to the other side, batched per chat.
async fn forward_changes(st: AppState, tx: mpsc::UnboundedSender<Out>, mut changes: tokio::sync::broadcast::Receiver<StoreChange>) {
    let mut pending: HashSet<Uuid> = HashSet::new();
    let mut tick = tokio::time::interval(DEBOUNCE);
    loop {
        tokio::select! {
            change = changes.recv() => match change {
                Ok(StoreChange::Saved(id)) => { pending.insert(id); }
                Ok(StoreChange::Deleted(id)) => {
                    pending.remove(&id);
                    st.peer.forget(id);
                    let deleted_at = st.engine.tombstones().ok()
                        .and_then(|t| t.into_iter().find(|(t_id, _)| *t_id == id).map(|(_, at)| at))
                        .unwrap_or_else(Utc::now);
                    send(&tx, &PeerFrame::Tombstone { id, deleted_at });
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    pending.extend(st.engine.list_sessions().await.iter().map(|s| s.id));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            _ = tick.tick() => {
                for id in pending.drain().collect::<Vec<_>>() {
                    send_session(&st, &tx, id).await;
                }
            }
        }
    }
}

async fn handle_frame(st: &AppState, tx: &mpsc::UnboundedSender<Out>, frame: PeerFrame) {
    match frame {
        PeerFrame::Hello { manifest, tombstones } => {
            for (id, at) in tombstones {
                let _ = st.engine.apply_tombstone(id, at).await;
            }
            let mut local: HashMap<Uuid, String> = HashMap::new();
            for s in st.engine.list_sessions().await {
                local.insert(s.id, digest_hex(&outbound(st, s)));
            }
            let mut want = Vec::new();
            for item in manifest {
                if local.get(&item.id) == Some(&item.digest) {
                    st.peer.remember(item.id, item.digest);
                } else {
                    want.push(item.id);
                }
            }
            send(tx, &PeerFrame::Want { ids: want });
            st.peer.synced_now();
        }
        PeerFrame::Want { ids } => {
            for id in ids {
                send_session(st, tx, id).await;
            }
        }
        PeerFrame::Session { session } => {
            let session = *session;
            st.peer.remember(session.id, digest_hex(&session));
            if let Err(e) = st.engine.apply_synced(session).await {
                tracing::warn!("could not apply a synced chat: {e}");
            }
            st.peer.synced_now();
        }
        PeerFrame::Tombstone { id, deleted_at } => {
            st.peer.forget(id);
            let _ = st.engine.apply_tombstone(id, deleted_at).await;
            st.peer.synced_now();
        }
        PeerFrame::Run { client_msg_id, session_id, text, attachments, also } => {
            let mut ids = vec![client_msg_id.clone()];
            ids.extend(also);
            send(tx, &PeerFrame::Ack { ids: ids.clone() });
            // Seen before (a re-send after a lost acknowledgement): it already ran.
            // Every id gets marked, so no short-circuit.
            let mut fresh = false;
            for id in &ids {
                fresh |= st.remote.outbox_first_time(id);
            }
            if !fresh {
                return;
            }
            match st.engine.get_session(session_id).await {
                Ok(s) if st.engine.is_local_home(&s) => {
                    let engine = Arc::clone(&st.engine);
                    tokio::spawn(async move {
                        if let Err(e) = engine.send_prompt(session_id, SendPromptRequest { text, attachments }).await {
                            tracing::warn!("forwarded prompt for chat {session_id} failed: {e}");
                        }
                    });
                }
                Ok(_) => tracing::warn!("forwarded prompt for chat {session_id} ignored: it does not run here"),
                Err(_) => tracing::warn!("forwarded prompt for unknown chat {session_id} ignored"),
            }
        }
        PeerFrame::Ack { ids } => {
            if !take_queue(st, |p| ids.contains(&p.client_msg_id)).is_empty() {
                emit_status(st).await;
            }
        }
        PeerFrame::Stop { session_id } => {
            if st.engine.get_session(session_id).await.is_ok_and(|s| st.engine.is_local_home(&s)) {
                let _ = st.engine.stop_session(session_id).await;
            }
        }
        PeerFrame::ResolveGate { gate_id, decision } => {
            if let Err(e) = st.engine.resolve_approval(gate_id, decision).await {
                tracing::warn!("forwarded approval {gate_id}: {e}");
            }
        }
        PeerFrame::HaltPc { reason } => {
            if st.engine.role() == MachineRole::Pc {
                st.engine.halt_pc_control(reason).await;
            }
        }
        PeerFrame::Create { request } => {
            let mut req = *request;
            let root = default_folder(&st.engine);
            if req.repo_path.trim().is_empty() {
                req.repo_path = root.clone();
            } else if !inside(&req.repo_path, &root) {
                tracing::warn!("chat requested from the other machine refused: {} is outside {root}", req.repo_path);
                return;
            }
            // The other machine may ask for a chat, never for one that acts without approval.
            if req.autonomy == Some(AutonomyMode::FullAuto) {
                req.autonomy = Some(AutonomyMode::AutoEdit);
            }
            match st.engine.create_session(req).await {
                Ok(_) => st.engine.pin_homes().await,
                Err(e) => tracing::warn!("chat requested from the other machine not created: {e}"),
            }
        }
        PeerFrame::MoveHome { session_id, to } => {
            if st.engine.get_session(session_id).await.is_ok_and(|s| st.engine.is_local_home(&s))
                && let Err(e) = st.engine.move_home(session_id, to).await
            {
                tracing::warn!("move of chat {session_id} refused: {e}");
            }
        }
        PeerFrame::Schedules { list } => {
            let root = default_folder(&st.engine);
            st.engine.merge_schedules(list, |p| inside(p, &root));
        }
        PeerFrame::Alerts { on } => {
            if st.engine.role() == MachineRole::Pc {
                st.remote.set_alerts_quiet(on);
            }
        }
        PeerFrame::RunSchedule { id } => {
            let here = st.engine.role_home();
            if st.engine.list_schedules().iter().any(|s| s.id == id && s.home == Some(here)) {
                let engine = st.engine.clone();
                tokio::spawn(async move {
                    if let Err(e) = engine.run_scheduled_agent(id).await {
                        tracing::warn!("scheduled task {id} asked for by the other machine: {e}");
                    }
                });
            }
        }
        PeerFrame::Live { event } => {
            // Only the chat's home relays its live events; one that claims to be ours is dropped
            // so a disagreement about the home can never bounce events back and forth.
            if let Some(id) = live_session(&event)
                && st.engine.get_session(id).await.is_ok_and(|s| st.engine.is_local_home(&s))
            {
                return;
            }
            st.engine.emit_external(*event);
        }
    }
}

/// Asks the other machine to run one of its scheduled tasks now. False when it is offline.
pub fn forward_run_schedule(st: &AppState, id: Uuid) -> bool {
    st.peer.send_frame(&PeerFrame::RunSchedule { id })
}

pub fn home_folder() -> String {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into())
}

/// Where a chat with no project runs on this machine: the user's home folder on the PC, the
/// work folder on the server.
pub fn default_folder(engine: &OxideEngine) -> String {
    match engine.role() {
        MachineRole::Pc => home_folder(),
        MachineRole::Server => {
            let root = engine.work_root();
            if let Err(e) = std::fs::create_dir_all(&root) {
                tracing::warn!("work folder {}: {e}", root.display());
            }
            root.display().to_string()
        }
    }
}

/// `path` is `root` or below it, with no `..` to climb out.
pub(crate) fn inside(path: &str, root: &str) -> bool {
    let p = std::path::Path::new(path);
    !p.components().any(|c| matches!(c, std::path::Component::ParentDir)) && p.starts_with(root)
}

/* ===== Forwarding: prompts, queue, live events ===== */

/// The chat a live event belongs to (`None` for machine-wide events).
fn live_session(ev: &OxideEvent) -> Option<Uuid> {
    match ev {
        OxideEvent::ThinkingDelta { session_id, .. }
        | OxideEvent::AssistantDelta { session_id, .. }
        | OxideEvent::TimelineAppended { session_id, .. }
        | OxideEvent::TasksUpdated { session_id, .. }
        | OxideEvent::ApprovalResolved { session_id, .. } => Some(*session_id),
        OxideEvent::ApprovalRequested { request } => Some(request.session_id),
        _ => None,
    }
}

/// Streams the live events of chats this machine is home of to the other side.
async fn relay_live(st: AppState, tx: mpsc::UnboundedSender<Out>) {
    let mut events = st.engine.subscribe();
    let mut home_here: HashMap<Uuid, bool> = HashMap::new();
    loop {
        let ev = match events.recv().await {
            Ok(ev) => ev,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        };
        match &ev {
            OxideEvent::SessionUpdated { session } | OxideEvent::SessionCreated { session } => {
                home_here.insert(session.id, st.engine.is_local_home(session));
                continue;
            }
            OxideEvent::SessionDeleted { session_id } => {
                home_here.remove(session_id);
                continue;
            }
            OxideEvent::SchedulesChanged => {
                // Also after taking in the other side's list: it then gets our merged copy
                // (one round, as an unchanged list changes nothing and sends nothing back).
                send(&tx, &PeerFrame::Schedules { list: st.engine.schedules_for_sync() });
                continue;
            }
            OxideEvent::PcControlHalted { .. } => {
                if st.engine.role() == MachineRole::Pc {
                    send(&tx, &PeerFrame::Live { event: Box::new(ev) });
                }
                continue;
            }
            _ => {}
        }
        let Some(id) = live_session(&ev) else { continue };
        let ours = match home_here.get(&id) {
            Some(v) => *v,
            None => {
                let v = st.engine.get_session(id).await.is_ok_and(|s| st.engine.is_local_home(&s));
                home_here.insert(id, v);
                v
            }
        };
        if ours {
            send(&tx, &PeerFrame::Live { event: Box::new(ev) });
        }
    }
}

fn load_queue(st: &AppState) -> Vec<QueuedPrompt> {
    st.engine.kv_get(QUEUE_KEY).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

fn save_queue(st: &AppState, q: &[QueuedPrompt]) {
    if q.is_empty() {
        st.engine.kv_delete(QUEUE_KEY);
    } else if let Err(e) = st.engine.kv_set(QUEUE_KEY, &serde_json::to_value(q).unwrap_or_default()) {
        tracing::warn!("could not save the prompt queue: {e}");
    }
}

/// Removes and returns the queue entries `take` selects.
fn take_queue(st: &AppState, take: impl Fn(&QueuedPrompt) -> bool) -> Vec<QueuedPrompt> {
    let _g = st.peer.queue.lock().unwrap_or_else(|e| e.into_inner());
    let (taken, kept): (Vec<_>, Vec<_>) = load_queue(st).into_iter().partition(|p| take(p));
    if !taken.is_empty() {
        save_queue(st, &kept);
    }
    taken
}

/// Prompts waiting per chat; entries of chats deleted in the meantime are dropped here.
pub async fn queued_counts(st: &AppState) -> HashMap<Uuid, u32> {
    let mut ids: Vec<Uuid> = load_queue(st).iter().map(|p| p.session_id).collect();
    ids.sort();
    ids.dedup();
    let mut gone = HashSet::new();
    for id in ids {
        if st.engine.get_session(id).await.is_err() {
            gone.insert(id);
        }
    }
    if !gone.is_empty() {
        take_queue(st, |p| gone.contains(&p.session_id));
    }
    let mut counts = HashMap::new();
    for p in load_queue(st).into_iter().filter(|p| !p.sent) {
        *counts.entry(p.session_id).or_insert(0) += 1;
    }
    counts
}

async fn emit_status(st: &AppState) {
    if st.engine.role() != MachineRole::Server {
        return;
    }
    let queued = queued_counts(st).await;
    st.engine.emit_external(OxideEvent::PeerStatus { pc_online: st.peer.is_connected(), queued });
}

/// Several prompts held for one chat become one turn (each new turn would cancel the last).
/// Returns each merged prompt with the ids of the ones folded into it.
fn merge_prompts(prompts: Vec<QueuedPrompt>) -> Vec<(QueuedPrompt, Vec<String>)> {
    let mut out: Vec<(QueuedPrompt, Vec<String>)> = Vec::new();
    for p in prompts {
        match out.iter_mut().find(|(o, _)| o.session_id == p.session_id) {
            Some((o, also)) => {
                o.text.push_str("\n\n");
                o.text.push_str(&p.text);
                o.attachments.extend(p.attachments);
                also.push(p.client_msg_id);
            }
            None => out.push((p, Vec::new())),
        }
    }
    out
}

/// After the PC reconnects: hands it the prompts that waited for it, including ones sent
/// over the last link whose acknowledgement never came. They stay held until acknowledged.
async fn flush_queue(st: &AppState, tx: &mpsc::UnboundedSender<Out>) {
    if st.engine.role() != MachineRole::Server {
        return;
    }
    let _ = queued_counts(st).await; // drops prompts of deleted chats
    let mut ours = HashSet::new();
    for p in load_queue(st) {
        if st.engine.get_session(p.session_id).await.is_ok_and(|s| st.engine.is_local_home(&s)) {
            ours.insert(p.session_id);
        }
    }
    // Chats that became the server's meanwhile run here.
    run_here(st, take_queue(st, |p| ours.contains(&p.session_id)));
    let waiting = {
        let _g = st.peer.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut q = load_queue(st);
        for p in &mut q {
            p.sent = true;
        }
        save_queue(st, &q);
        q
    };
    for (p, also) in merge_prompts(waiting) {
        send(tx, &PeerFrame::Run { client_msg_id: p.client_msg_id, session_id: p.session_id, text: p.text, attachments: p.attachments, also });
    }
}

/// When the link ends: prompts sent but not acknowledged wait again for the next link.
fn unsend_queue(st: &AppState) {
    let _g = st.peer.queue.lock().unwrap_or_else(|e| e.into_inner());
    let mut q = load_queue(st);
    if q.iter().any(|p| p.sent) {
        for p in &mut q {
            p.sent = false;
        }
        save_queue(st, &q);
    }
}

/// Starts the prompts as one turn per chat, in the background (a turn can take minutes).
fn run_here(st: &AppState, prompts: Vec<QueuedPrompt>) {
    for (p, _) in merge_prompts(prompts) {
        let engine = Arc::clone(&st.engine);
        tokio::spawn(async move {
            if let Err(e) = engine.send_prompt(p.session_id, SendPromptRequest { text: p.text, attachments: p.attachments }).await {
                tracing::warn!("queued prompt for chat {} failed: {e}", p.session_id);
            }
        });
    }
}

/// Runs the prompts held for a chat that has just become this machine's (Continue on server).
pub async fn run_queued_here(st: &AppState, session_id: Uuid) {
    let prompts = take_queue(st, |p| p.session_id == session_id);
    if !prompts.is_empty() {
        run_here(st, prompts);
        emit_status(st).await;
    }
}

/// Routes a prompt for chat `s`: [`Dispatch::Local`] means the caller runs it here.
pub async fn dispatch_prompt(st: &AppState, s: &Session, client_msg_id: String, text: String, attachments: Vec<String>) -> Dispatch {
    if st.engine.is_local_home(s) {
        return Dispatch::Local;
    }
    let frame = PeerFrame::Run { client_msg_id: client_msg_id.clone(), session_id: s.id, text: text.clone(), attachments: attachments.clone(), also: Vec::new() };
    if st.engine.role() != MachineRole::Server {
        return if st.peer.send_frame(&frame) { Dispatch::Forwarded } else { Dispatch::Unreachable };
    }
    // The server holds every prompt for the PC until the PC acknowledges it.
    let sent = {
        let _g = st.peer.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut q = load_queue(st);
        let sent = st.peer.send_frame(&frame);
        q.push(QueuedPrompt { client_msg_id, session_id: s.id, text, attachments, queued_at: Utc::now(), sent });
        save_queue(st, &q);
        sent
    };
    if sent {
        return Dispatch::Forwarded;
    }
    emit_status(st).await;
    Dispatch::Queued
}

/// Runs the protocol over one connection until it closes. `incoming` yields text frames;
/// everything to send goes to `tx`.
async fn run_link(st: AppState, mut incoming: mpsc::UnboundedReceiver<String>, tx: mpsc::UnboundedSender<Out>) {
    let conn = st.peer.attach(tx.clone());
    st.engine.pin_homes().await;
    let changes = st.engine.store_changes();
    let mut manifest = Vec::new();
    for s in st.engine.list_sessions().await {
        let s = outbound(&st, s);
        manifest.push(ManifestItem { id: s.id, digest: digest_hex(&s) });
    }
    let tombstones = st.engine.tombstones().unwrap_or_default();
    send(&tx, &PeerFrame::Hello { manifest, tombstones });
    // One alert per event: while linked, a server with a topic alerts for the PC's chats too.
    send(&tx, &PeerFrame::Alerts { on: st.remote.alerts_set_up() });
    st.engine.pin_schedule_homes();
    send(&tx, &PeerFrame::Schedules { list: st.engine.schedules_for_sync() });
    let fwd = tokio::spawn(forward_changes(st.clone(), tx.clone(), changes));
    let live = tokio::spawn(relay_live(st.clone(), tx.clone()));
    flush_queue(&st, &tx).await;
    emit_status(&st).await;
    while let Some(text) = incoming.recv().await {
        match serde_json::from_str::<PeerFrame>(&text) {
            Ok(frame) => handle_frame(&st, &tx, frame).await,
            Err(e) => tracing::warn!("bad peer frame: {e}"),
        }
    }
    fwd.abort();
    live.abort();
    st.peer.detach(conn);
    if st.engine.role() == MachineRole::Pc {
        st.remote.set_alerts_quiet(false);
    }
    if st.engine.role() == MachineRole::Server {
        unsend_queue(&st);
    }
    emit_status(&st).await;
}

/* ===== Server side ===== */

/// `GET /api/peer/ws`: the PC's sync link (devices paired with the `peer` scope only).
pub async fn ws(
    ws: WebSocketUpgrade,
    State(st): State<AppState>,
    caller: Option<Extension<crate::auth::Caller>>,
) -> Response {
    let is_peer = matches!(caller, Some(Extension(crate::auth::Caller::Device { scope: crate::auth::Scope::Peer, .. })));
    if !is_peer {
        return (StatusCode::FORBIDDEN, "only a PC paired for chat sync can open this").into_response();
    }
    // One chat is one message in one frame: both limits must fit the biggest chat we send.
    ws.max_message_size(DEFAULT_MAX_SESSION_BYTES + 1024 * 1024)
        .max_frame_size(DEFAULT_MAX_SESSION_BYTES + 1024 * 1024)
        .on_upgrade(move |socket| serve_socket(socket, st))
}

async fn serve_socket(socket: WebSocket, st: AppState) {
    let (mut sink, mut stream) = socket.split();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<String>();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
    let (every, dead_after) = st.peer.heartbeat();
    let writer = tokio::spawn(async move {
        // Pings keep a quiet link checked: the other side answers, or the link is dropped.
        let mut tick = tokio::time::interval(every);
        tick.tick().await;
        loop {
            tokio::select! {
                out = out_rx.recv() => match out {
                    Some(Out::Frame(text)) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Out::Close) | None => {
                        let _ = sink.send(Message::Close(None)).await;
                        break;
                    }
                },
                _ = tick.tick() => {
                    if sink.send(Message::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let reader = tokio::spawn(async move {
        // Anything at all (a frame, a pong) proves the other side is alive.
        while let Ok(Some(Ok(msg))) = tokio::time::timeout(dead_after, stream.next()).await {
            match msg {
                Message::Text(t) => {
                    if in_tx.send(t.to_string()).is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    let link = tokio::spawn(run_link(st, in_rx, out_tx));
    finish(writer, reader, link).await;
}

/// Whichever half ends first, stop the other; the link then sees its input close and
/// detaches cleanly (so the status flips to "not connected").
async fn finish(
    mut writer: tokio::task::JoinHandle<()>,
    mut reader: tokio::task::JoinHandle<()>,
    link: tokio::task::JoinHandle<()>,
) {
    tokio::select! {
        _ = &mut writer => {}
        _ = &mut reader => {}
    }
    writer.abort();
    reader.abort();
    let _ = link.await;
}

/* ===== PC side ===== */

/// This machine is a server, or a PC linked to one.
pub fn sync_set_up(st: &AppState) -> bool {
    st.engine.role() == MachineRole::Server || load_config(st).is_some()
}

fn load_config(st: &AppState) -> Option<PeerLinkConfig> {
    st.engine.kv_get(CONFIG_KEY).and_then(|v| serde_json::from_value(v).ok()).filter(|c: &PeerLinkConfig| !c.url.is_empty())
}

/// TLS for the PC's connections to its server: normal web PKI (the Tailscale certificate), or
/// the server's own certificate when its SHA-256 matches the pinned fingerprint.
fn tls_config(fingerprint: Option<String>) -> anyhow::Result<Arc<rustls::ClientConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = Arc::new(rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() });
    let inner = rustls::client::WebPkiServerVerifier::builder_with_provider(roots, Arc::clone(&provider)).build()?;
    let pin = fingerprint.map(|f| f.replace(':', "").to_ascii_lowercase()).filter(|f| !f.is_empty());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedOrWebPki { inner, pin }))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[derive(Debug)]
struct PinnedOrWebPki {
    inner: Arc<rustls::client::WebPkiServerVerifier>,
    pin: Option<String>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedOrWebPki {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        intermediates: &[rustls::pki_types::CertificateDer<'_>],
        server_name: &rustls::pki_types::ServerName<'_>,
        ocsp: &[u8],
        now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now) {
            Ok(v) => Ok(v),
            Err(e) => match &self.pin {
                Some(pin) if *pin == crate::auth::sha256_hex(end_entity) => {
                    Ok(rustls::client::danger::ServerCertVerified::assertion())
                }
                _ => Err(e),
            },
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn http_client(fingerprint: Option<String>) -> anyhow::Result<reqwest::Client> {
    let tls = tls_config(fingerprint)?;
    Ok(reqwest::Client::builder()
        .use_preconfigured_tls((*tls).clone())
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Starts (or restarts) the PC's link to its server, if one is configured.
pub fn spawn_client(st: AppState) {
    st.peer.stop_client();
    if st.engine.role() != MachineRole::Pc || load_config(&st).is_none() {
        return;
    }
    let task = tokio::spawn(client_loop(st.clone()));
    lock(&st.peer.inner).client = Some(task);
}

async fn client_loop(st: AppState) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let (Some(cfg), Some(token)) = (load_config(&st), st.engine.secret_get(TOKEN_KEY)) else { return };
        match connect_once(&st, &cfg, &token).await {
            Ok(()) => backoff = Duration::from_secs(1),
            Err(e) => {
                tracing::debug!("peer link: {e}");
                st.peer.set_error(e.to_string());
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

/// One connection: returns when it closes (Ok) or could not be opened (Err).
async fn connect_once(st: &AppState, cfg: &PeerLinkConfig, token: &str) -> anyhow::Result<()> {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig};
    let base = cfg.url.trim_end_matches('/');
    let ws_url = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}{}", crate::auth::PEER_WS)
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}{}", crate::auth::PEER_WS)
    } else {
        anyhow::bail!("server address must start with https:// or http://");
    };
    let mut request = ws_url.as_str().into_client_request()?;
    request.headers_mut().insert(axum::http::header::AUTHORIZATION, format!("Bearer {token}").parse()?);
    let uri = request.uri().clone();
    let host = uri.host().ok_or_else(|| anyhow::anyhow!("no host in {ws_url}"))?.to_string();
    let tls = uri.scheme_str() == Some("wss");
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let tcp = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect((host.as_str(), port))).await??;
    let mut ws_cfg = WebSocketConfig::default();
    ws_cfg.max_message_size = Some(DEFAULT_MAX_SESSION_BYTES + 1024 * 1024);
    ws_cfg.max_frame_size = Some(DEFAULT_MAX_SESSION_BYTES + 1024 * 1024);
    if tls {
        let connector = tokio_rustls::TlsConnector::from(tls_config(cfg.fingerprint.clone())?);
        let name = rustls::pki_types::ServerName::try_from(host.clone())?;
        let stream = connector.connect(name, tcp).await?;
        let (ws, _) = tokio_tungstenite::client_async_with_config(request, stream, Some(ws_cfg)).await?;
        pump_client(st, ws).await;
    } else {
        let (ws, _) = tokio_tungstenite::client_async_with_config(request, tcp, Some(ws_cfg)).await?;
        pump_client(st, ws).await;
    }
    Ok(())
}

async fn pump_client<S>(st: &AppState, ws: tokio_tungstenite::WebSocketStream<S>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use tokio_tungstenite::tungstenite::Message as TMessage;
    let (mut sink, mut stream) = ws.split();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<String>();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
    let (every, dead_after) = st.peer.heartbeat();
    let writer = tokio::spawn(async move {
        // Pings keep a quiet link checked: the other side answers, or the link is dropped.
        let mut tick = tokio::time::interval(every);
        tick.tick().await;
        loop {
            tokio::select! {
                out = out_rx.recv() => match out {
                    Some(Out::Frame(text)) => {
                        if sink.send(TMessage::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Out::Close) | None => {
                        let _ = sink.send(TMessage::Close(None)).await;
                        break;
                    }
                },
                _ = tick.tick() => {
                    if sink.send(TMessage::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let reader = tokio::spawn(async move {
        // Anything at all (a frame, a pong) proves the other side is alive.
        while let Ok(Some(Ok(msg))) = tokio::time::timeout(dead_after, stream.next()).await {
            match msg {
                TMessage::Text(t) => {
                    if in_tx.send(t.to_string()).is_err() {
                        break;
                    }
                }
                TMessage::Close(_) => break,
                _ => {}
            }
        }
    });
    let link = tokio::spawn(run_link(st.clone(), in_rx, out_tx));
    finish(writer, reader, link).await;
}

/* ===== HTTP API ===== */

#[derive(Deserialize)]
pub struct LinkRequest {
    url: String,
    code: String,
    #[serde(default)]
    fingerprint: Option<String>,
}

fn bad(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

/// `PUT /api/peer/link` (PC, owner only): pairs this PC with the server and starts syncing.
pub async fn put_link(State(st): State<AppState>, axum::Json(req): axum::Json<LinkRequest>) -> Response {
    if st.engine.role() != MachineRole::Pc {
        return bad("This is the server; connect from the PC instead.");
    }
    let url = req.url.trim().trim_end_matches('/').to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return bad("Server address must start with https://");
    }
    let fingerprint = req.fingerprint.filter(|f| !f.trim().is_empty());
    let client = match http_client(fingerprint.clone()) {
        Ok(c) => c,
        Err(e) => return bad(e.to_string()),
    };
    let body = serde_json::json!({
        "code": req.code.trim(),
        "device_name": crate::remote::machine_name(),
        "platform": "oxide-pc",
    });
    let resp = match client.post(format!("{url}/api/pair")).json(&body).send().await {
        Ok(r) => r,
        Err(e) => return bad(format!("Could not reach the server: {e}")),
    };
    let status = resp.status();
    let paired: serde_json::Value = resp.json().await.unwrap_or_default();
    if !status.is_success() {
        return bad(paired["error"].as_str().unwrap_or("The server refused the code").to_string());
    }
    if paired["device"]["scope"] != "peer" {
        return bad("That code is for a phone. On the server run `ox pair --scope peer` and use that code.");
    }
    let Some(token) = paired["token"].as_str() else { return bad("The server sent no token") };
    if let Err(e) = st.engine.secret_set(TOKEN_KEY, token) {
        return bad(e.to_string());
    }
    let cfg = PeerLinkConfig { url, fingerprint };
    if let Err(e) = st.engine.kv_set(CONFIG_KEY, &serde_json::to_value(&cfg).unwrap_or_default()) {
        return bad(e.to_string());
    }
    spawn_client(st.clone());
    axum::Json(status_json(&st).await).into_response()
}

/// `DELETE /api/peer/link` (PC, owner only): stops syncing and forgets the server.
pub async fn delete_link(State(st): State<AppState>) -> Response {
    st.peer.stop_client();
    st.engine.kv_delete(CONFIG_KEY);
    st.engine.secret_delete(TOKEN_KEY);
    axum::Json(status_json(&st).await).into_response()
}

/// `GET /api/peer/status`.
pub async fn get_status(State(st): State<AppState>) -> impl IntoResponse {
    axum::Json(status_json(&st).await)
}

pub async fn status_json(st: &AppState) -> serde_json::Value {
    let role = st.engine.role();
    let queued = queued_counts(st).await;
    let g = lock(&st.peer.inner);
    serde_json::json!({
        "role": role,
        "configured": role == MachineRole::Server || st.engine.kv_get(CONFIG_KEY).is_some_and(|v| !v.is_null()),
        "server_url": st.engine.kv_get(CONFIG_KEY).and_then(|v| v["url"].as_str().map(String::from)),
        "connected": g.connected,
        "last_sync_at": g.last_sync_at,
        "pc_online": role == MachineRole::Server && g.connected,
        "queued": queued,
        "error": g.error,
    })
}
