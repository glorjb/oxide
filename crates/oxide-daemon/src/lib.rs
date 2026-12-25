use oxide_core::quiet::Quiet;
use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use oxide_core::{OxideEngine, OxideError, OxideStore, extensions::default_oxide_home};
use oxide_protocol::{
    ChatHome, CreateSessionRequest, ForkSessionRequest, ImportRequest, McpServerConfig, PlanRunRequest,
    ProviderSettings, RaceRequest, RaceResolveRequest, ResolveApprovalRequest, RetryTurnRequest,
    ScheduledAgent, SendPromptRequest, SetGroupRequest, SwitchDriverRequest, UpdateAutonomyRequest,
    MachineRole, Session, UpsertMemoryRequest, VoiceConfig,
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Instant};
use uuid::Uuid;

pub mod auth;
pub mod instance;
pub mod mcp;
pub mod peer;
mod preview;
pub mod remote;
pub mod term;
pub mod ui;
pub use auth::AuthConfig;

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<OxideEngine>,
    pub started_at: Instant,
    pub auth: AuthConfig,
    /// Serve the UI from this folder instead of the built-in copy.
    pub ui_dir: Option<PathBuf>,
    pub terms: Arc<term::TermManager>,
    pub remote: Arc<remote::RemoteHub>,
    pub peer: Arc<peer::PeerHub>,
}

struct ApiError(OxideError);

impl From<OxideError> for ApiError {
    fn from(value: OxideError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            OxideError::SessionNotFound(_)
            | OxideError::GateNotFound(_)
            | OxideError::CheckpointNotFound(_) => StatusCode::NOT_FOUND,
            OxideError::InvalidInput(_) | OxideError::Voice(_) => StatusCode::BAD_REQUEST,
            OxideError::Cancelled => StatusCode::CONFLICT,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let body = serde_json::json!({ "error": self.0.to_string() });
        (status, Json(body)).into_response()
    }
}

#[derive(Serialize)]
struct HealthResponse {
    name: &'static str,
    version: &'static str,
    uptime_ms: u64,
    pc_control_armed: bool,
    /// Whether an app window belongs to this engine (a headless daemon has none).
    has_window: bool,
    cwd: String,
}

#[derive(Deserialize)]
struct MemoryQuery {
    repo_path: Option<String>,
}

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
}

#[derive(Deserialize)]
struct SetRepoRequest {
    repo_path: String,
}

#[derive(Deserialize)]
struct PcArmRequest {
    armed: bool,
}

#[derive(Deserialize)]
struct ShellRunRequest {
    cwd: Option<String>,
    command: String,
}

#[derive(Serialize)]
struct FsEntry {
    name: String,
    path: String,
    is_dir: bool,
    size_bytes: u64,
}

pub fn build_router(state: AppState) -> Router {
    let auth = state.auth.clone();
    let api = Router::new()
        .route("/health", get(health))
        .route("/sessions", get(list_sessions).post(create_session))
        .route("/sessions/search", get(search_sessions))
        .route("/sessions/{id}", get(get_session).delete(delete_session))
        .route("/sessions/{id}/archive", post(toggle_archive))
        .route("/sessions/{id}/pin", post(toggle_pin))
        .route("/sessions/{id}/group", post(set_group))
        .route("/sessions/{id}/rename", post(rename_session))
        .route("/window/show", post(show_window))
        .route("/import/scan", get(import_scan))
        .route("/browser", get(browser_state))
        .route("/browser/navigate", post(browser_navigate))
        .route("/browser/close", post(browser_close))
        .route("/browser/ws", get(browser_ws))
        .route("/term", get(term_list).post(term_create))
        .route("/term/{id}", axum::routing::delete(term_kill))
        .route("/term/{id}/input", post(term_input))
        .route("/term/{id}/ws", get(term_ws))
        .route("/import", post(import_chats))
        .route("/sessions/{id}/fork", post(fork_session))
        .route("/sessions/{id}/retry", post(retry_turn))
        .route("/sessions/{id}/prompt", post(send_prompt))
        .route("/sessions/{id}/race", post(run_race))
        .route("/sessions/{id}/race/resolve", post(resolve_race))
        .route("/sessions/{id}/plan-run", post(plan_run))
        .route("/sessions/{id}/stop", post(stop_session))
        .route("/sessions/{id}/home", post(move_home))
        .route("/sessions/{id}/driver", post(switch_driver))
        .route("/sessions/{id}/autonomy", post(set_autonomy))
        .route("/sessions/{id}/repo", post(set_repo))
        .route("/sessions/{id}/rewind/{cp}", post(rewind_checkpoint))
        .route("/sessions/{id}/compact", post(compact_session))
        .route("/sessions/{id}/commit", post(commit_session))
        .route("/sessions/{id}/merge", post(merge_session))
        .route("/sessions/{id}/report", get(export_report))
        .route("/workspaces", get(list_workspaces).post(add_workspace))
        .route("/workspaces/{id}", axum::routing::delete(delete_workspace))
        .route("/gates/{gate_id}/resolve", post(resolve_gate))
        .route("/quotas", get(get_quotas).put(update_quotas))
        .route("/providers", get(get_providers).put(update_providers))
        .route("/models", get(list_models))
        .route("/ports", get(detect_ports))
        .route("/mcps", get(list_mcps).post(upsert_mcp))
        .route("/mcps/{id}/toggle", post(toggle_mcp))
        .route("/mcps/{id}/probe", post(probe_mcp))
        .route("/voice", get(get_voice).put(update_voice))
        .route("/voice/status", get(get_voice_status))
        .route("/voice/stt", post(voice_stt))
        .route("/voice/tts", post(voice_tts))
        .route("/memory", get(list_memory).post(upsert_memory))
        .route("/extensions", get(list_extensions))
        .route("/assistants", get(list_assistants).post(save_assistant))
        .route("/assistants/{id}", axum::routing::delete(delete_assistant))
        .route("/sessions/{id}/assistant", post(set_chat_assistant))
        .route("/preview/token", post(preview::mint))
        .route("/preview/convert", post(preview::convert))
        .route("/preview/capabilities", get(preview::capabilities))
        .route("/preview/open", post(preview::open_default))
        .route("/prompts", get(list_prompts))
        .route("/fs/list", get(fs_list))
        .route("/fs/read", get(fs_read))
        .route("/fs/pick-folder", post(fs_pick_folder))
        .route("/fs/pick-file", post(fs_pick_file))
        .route("/fs/reveal", post(fs_reveal))
        .route("/git/diff", get(git_diff))
        .route("/git/hunk", post(git_hunk))
        .route("/schedules", get(list_schedules).post(upsert_schedule))
        .route("/schedules/{id}", axum::routing::delete(delete_schedule))
        .route("/schedules/{id}/run", post(run_schedule))
        .route("/schedules/{id}/home", post(move_schedule))
        .route("/recovery", get(list_recovery))
        .route("/settings/autostart", get(get_autostart).put(set_autostart))
        .route("/shell/run", post(shell_run))
        .route("/pc-control/halt", post(halt_pc_control))
        .route("/pc-control/arm", post(arm_pc_control))
        .route("/pc-control", get(pc_status))
        .route("/pc-control/windows", get(pc_windows))
        .route("/pc-control/lock", post(pc_lock))
        .route("/pc-control/screen", get(pc_screen))
        .route("/pc-control/action", post(pc_action))
        .route("/pair", post(pair_device))
        .route("/devices", get(list_devices))
        .route("/devices/pair", post(start_pairing))
        .route("/devices/{id}", axum::routing::delete(revoke_device))
        .route("/remote", get(remote_status).put(update_remote))
        .route("/sync/events", get(sync_events))
        .route("/peer/ws", get(peer::ws))
        .route("/peer/status", get(peer::get_status))
        .route("/peer/link", axum::routing::put(peer::put_link).delete(peer::delete_link))
        .route("/outbox", post(outbox_send));

    Router::new()
        .nest("/api", api)
        .route("/ws", get(ws_handler))
        .route("/mcp/{session}", post(mcp::post).get(mcp::get))
        .route("/", get(ui::index))
        .route("/index.html", get(ui::index))
        .route("/preview/f/{token}/{*path}", get(preview::file))
        .route("/preview/c/{token}/{name}", get(preview::cached))
        .route("/preview/mermaid", get(preview::mermaid_host))
        .fallback(get(ui::asset))
        .layer(axum::middleware::map_response(revalidate))
        .layer(axum::middleware::from_fn_with_state(auth, auth::guard))
        .with_state(state)
}

/// UI files change with every OXIDE update, so the WebView must revalidate them instead of
/// running a stale cached script. Everything is local, so the extra check costs nothing.
async fn revalidate(mut res: Response) -> Response {
    res.headers_mut()
        .entry(axum::http::header::CACHE_CONTROL)
        .or_insert(axum::http::HeaderValue::from_static("no-cache"));
    res
}

/// The data folder: `OXIDE_HOME`, or `~/.oxide`.
pub fn home_dir() -> PathBuf {
    default_oxide_home()
}

/// Starts the OXIDE daemon server on `addr` and returns the bound `SocketAddr` + server task handle.
pub async fn spawn_daemon(
    addr: SocketAddr,
    ui_dir: Option<PathBuf>,
) -> anyhow::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    spawn_daemon_with_role(addr, ui_dir, oxide_protocol::MachineRole::Pc).await
}

/// [`spawn_daemon`] for a given machine role (`OXIDE_ROLE=server` on the always-on server).
pub async fn spawn_daemon_with_role(
    addr: SocketAddr,
    ui_dir: Option<PathBuf>,
    role: oxide_protocol::MachineRole,
) -> anyhow::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let home = default_oxide_home();
    let db_path = home.join("oxide.db");
    let store = OxideStore::open_file(&db_path)?;
    let engine = OxideEngine::new(store, Some(home.clone()))?;
    engine.set_role(role);
    // A scheduled task of this machine still marked running was cut off by the last exit.
    engine.clear_stale_runs();

    // Bind before touching the token file, so a second instance that fails to bind
    // can't overwrite the running daemon's token.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;

    let remote = Arc::new(remote::RemoteHub::load(&home));
    let auth = AuthConfig::generate().with_devices(Arc::clone(&remote.devices));
    auth.persist(&home.join("daemon.token"))?;
    std::fs::write(home.join("daemon.url"), format!("http://{bound}"))?;
    remote.spawn_recorder(engine.subscribe());
    // CLI drivers reach OXIDE's browser/terminal/PC tools through /mcp/{chat}.
    engine.set_mcp_endpoint(format!("http://{bound}"), auth.token());

    let sched_engine = Arc::clone(&engine);
    let state = AppState {
        engine,
        started_at: Instant::now(),
        auth: auth.clone(),
        ui_dir,
        terms: Arc::default(),
        remote: Arc::clone(&remote),
        peer: Arc::new(peer::PeerHub::default()),
    };
    // The PC keeps its chats in sync with its server, when one is set up.
    peer::spawn_client(state.clone());
    // Remote access stays as the user left it (off unless they turned it on).
    // At boot Tailscale may not have an address yet, so a failed start is tried again.
    let cfg = remote.config();
    if cfg.mode != remote::RemoteMode::Off {
        let (remote, auth, st) = (Arc::clone(&remote), auth.clone(), state.clone());
        tokio::spawn(async move {
            let delays = [2u64, 4, 8, 16, 30, 30, 30, 30, 30, 30].map(std::time::Duration::from_secs);
            let started = until_ok(
                || {
                    let (remote, auth, st) = (Arc::clone(&remote), auth.clone(), st.clone());
                    async move {
                        // The user may have changed or turned it off since boot.
                        let cfg = remote.config();
                        if cfg.mode == remote::RemoteMode::Off || remote.status().running {
                            return true;
                        }
                        match remote.apply(cfg, &auth, st).await.error {
                            Some(e) => {
                                tracing::warn!("remote access not started yet: {e}");
                                false
                            }
                            None => true,
                        }
                    }
                },
                delays.into_iter(),
            )
            .await;
            if !started {
                tracing::warn!("remote access not started; turn it on again in Settings");
            }
        });
    }
    let app = build_router(state);

    // Background scheduled-agent ticker (every 60s).
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        interval.tick().await;
        loop {
            interval.tick().await;
            sched_engine.tick_schedules().await;
        }
    });

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((bound, handle))
}

async fn health(State(st): State<AppState>) -> Json<HealthResponse> {
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ".".into());
    Json(HealthResponse {
        name: "oxide-daemon",
        version: env!("CARGO_PKG_VERSION"),
        uptime_ms: st.started_at.elapsed().as_millis() as u64,
        pc_control_armed: st.engine.is_pc_control_armed().await,
        has_window: instance::has_window(),
        cwd,
    })
}

/// Imported chats can be long, so the list carries their timelines only on request
/// (`GET /sessions/{id}`): those entries come back with `timeline: []`,
/// `timeline_lazy: true` and `timeline_len`.
async fn list_sessions(State(st): State<AppState>) -> impl IntoResponse {
    let sessions = st.engine.list_sessions().await;
    let out: Vec<serde_json::Value> = sessions
        .into_iter()
        .map(|mut s| {
            let lazy = s.source.is_some();
            let len = s.timeline.len();
            if lazy {
                s.timeline.clear();
            }
            let mut v = serde_json::to_value(&s).unwrap_or_default();
            if lazy && let Some(obj) = v.as_object_mut() {
                obj.insert("timeline_lazy".into(), true.into());
                obj.insert("timeline_len".into(), len.into());
            }
            v
        })
        .collect();
    Json(out)
}

async fn set_group(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.set_group(id, req.group).await?))
}

#[derive(Deserialize)]
struct RenameRequest {
    name: String,
}

async fn rename_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<RenameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.rename_session(id, &req.name).await?))
}

/// `POST /api/window/show`: a second start of the app asks the first to come forward.
async fn show_window(State(st): State<AppState>) -> StatusCode {
    st.engine.emit(oxide_protocol::OxideEvent::ShowWindow);
    StatusCode::NO_CONTENT
}

async fn import_scan(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.import_scan().await)
}

async fn import_chats(
    State(st): State<AppState>,
    Json(req): Json<ImportRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.import_chats(req).await?))
}

#[derive(Deserialize)]
struct CreateSessionBody {
    #[serde(flatten)]
    req: CreateSessionRequest,
    /// Which machine runs the new chat (default: this one).
    #[serde(default)]
    run_on: Option<ChatHome>,
}

fn machine_label(h: ChatHome) -> &'static str {
    match h {
        ChatHome::Pc => "PC",
        ChatHome::Server => "Server",
    }
}

fn status_error(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

async fn create_session(
    State(st): State<AppState>,
    Json(body): Json<CreateSessionBody>,
) -> Result<Response, ApiError> {
    let target = body.run_on.unwrap_or_else(|| st.engine.role_home());
    let mut body = body;
    if target == st.engine.role_home() {
        if body.run_on.is_some() && body.req.repo_path.trim().is_empty() {
            // "Home folder" in the phone's new-chat sheet; a forwarded one is filled where it runs.
            body.req.repo_path = peer::default_folder(&st.engine);
        }
        let sess = st.engine.create_session(body.req).await?;
        return Ok((StatusCode::CREATED, Json(sess)).into_response());
    }
    if st.peer.send_frame(&peer::PeerFrame::Create { request: Box::new(body.req) }) {
        return Ok((StatusCode::ACCEPTED, Json(serde_json::json!({ "status": "forwarded" }))).into_response());
    }
    Ok(status_error(StatusCode::CONFLICT, format!("{} is offline", machine_label(target))))
}

#[derive(Deserialize)]
struct MoveHomeRequest {
    to: ChatHome,
}

/// `POST /api/sessions/{id}/home`: Continue on server / Continue on PC.
async fn move_home(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<MoveHomeRequest>,
) -> Result<Response, ApiError> {
    let s = st.engine.get_session(id).await?;
    if st.engine.home_of(&s) == req.to {
        return Ok(Json(s).into_response());
    }
    // Handing a chat to the other machine needs it online: it runs the chat from then on.
    if req.to != st.engine.role_home() && !st.peer.is_connected() {
        return Ok(status_error(StatusCode::CONFLICT, format!("{} is offline", machine_label(req.to))));
    }
    if st.engine.is_local_home(&s) {
        return Ok(Json(st.engine.move_home(id, req.to).await?).into_response());
    }
    if st.peer.send_frame(&peer::PeerFrame::MoveHome { session_id: id, to: req.to }) {
        return Ok((StatusCode::ACCEPTED, Json(s)).into_response());
    }
    // The chat's home is unreachable and the user takes it over here.
    let moved = st.engine.move_home(id, req.to).await?;
    peer::run_queued_here(&st, id).await;
    Ok(Json(st.engine.get_session(id).await.unwrap_or(moved)).into_response())
}

/// Runs `attempt` until it succeeds, waiting each delay in turn between tries. False when the
/// delays run out first.
async fn until_ok<F, Fut>(mut attempt: F, delays: impl Iterator<Item = std::time::Duration>) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    if attempt().await {
        return true;
    }
    for delay in delays {
        tokio::time::sleep(delay).await;
        if attempt().await {
            return true;
        }
    }
    false
}

/// Sends a prompt to the chat's home; `None` means "run it here".
async fn route_prompt(st: &AppState, s: &Session, client_msg_id: String, text: &str, attachments: &[String]) -> Option<Response> {
    match peer::dispatch_prompt(st, s, client_msg_id, text.to_string(), attachments.to_vec()).await {
        peer::Dispatch::Local => None,
        peer::Dispatch::Forwarded => Some((StatusCode::ACCEPTED, Json(serde_json::json!({ "status": "forwarded", "session": s }))).into_response()),
        peer::Dispatch::Queued => Some((StatusCode::ACCEPTED, Json(serde_json::json!({ "status": "queued", "session": s }))).into_response()),
        peer::Dispatch::Unreachable => Some(status_error(StatusCode::SERVICE_UNAVAILABLE, "Server unreachable")),
    }
}

async fn get_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.get_session(id).await?))
}

async fn delete_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    st.engine.delete_session(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn toggle_archive(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.toggle_archive(id).await?))
}

async fn toggle_pin(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.toggle_pin(id).await?))
}

async fn fork_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<ForkSessionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let fork = st.engine.fork_session(id, req.upto_entry_id).await?;
    Ok((StatusCode::CREATED, Json(fork)))
}

/// History rewrites (retry, rewind, compact, race, plan run) happen only where the chat runs,
/// so every rewrite carries that machine's clock and the two copies merge cleanly.
async fn not_home_here(st: &AppState, id: Uuid) -> Result<Option<Response>, ApiError> {
    let s = st.engine.get_session(id).await?;
    if st.engine.is_local_home(&s) {
        return Ok(None);
    }
    let msg = format!("This chat runs on the {}; continue it here first", machine_label(st.engine.home_of(&s)));
    Ok(Some(status_error(StatusCode::CONFLICT, msg)))
}

async fn retry_turn(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<RetryTurnRequest>,
) -> Result<Response, ApiError> {
    if let Some(r) = not_home_here(&st, id).await? {
        return Ok(r);
    }
    Ok(Json(st.engine.retry_turn(id, req.turn, req.text).await?).into_response())
}

#[derive(Deserialize)]
struct AddWorkspaceRequest {
    path: String,
    name: Option<String>,
}

async fn list_workspaces(State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.list_workspaces()?))
}

async fn add_workspace(
    State(st): State<AppState>,
    Json(req): Json<AddWorkspaceRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let ws = st.engine.add_workspace(&req.path, req.name.as_deref())?;
    Ok((StatusCode::CREATED, Json(ws)))
}

async fn delete_workspace(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    st.engine.delete_workspace(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn send_prompt(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<SendPromptRequest>,
) -> Result<Response, ApiError> {
    if req.text.trim().is_empty() {
        return Err(ApiError(OxideError::InvalidInput("prompt text cannot be empty".into())));
    }
    let s = st.engine.get_session(id).await?;
    // A chat that runs on the other machine can't see this PC's assistant files, so its
    // instructions travel inside the first prompt (later turns use the CLI's own history).
    let mut text = req.text.clone();
    let first_turn = !s.timeline.iter().any(|e| matches!(e, oxide_protocol::TimelineEntry::UserPrompt { .. }));
    let remote_assistant = (first_turn && !st.engine.is_local_home(&s))
        .then(|| st.engine.assistant_for(id))
        .flatten()
        .filter(|a| !a.system_prompt.trim().is_empty());
    if let Some(a) = remote_assistant {
        text = oxide_core::drivers::with_assistant_rules(&a.system_prompt, &text);
    }
    if let Some(r) = route_prompt(&st, &s, Uuid::new_v4().to_string(), &text, &req.attachments).await {
        return Ok(r);
    }
    let updated = st.engine.send_prompt(id, req).await?;
    Ok(Json(updated).into_response())
}

async fn stop_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let s = st.engine.get_session(id).await?;
    if !st.engine.is_local_home(&s) {
        if st.peer.send_frame(&peer::PeerFrame::Stop { session_id: id }) {
            return Ok(Json(s).into_response());
        }
        let msg = format!("{} is offline; the chat keeps running there", machine_label(st.engine.home_of(&s)));
        return Ok(status_error(StatusCode::SERVICE_UNAVAILABLE, msg));
    }
    Ok(Json(st.engine.stop_session(id).await?).into_response())
}

async fn switch_driver(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<SwitchDriverRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        st.engine.switch_driver(id, req.driver, req.model).await?,
    ))
}

async fn set_autonomy(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateAutonomyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.set_autonomy(id, req.autonomy).await?))
}

async fn set_repo(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetRepoRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.set_repo_path(id, req.repo_path).await?))
}

async fn rewind_checkpoint(
    State(st): State<AppState>,
    Path((id, cp)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    if let Some(r) = not_home_here(&st, id).await? {
        return Ok(r);
    }
    let (session, files) = st.engine.rewind_with_files(id, &cp).await?;
    let mut v = serde_json::to_value(session).map_err(|e| ApiError(OxideError::InvalidInput(e.to_string())))?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("rewind_files".into(), serde_json::to_value(files).unwrap_or_default());
    }
    Ok(Json(v).into_response())
}

async fn compact_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    if let Some(r) = not_home_here(&st, id).await? {
        return Ok(r);
    }
    Ok(Json(st.engine.compact_session(id).await?).into_response())
}

#[derive(Deserialize)]
struct CommitRequest {
    message: String,
}

async fn commit_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<CommitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let summary = st.engine.commit_session(id, &req.message).await?;
    Ok(Json(serde_json::json!({ "summary": summary })))
}

async fn merge_session(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let (session, summary) = st.engine.merge_session(id).await?;
    Ok(Json(serde_json::json!({ "session": session, "summary": summary })))
}

async fn export_report(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let md = st.engine.export_report(id).await?;
    Ok(Json(serde_json::json!({ "markdown": md })))
}

async fn run_race(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<RaceRequest>,
) -> Result<Response, ApiError> {
    if let Some(r) = not_home_here(&st, id).await? {
        return Ok(r);
    }
    Ok(Json(st.engine.run_race(id, req).await?).into_response())
}

async fn resolve_race(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<RaceResolveRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.resolve_race(id, req).await?))
}

async fn plan_run(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<PlanRunRequest>,
) -> Result<Response, ApiError> {
    if let Some(r) = not_home_here(&st, id).await? {
        return Ok(r);
    }
    Ok(Json(st.engine.run_planner_workers(id, req).await?).into_response())
}

async fn resolve_gate(
    State(st): State<AppState>,
    Path(gate_id): Path<Uuid>,
    Json(req): Json<ResolveApprovalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    match st.engine.resolve_approval(gate_id, req.decision).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        // The gate waits on the other machine (a chat that runs there).
        Err(OxideError::GateNotFound(_)) if st.peer.send_frame(&peer::PeerFrame::ResolveGate { gate_id, decision: req.decision }) => {
            Ok(StatusCode::NO_CONTENT)
        }
        Err(e) => Err(ApiError(e)),
    }
}

async fn get_quotas(State(st): State<AppState>) -> impl IntoResponse {
    st.engine.refresh_claude_usage();
    Json(st.engine.get_quotas().await)
}

async fn update_quotas(
    State(st): State<AppState>,
    Json(limits): Json<serde_json::Value>,
) -> Result<impl IntoResponse, ApiError> {
    st.engine.save_provider_limits(limits)?;
    Ok(Json(st.engine.get_quotas().await))
}

/// API keys never travel back to the page: only their last four characters.
fn masked_providers(mut cfg: ProviderSettings) -> ProviderSettings {
    use oxide_core::secrets::mask;
    cfg.groq_api_key = mask(&cfg.groq_api_key);
    cfg.openai_api_key = mask(&cfg.openai_api_key);
    cfg.gemini_api_key = mask(&cfg.gemini_api_key);
    cfg
}

async fn get_providers(State(st): State<AppState>) -> impl IntoResponse {
    Json(masked_providers(st.engine.get_provider_settings()))
}

async fn update_providers(
    State(st): State<AppState>,
    Json(mut cfg): Json<ProviderSettings>,
) -> Result<impl IntoResponse, ApiError> {
    use oxide_core::secrets::is_masked;
    // A masked value came back unchanged: keep the stored key.
    let current = st.engine.get_provider_settings();
    if is_masked(&cfg.groq_api_key) {
        cfg.groq_api_key = current.groq_api_key;
    }
    if is_masked(&cfg.openai_api_key) {
        cfg.openai_api_key = current.openai_api_key;
    }
    if is_masked(&cfg.gemini_api_key) {
        cfg.gemini_api_key = current.gemini_api_key;
    }
    st.engine.save_provider_settings(&cfg)?;
    Ok(Json(masked_providers(st.engine.get_provider_settings())))
}

async fn list_models() -> impl IntoResponse {
    let mut codex = oxide_core::drivers::discover_codex_models();
    codex.push("default".into());
    Json(serde_json::json!({
        "auto": ["auto"],
        "claude_cli": ["sonnet", "opus", "haiku", "default"],
        "codex_cli": codex,
        "gemini_cli": ["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash", "default"],
        "antigravity_cli": ["default"],
        "open_code_cli": ["opencode-default", "default"],
        "groq_api": ["llama-3.3-70b-versatile", "llama-3.1-8b-instant", "deepseek-r1-distill-llama-70b", "qwen-qwq-32b", "mixtral-8x7b-32768"],
        "open_ai_compatible": ["gpt-4.1", "gpt-4.1-mini", "o3", "o4-mini", "gpt-4o"],
        "local_server": ["qwen2.5-coder-32b", "deepseek-r1:14b", "llama3.2:latest", "codellama:13b"],
        "mock": ["oxide-sim-v1"]
    }))
}

async fn detect_ports(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.detect_ports().await)
}

async fn list_mcps(State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.list_mcps()?))
}

async fn toggle_mcp(
    State(st): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.toggle_mcp(&id)?))
}

async fn get_voice(State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.get_voice_config()?))
}

async fn update_voice(
    State(st): State<AppState>,
    Json(cfg): Json<VoiceConfig>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.update_voice_config(cfg)?))
}

async fn list_memory(
    State(st): State<AppState>,
    Query(q): Query<MemoryQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.list_memory(q.repo_path.as_deref())?))
}

async fn upsert_memory(
    State(st): State<AppState>,
    Json(req): Json<UpsertMemoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let entry = st
        .engine
        .upsert_memory(&req.repo_path, &req.key, &req.value, req.source_driver)?;
    Ok((StatusCode::CREATED, Json(entry)))
}

async fn list_prompts(State(st): State<AppState>, Query(q): Query<MemoryQuery>) -> impl IntoResponse {
    Json(st.engine.list_prompts(q.repo_path.as_deref()))
}

async fn list_extensions(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.list_extensions())
}

/// Assistants for the home screen, which chats use which, and whether each CLI looks signed in.
async fn list_assistants(State(st): State<AppState>) -> impl IntoResponse {
    let home = oxide_core::usage::user_home();
    let sign_in: serde_json::Map<String, serde_json::Value> = oxide_core::assistants::cli_sign_in(home.as_deref())
        .into_iter()
        .filter_map(|(k, v)| {
            let key = serde_json::to_value(&k).ok()?.as_str()?.to_string();
            Some((key, serde_json::json!(v)))
        })
        .collect();
    Json(serde_json::json!({
        "assistants": st.engine.list_assistants(),
        "links": st.engine.chat_assistant_links(),
        "sign_in": sign_in,
    }))
}

async fn save_assistant(
    State(st): State<AppState>,
    Json(a): Json<oxide_protocol::ExternalAgentProfile>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.save_assistant(&a)?))
}

async fn delete_assistant(State(st): State<AppState>, Path(id): Path<String>) -> Result<impl IntoResponse, ApiError> {
    st.engine.delete_assistant(&id)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ChatAssistantBody {
    assistant_id: Option<String>,
}

async fn set_chat_assistant(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<ChatAssistantBody>,
) -> Result<impl IntoResponse, ApiError> {
    st.engine.get_session(id).await?;
    st.engine.set_chat_assistant(id, b.assistant_id.as_deref())?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Native local filesystem listing for the active workspace folder.
async fn fs_list(Query(q): Query<PathQuery>) -> Result<impl IntoResponse, ApiError> {
    let base = q
        .path
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    if !base.is_dir() {
        return Err(OxideError::InvalidInput(format!(
            "not a directory: {}",
            base.display()
        ))
        .into());
    }

    let mut entries = Vec::new();
    for item in std::fs::read_dir(&base).map_err(OxideError::Io)?.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        if name == "target" || name == "node_modules" || name == ".git" {
            continue;
        }
        let path = item.path();
        let meta = item.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        entries.push(FsEntry {
            name,
            path: path.display().to_string(),
            is_dir,
            size_bytes,
        });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    let canonical = std::fs::canonicalize(&base).unwrap_or(base);
    let parent = canonical.parent().map(display_path);
    Ok(Json(serde_json::json!({
        "dir": display_path(&canonical),
        "parent": parent,
        "entries": entries
    })))
}

/// Windows `canonicalize` returns verbatim paths (`\\?\C:\...`, `\\?\UNC\server\share`);
/// show and hand out the ordinary form instead.
fn display_path(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

/// Native local file reader (capped at 128KB for safe instant preview).
async fn fs_read(Query(q): Query<PathQuery>) -> Result<impl IntoResponse, ApiError> {
    let p = q
        .path
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| OxideError::InvalidInput("missing path query parameter".into()))?;
    let path = PathBuf::from(&p);
    if !path.is_file() {
        return Err(OxideError::InvalidInput(format!("not a file: {p}")).into());
    }
    let bytes = std::fs::read(&path).map_err(OxideError::Io)?;
    let truncated = bytes.len() > 131_072;
    let slice = if truncated { &bytes[..131_072] } else { &bytes[..] };
    let content = String::from_utf8_lossy(slice).to_string();
    Ok(Json(serde_json::json!({
        "path": path.display().to_string(),
        "content": content,
        "truncated": truncated
    })))
}

#[cfg(not(feature = "desktop"))]
fn no_dialogs() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "error": "File dialogs are not available on the server" })),
    )
        .into_response()
}

#[cfg(not(feature = "desktop"))]
async fn fs_pick_folder() -> Response {
    no_dialogs()
}

#[cfg(not(feature = "desktop"))]
async fn fs_pick_file() -> Response {
    no_dialogs()
}

/// Opens the native OS folder picker dialog so the user can attach any local repo/project.
#[cfg(feature = "desktop")]
async fn fs_pick_folder() -> impl IntoResponse {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .ok()
        .flatten()
        .map(|p| p.display().to_string());
    Json(serde_json::json!({ "path": picked }))
}

/// Opens the native OS file picker dialog to attach one or more files to the prompt.
#[cfg(feature = "desktop")]
async fn fs_pick_file() -> impl IntoResponse {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_files())
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>();
    Json(serde_json::json!({ "paths": picked }))
}

/// Reveals a file or folder in the native OS file manager (Windows Explorer / Finder / xdg-open).
async fn fs_reveal(Json(body): Json<serde_json::Value>) -> Result<impl IntoResponse, ApiError> {
    let Some(path_str) = body.get("path").and_then(|v| v.as_str()) else {
        return Err(OxideError::InvalidInput("missing path".into()).into());
    };
    let path = PathBuf::from(path_str);
    if !path.exists() {
        return Err(OxideError::InvalidInput(format!("path not found: {path_str}")).into());
    }
    if cfg!(windows) {
        let arg = if path.is_file() {
            format!("/select,{}", path.display())
        } else {
            path.display().to_string()
        };
        let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
    } else if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("open").args(["-R", path_str]).spawn();
    } else {
        let target = if path.is_file() {
            path.parent().unwrap_or(&path)
        } else {
            &path
        };
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Inspects live git status, changed file list, and diff in the requested repository folder.
async fn git_diff(Query(q): Query<PathQuery>) -> impl IntoResponse {
    let dir = q
        .path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| ".".into());

    let status_out = tokio::process::Command::new("git").quiet()
        .args(["status", "--short", "--branch"])
        .current_dir(&dir)
        .output()
        .await;

    let Ok(st) = status_out else {
        return Json(serde_json::json!({ "is_git": false, "status": "", "changed_files": [], "diff": "" }));
    };
    if !st.status.success() {
        return Json(serde_json::json!({ "is_git": false, "status": "", "changed_files": [], "diff": "" }));
    }

    let diff_out = tokio::process::Command::new("git").quiet()
        .args(["diff"])
        .current_dir(&dir)
        .output()
        .await;

    let status_str = String::from_utf8_lossy(&st.stdout).to_string();
    let base_dir = PathBuf::from(&dir);
    let changed_files: Vec<serde_json::Value> = status_str
        .lines()
        .filter(|l| !l.starts_with("##") && l.len() > 3)
        .map(|l| {
            let code = l[..2].trim().to_string();
            let rel = l[3..].trim().trim_matches('"').to_string();
            let full = base_dir.join(&rel).display().to_string();
            serde_json::json!({ "status": code, "rel_path": rel, "full_path": full })
        })
        .collect();

    let mut diff_str = diff_out
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    if diff_str.len() > 65_536 {
        diff_str.truncate(65_536);
        diff_str.push_str("\n... [diff truncated at 64KB]");
    }

    let hunks = oxide_core::worktree::parse_diff_hunks(&diff_str);
    Json(serde_json::json!({
        "is_git": true,
        "status": status_str,
        "changed_files": changed_files,
        "diff": diff_str,
        "hunks": hunks
    }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn search_sessions(
    State(st): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let query = q.q.unwrap_or_default();
    let hits = st.engine.search_sessions(&query, q.limit.unwrap_or(30))?;
    Ok(Json(hits))
}

#[derive(Deserialize)]
struct GitHunkRequest {
    path: Option<String>,
    patch: String,
    accept: bool,
}

async fn git_hunk(Json(req): Json<GitHunkRequest>) -> Result<impl IntoResponse, ApiError> {
    let dir = req
        .path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| ".".into());
    oxide_core::worktree::apply_hunk(std::path::Path::new(&dir), &req.patch, req.accept).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn list_schedules(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.list_schedules())
}

/// A task that runs on the other machine is changed only while that machine is reachable,
/// so its home always has the newest copy before it runs again.
fn schedule_home_offline(st: &AppState, home: ChatHome) -> Option<Response> {
    (home != st.engine.role_home() && !st.peer.is_connected())
        .then(|| status_error(StatusCode::CONFLICT, format!("{} is offline", machine_label(home))))
}

fn stored_schedule(st: &AppState, id: Uuid) -> Option<ScheduledAgent> {
    st.engine.list_schedules().into_iter().find(|s| s.id == id)
}

async fn upsert_schedule(
    State(st): State<AppState>,
    Json(mut req): Json<ScheduledAgent>,
) -> Result<Response, ApiError> {
    if req.id.is_nil() {
        req.id = Uuid::new_v4();
    }
    if req.home.is_none() && stored_schedule(&st, req.id).is_none() {
        // New tasks run on the server once there is one; without one, here.
        req.home = Some(if peer::sync_set_up(&st) { ChatHome::Server } else { st.engine.role_home() });
    }
    let home = stored_schedule(&st, req.id)
        .and_then(|s| s.home)
        .or(req.home)
        // A task from before sync belongs to this machine.
        .unwrap_or_else(|| st.engine.role_home());
    if let Some(r) = schedule_home_offline(&st, home) {
        return Ok(r);
    }
    Ok(Json(st.engine.upsert_schedule(req)?).into_response())
}

async fn delete_schedule(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    if let Some(home) = stored_schedule(&st, id).and_then(|s| s.home)
        && let Some(r) = schedule_home_offline(&st, home)
    {
        return Ok(r);
    }
    st.engine.delete_schedule(id)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /api/schedules/{id}/run`: runs it now on its home (202; the result arrives as the
/// `[SCHED]` chat and the task's last run).
async fn run_schedule(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let s = stored_schedule(&st, id)
        .ok_or_else(|| ApiError(OxideError::InvalidInput(format!("schedule {id} not found"))))?;
    let home = s.home.unwrap_or_else(|| st.engine.role_home());
    if home == st.engine.role_home() {
        if s.running {
            return Ok(status_error(StatusCode::CONFLICT, "this task is already running"));
        }
        let engine = st.engine.clone();
        tokio::spawn(async move {
            if let Err(e) = engine.run_scheduled_agent(id).await {
                tracing::warn!("scheduled task {id}: {e}");
            }
        });
        return Ok((StatusCode::ACCEPTED, Json(serde_json::json!({ "status": "started" }))).into_response());
    }
    if peer::forward_run_schedule(&st, id) {
        return Ok((StatusCode::ACCEPTED, Json(serde_json::json!({ "status": "forwarded" }))).into_response());
    }
    Ok(status_error(StatusCode::CONFLICT, format!("{} is offline", machine_label(home))))
}

/// `POST /api/schedules/{id}/home`: Run on server / Run on PC.
async fn move_schedule(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<MoveHomeRequest>,
) -> Result<Response, ApiError> {
    let current = stored_schedule(&st, id).and_then(|s| s.home).unwrap_or_else(|| st.engine.role_home());
    for side in [current, req.to] {
        if let Some(r) = schedule_home_offline(&st, side) {
            return Ok(r);
        }
    }
    Ok(Json(st.engine.move_schedule(id, req.to, |p| peer::inside(p, &peer::default_folder(&st.engine)))?).into_response())
}

async fn list_recovery(State(st): State<AppState>) -> impl IntoResponse {
    let ids = st.engine.recovered_sessions();
    Json(serde_json::json!({ "recovered_ids": ids }))
}

#[derive(Deserialize)]
struct AutostartRequest {
    enabled: bool,
}

async fn get_autostart() -> impl IntoResponse {
    Json(serde_json::json!({ "enabled": is_autostart_enabled(), "supported": cfg!(windows) }))
}

async fn set_autostart(Json(req): Json<AutostartRequest>) -> Result<impl IntoResponse, ApiError> {
    apply_autostart(req.enabled)?;
    Ok(Json(serde_json::json!({ "enabled": req.enabled, "supported": cfg!(windows) })))
}

async fn upsert_mcp(
    State(st): State<AppState>,
    Json(cfg): Json<McpServerConfig>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.upsert_mcp(cfg)?))
}

async fn probe_mcp(
    State(st): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let tools = st.engine.probe_mcp(&id).await?;
    Ok(Json(serde_json::json!({ "tools": tools, "count": tools.len() })))
}

async fn pc_windows(State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let wins = st
        .engine
        .pc()
        .list_windows_preview()
        .await
        .map_err(|e| ApiError(OxideError::InvalidInput(e.to_string())))?;
    Ok(Json(wins))
}

#[derive(Deserialize)]
struct PcLockRequest {
    app: Option<String>,
}

async fn pc_lock(
    State(st): State<AppState>,
    Json(req): Json<PcLockRequest>,
) -> impl IntoResponse {
    let locked = st.engine.pc().set_locked_app(req.app);
    Json(serde_json::json!({ "locked_app": locked }))
}

async fn get_voice_status(State(st): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(st.engine.local_voice_status()?))
}

async fn voice_stt(
    State(st): State<AppState>,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let text = st.engine.voice_transcribe(&body, "audio/wav").await?;
    Ok(Json(serde_json::json!({ "text": text })))
}

#[derive(Deserialize)]
struct VoiceTtsRequest {
    text: String,
    voice: Option<String>,
}

async fn voice_tts(
    State(st): State<AppState>,
    Json(req): Json<VoiceTtsRequest>,
) -> Result<Response, ApiError> {
    let wav = st
        .engine
        .voice_synthesize(&req.text, req.voice.as_deref())
        .await?;
    Ok(([(axum::http::header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

fn is_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("reg.exe").quiet()
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "OXIDE",
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn apply_autostart(enabled: bool) -> Result<(), ApiError> {
    #[cfg(windows)]
    {
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| ApiError(OxideError::InvalidInput(e.to_string())))?;
            let val = format!("\"{}\"", exe.display());
            let out = std::process::Command::new("reg.exe").quiet()
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "OXIDE",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ])
                .output()
                .map_err(|e| ApiError(OxideError::InvalidInput(e.to_string())))?;
            if !out.status.success() {
                return Err(ApiError(OxideError::InvalidInput(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                )));
            }
        } else {
            let _ = std::process::Command::new("reg.exe").quiet()
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "OXIDE",
                    "/f",
                ])
                .output();
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(())
    }
}

/// Runs a bounded shell command inside the active project folder for the live TERM inspector tab.
async fn shell_run(Json(req): Json<ShellRunRequest>) -> Result<impl IntoResponse, ApiError> {
    let command = req.command.trim();
    if command.is_empty() {
        return Err(OxideError::InvalidInput("command cannot be empty".into()).into());
    }
    let cwd = req
        .cwd
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ".".into());

    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("powershell.exe").quiet();
        c.args(["-NoProfile", "-Command", command]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh").quiet();
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(&cwd).kill_on_drop(true);

    let out = tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output())
        .await
        .map_err(|_| OxideError::InvalidInput("command timed out after 60s".into()))?
        .map_err(OxideError::Io)?;

    Ok(Json(serde_json::json!({
        "exit_code": out.status.code().unwrap_or(-1),
        "stdout": String::from_utf8_lossy(&out.stdout),
        "stderr": String::from_utf8_lossy(&out.stderr)
    })))
}

async fn halt_pc_control(State(st): State<AppState>) -> Response {
    let reason = "Emergency kill switch triggered";
    st.engine.halt_pc_control(reason).await;
    if st.engine.role() == MachineRole::Server {
        if st.peer.send_frame(&peer::PeerFrame::HaltPc { reason: reason.into() }) {
            return Json(serde_json::json!({ "armed": false, "pc_reached": true })).into_response();
        }
        let body = serde_json::json!({ "armed": false, "pc_reached": false, "error": "PC is offline; HALT did not reach it" });
        return (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response();
    }
    Json(serde_json::json!({ "armed": false })).into_response()
}

async fn arm_pc_control(
    State(st): State<AppState>,
    Json(req): Json<PcArmRequest>,
) -> impl IntoResponse {
    let armed = st.engine.set_pc_control_armed(req.armed).await;
    Json(serde_json::json!({ "armed": armed }))
}

async fn pc_status(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.pc().status().await)
}

fn pc_err(e: oxide_core::pc::PcError) -> Response {
    let status = match e {
        oxide_core::pc::PcError::NotArmed | oxide_core::pc::PcError::Failsafe => StatusCode::CONFLICT,
        oxide_core::pc::PcError::WindowLocked(_) => StatusCode::FORBIDDEN,
        oxide_core::pc::PcError::Other(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(serde_json::json!({ "error": e.to_string() }))).into_response()
}

/// The user's own view of their screen (the settings preview, later the phone).
async fn pc_screen(State(st): State<AppState>) -> Response {
    match st.engine.pc().preview().await {
        Ok(shot) => Json(shot).into_response(),
        Err(e) => pc_err(e),
    }
}

/// Input from the user's own remote view. Same rules as the agent: only while armed,
/// and the failsafe corner still halts.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PcAction {
    Click { x: f64, y: f64, #[serde(default)] button: String, #[serde(default)] double: bool },
    Move { x: f64, y: f64 },
    Type { text: String },
    Key { combo: String },
    Scroll { dy: i32, x: Option<f64>, y: Option<f64> },
}

async fn pc_action(State(st): State<AppState>, Json(a): Json<PcAction>) -> Response {
    let pc = st.engine.pc();
    let res = match a {
        PcAction::Click { x, y, button, double } => pc.click(x, y, &button, double).await,
        PcAction::Move { x, y } => pc.move_to(x, y).await,
        PcAction::Type { text } => pc.type_text(&text).await,
        PcAction::Key { combo } => pc.key(&combo).await,
        PcAction::Scroll { dy, x, y } => pc.scroll(dy, x.zip(y)).await,
    };
    match res {
        Ok(msg) => Json(serde_json::json!({ "ok": true, "message": msg })).into_response(),
        Err(e) => pc_err(e),
    }
}

/* ===== Remote access: pairing, devices, sync, outbox ===== */

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    platform: String,
}

/// A device trades a one-time code for its token. No token needed (the code is the secret).
async fn pair_device(State(st): State<AppState>, Json(req): Json<PairRequest>) -> Response {
    match st.remote.redeem(&req.code, &req.device_name, &req.platform) {
        Ok((device, token)) => Json(serde_json::json!({
            "device": device,
            "token": token,
            "boot_id": st.remote.boot_id(),
        }))
        .into_response(),
        Err(e) => {
            let status = match e {
                remote::PairError::BadCode => StatusCode::UNAUTHORIZED,
                remote::PairError::TooManyAttempts => StatusCode::TOO_MANY_REQUESTS,
            };
            (status, Json(serde_json::json!({ "error": e.to_string() }))).into_response()
        }
    }
}

async fn list_devices(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.remote.devices.list())
}

#[derive(Deserialize)]
struct StartPairingRequest {
    scope: auth::Scope,
}

async fn start_pairing(State(st): State<AppState>, Json(req): Json<StartPairingRequest>) -> Response {
    match st.remote.new_pairing(req.scope) {
        Ok(offer) => Json(offer).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn revoke_device(State(st): State<AppState>, Path(id): Path<Uuid>) -> StatusCode {
    if st.remote.devices.revoke(id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

async fn remote_status(State(st): State<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({ "config": st.remote.config(), "status": st.remote.status() }))
}

async fn update_remote(State(st): State<AppState>, Json(cfg): Json<remote::RemoteConfig>) -> impl IntoResponse {
    let auth = st.auth.clone();
    let hub = Arc::clone(&st.remote);
    let status = hub.apply(cfg, &auth, st).await;
    Json(serde_json::json!({ "config": hub.config(), "status": status }))
}

#[derive(Deserialize)]
struct SyncQuery {
    #[serde(default)]
    since: u64,
    limit: Option<usize>,
}

async fn sync_events(State(st): State<AppState>, Query(q): Query<SyncQuery>) -> impl IntoResponse {
    Json(st.remote.events_since(q.since, q.limit.unwrap_or(500)))
}

#[derive(Deserialize)]
struct OutboxMessage {
    /// Chosen by the device; the same id is delivered once however often it is retried.
    client_msg_id: String,
    session_id: Uuid,
    text: String,
    #[serde(default)]
    attachments: Vec<String>,
}

async fn outbox_send(State(st): State<AppState>, Json(m): Json<OutboxMessage>) -> Result<Response, ApiError> {
    if m.client_msg_id.trim().is_empty() || m.client_msg_id.len() > 128 {
        return Err(ApiError(OxideError::InvalidInput("client_msg_id must be 1-128 characters".into())));
    }
    if !st.remote.outbox_first_time(&m.client_msg_id) {
        return Ok(Json(serde_json::json!({ "status": "duplicate" })).into_response());
    }
    let s = st.engine.get_session(m.session_id).await?;
    if let Some(r) = route_prompt(&st, &s, m.client_msg_id.clone(), &m.text, &m.attachments).await {
        return Ok(r);
    }
    let session = st
        .engine
        .send_prompt(m.session_id, SendPromptRequest { text: m.text, attachments: m.attachments })
        .await?;
    Ok(Json(serde_json::json!({ "status": "accepted", "session": session })).into_response())
}

async fn browser_state(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.engine.browser().state().await)
}

#[derive(Deserialize)]
struct NavigateRequest {
    url: String,
}

async fn browser_navigate(
    State(st): State<AppState>,
    Json(req): Json<NavigateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let b = st.engine.browser();
    b.navigate(&req.url).await?;
    Ok(Json(b.state().await))
}

async fn browser_close(State(st): State<AppState>) -> StatusCode {
    st.engine.browser().close().await;
    StatusCode::NO_CONTENT
}

async fn browser_ws(ws: WebSocketUpgrade, State(st): State<AppState>) -> Response {
    let b = st.engine.browser();
    ws.on_upgrade(move |socket| browser_view(b, socket))
}

/// What the WEB tab sends: navigation, and clicks/keys from the person watching.
/// Click coordinates are fractions (0..1) of the frame, so any display size works.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ViewerMsg {
    Navigate { url: String },
    Click { x: f64, y: f64 },
    Type { text: String },
    Key { key: String },
    Scroll { dy: f64 },
    Back,
    Forward,
    Reload,
}

fn ws_json(v: serde_json::Value) -> Message {
    Message::Text(v.to_string().into())
}

/// Streams screencast frames to one viewer and applies its input.
async fn browser_view(b: Arc<oxide_core::browser::AgentBrowser>, mut socket: WebSocket) {
    use oxide_core::browser::{VIEW_H, VIEW_W};
    if let Err(e) = b.ensure_started().await {
        let _ = socket
            .send(ws_json(serde_json::json!({ "type": "error", "message": e.to_string() })))
            .await;
        return;
    }
    let mut frames = match b.add_viewer().await {
        Ok(rx) => rx,
        Err(e) => {
            let _ = socket
                .send(ws_json(serde_json::json!({ "type": "error", "message": e.to_string() })))
                .await;
            return;
        }
    };
    let mut last_state = (false, String::new(), String::new());
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(1000));
    loop {
        tokio::select! {
            frame = frames.recv() => match frame {
                Ok(f) => {
                    let msg = serde_json::json!({ "type": "frame", "data": &*f.data, "w": f.width, "h": f.height });
                    if socket.send(ws_json(msg)).await.is_err() { break; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            _ = tick.tick() => {
                let st = b.state().await;
                let now = (st.running, st.url.clone(), st.title.clone());
                if now != last_state {
                    last_state = now;
                    let msg = serde_json::json!({ "type": "state", "running": st.running, "url": st.url, "title": st.title });
                    if socket.send(ws_json(msg)).await.is_err() { break; }
                }
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(t))) => {
                    let res = match serde_json::from_str::<ViewerMsg>(&t) {
                        Ok(ViewerMsg::Navigate { url }) => b.navigate(&url).await.map(|_| ()),
                        Ok(ViewerMsg::Click { x, y }) => {
                            b.click_at(x.clamp(0.0, 1.0) * f64::from(VIEW_W), y.clamp(0.0, 1.0) * f64::from(VIEW_H)).await
                        }
                        Ok(ViewerMsg::Type { text }) => b.type_text(None, &text, false).await.map(|_| ()),
                        Ok(ViewerMsg::Key { key }) => b.key(&key).await,
                        Ok(ViewerMsg::Scroll { dy }) => b.scroll(dy.clamp(-3000.0, 3000.0)).await,
                        Ok(ViewerMsg::Back) => b.history(-1).await,
                        Ok(ViewerMsg::Forward) => b.history(1).await,
                        Ok(ViewerMsg::Reload) => b.history(0).await,
                        Err(_) => Ok(()),
                    };
                    if let Err(e) = res {
                        let msg = serde_json::json!({ "type": "error", "message": e.to_string() });
                        if socket.send(ws_json(msg)).await.is_err() { break; }
                    }
                    tick.reset_immediately();
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    b.remove_viewer().await;
}

async fn term_list(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.terms.list())
}

async fn term_create(
    State(st): State<AppState>,
    Json(req): Json<term::CreateTermRequest>,
) -> Response {
    match st.terms.create(req) {
        Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("could not start a terminal: {e}") })),
        )
            .into_response(),
    }
}

async fn term_kill(State(st): State<AppState>, Path(id): Path<Uuid>) -> StatusCode {
    if st.terms.kill(id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

#[derive(Deserialize)]
struct TermInput {
    data: String,
}

async fn term_input(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<TermInput>,
) -> StatusCode {
    if st.terms.write(id, req.data.as_bytes()) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

async fn term_ws(
    ws: WebSocketUpgrade,
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Response {
    if !st.terms.exists(id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let terms = Arc::clone(&st.terms);
    ws.on_upgrade(move |socket| terms.attach(id, socket))
}

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, st))
}

async fn handle_ws(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.engine.subscribe();

    let send_task = tokio::spawn(async move {
        // A client that fell too far behind has missed events for good. Closing the socket
        // makes it reconnect and load the current state instead of going quiet.
        while let Ok(evt) = rx.recv().await {
            if let Ok(json) = serde_json::to_string(&evt)
                && sender.send(Message::Text(json.into())).await.is_err()
            {
                return;
            }
        }
        let _ = sender.close().await;
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }
    send_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_protocol::{DriverKind, OxideEvent};

    const TEST_TOKEN: &str = "test-token-0123456789";

    fn test_home() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oxide-daemon-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp home");
        dir
    }

    // ===== Chat sync between a PC and the always-on server (peer link) =====

    struct Node {
        home: PathBuf,
        state: AppState,
        local: String,
        remote: String,
        remote_task: tokio::task::JoinHandle<()>,
        remote_addr: SocketAddr,
    }

    async fn serve_on(addr: &str, app: Router) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let l = tokio::net::TcpListener::bind(addr).await.expect("bind");
        let a = l.local_addr().expect("addr");
        (a, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
    }

    async fn spawn_node(role: oxide_protocol::MachineRole) -> Node {
        let home = test_home().join(".oxide");
        std::fs::create_dir_all(&home).expect("home");
        let hub = Arc::new(remote::RemoteHub::in_memory(&home));
        let auth = AuthConfig::new(TEST_TOKEN).with_devices(Arc::clone(&hub.devices));
        let engine = OxideEngine::new(OxideStore::open_in_memory().expect("store"), Some(home.clone())).expect("engine");
        engine.set_role(role);
        let state = AppState {
            engine,
            started_at: Instant::now(),
            auth: auth.clone(),
            ui_dir: None,
            terms: Arc::default(),
            remote: hub,
            peer: Arc::new(peer::PeerHub::default()),
        };
        let (l, _) = serve_on("127.0.0.1:0", build_router(state.clone())).await;
        let (r, remote_task) =
            serve_on("127.0.0.1:0", build_router(AppState { auth: auth.for_remote(), ..state.clone() })).await;
        Node { home, state, local: format!("http://{l}"), remote: format!("http://{r}"), remote_task, remote_addr: r }
    }

    async fn eventually<F, Fut>(secs: u64, mut f: F) -> bool
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let end = Instant::now() + std::time::Duration::from_secs(secs);
        while Instant::now() < end {
            if f().await {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }

    async fn peer_status(node: &Node) -> serde_json::Value {
        reqwest::Client::new().get(format!("{}/api/peer/status", node.local)).bearer_auth(TEST_TOKEN)
            .send().await.unwrap().json().await.unwrap()
    }

    /// A server and a PC, the PC linked to the server with a `peer` pairing.
    async fn spawn_pair() -> (Node, Node) {
        let server = spawn_node(oxide_protocol::MachineRole::Server).await;
        let pc = spawn_node(oxide_protocol::MachineRole::Pc).await;
        let c = reqwest::Client::new();
        let offer: serde_json::Value = c.post(format!("{}/api/devices/pair", server.local)).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "scope": "peer" })).send().await.unwrap().json().await.unwrap();
        let code = offer["code"].as_str().expect("code").to_string();
        let r = c.put(format!("{}/api/peer/link", pc.local)).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "url": server.remote, "code": code })).send().await.unwrap();
        assert!(r.status().is_success(), "link: {}", r.text().await.unwrap_or_default());
        assert!(eventually(5, || async { peer_status(&pc).await["connected"] == true }).await, "PC never connected");
        (server, pc)
    }

    async fn mock_chat(node: &Node, name: &str) -> oxide_protocol::Session {
        node.state.engine.create_session(oxide_protocol::CreateSessionRequest {
            name: Some(name.into()),
            repo_path: std::env::temp_dir().display().to_string(),
            driver: DriverKind::Mock,
            model: None,
            autonomy: None,
            isolate_worktree: Some(false),
        }).await.expect("create")
    }

    #[tokio::test]
    async fn peer_scope_reaches_only_peer_ws() {
        let (server, _pc) = spawn_pair().await;
        let devices = server.state.remote.devices.list();
        assert!(devices.iter().any(|d| d.scope == auth::Scope::Peer));
        let c = reqwest::Client::new();
        // A peer token works for the link but nothing else.
        let (_, peer_token) = server.state.remote.devices.add("Test PC", "oxide-pc", auth::Scope::Peer);
        let r = c.get(format!("{}/api/sessions", server.remote)).bearer_auth(&peer_token).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        // A phone (chat) token cannot open the link.
        let (_, chat_token) = server.state.remote.devices.add("Phone", "android", auth::Scope::Chat);
        let r = c.get(format!("{}/api/peer/ws?token={chat_token}", server.remote)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        // ...but may read whether the PC is online.
        let r = c.get(format!("{}/api/peer/status", server.remote)).bearer_auth(&chat_token).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn pc_chat_appears_on_server_and_back() {
        let (server, pc) = spawn_pair().await;
        let s = mock_chat(&pc, "made on pc").await;
        assert!(eventually(3, || async { server.state.engine.get_session(s.id).await.is_ok() }).await);
        let on_server = server.state.engine.get_session(s.id).await.unwrap();
        assert_eq!(on_server.home, Some(oxide_protocol::ChatHome::Pc));
        server.state.engine.toggle_pin(s.id).await.expect("pin on server");
        assert!(eventually(3, || async { pc.state.engine.get_session(s.id).await.map(|x| x.pinned).unwrap_or(false) }).await);
        let t = mock_chat(&server, "made on server").await;
        assert!(eventually(3, || async { pc.state.engine.get_session(t.id).await.is_ok() }).await);
        assert_eq!(pc.state.engine.get_session(t.id).await.unwrap().home, Some(oxide_protocol::ChatHome::Server));
    }

    #[tokio::test]
    async fn delete_propagates_both_ways() {
        let (server, pc) = spawn_pair().await;
        let a = mock_chat(&pc, "a").await;
        let b = mock_chat(&server, "b").await;
        assert!(eventually(3, || async {
            server.state.engine.get_session(a.id).await.is_ok() && pc.state.engine.get_session(b.id).await.is_ok()
        }).await);
        pc.state.engine.delete_session(a.id).await.unwrap();
        server.state.engine.delete_session(b.id).await.unwrap();
        assert!(eventually(3, || async {
            server.state.engine.get_session(a.id).await.is_err() && pc.state.engine.get_session(b.id).await.is_err()
        }).await);
    }

    #[tokio::test]
    async fn peer_reconnect_after_server_restart_converges() {
        let (server, pc) = spawn_pair().await;
        server.remote_task.abort();
        server.state.peer.disconnect();
        assert!(eventually(3, || async { peer_status(&pc).await["connected"] == false }).await);
        let a = mock_chat(&pc, "offline 1").await;
        let b = mock_chat(&pc, "offline 2").await;
        let _again = serve_on(&server.remote_addr.to_string(),
            build_router(AppState { auth: server.state.auth.for_remote(), ..server.state.clone() })).await;
        assert!(eventually(15, || async {
            server.state.engine.get_session(a.id).await.is_ok() && server.state.engine.get_session(b.id).await.is_ok()
        }).await, "server never caught up");
        let ids: Vec<Uuid> = server.state.engine.list_sessions().await.iter().map(|s| s.id).collect();
        assert_eq!(ids.iter().filter(|id| **id == a.id).count(), 1);
        assert_eq!(ids.len(), 2);
    }

    #[tokio::test]
    async fn peer_link_over_tls_with_pinned_fingerprint() {
        let server = spawn_node(oxide_protocol::MachineRole::Server).await;
        let pc = spawn_node(oxide_protocol::MachineRole::Pc).await;
        let remote_auth = server.state.auth.for_remote();
        let tls_addr = server.state.remote
            .serve_tls_for_test(&remote_auth, AppState { auth: remote_auth.clone(), ..server.state.clone() })
            .await.expect("tls");
        let fp = auth::sha256_hex(&std::fs::read(server.home.join("remote").join("cert.der")).expect("cert"));
        let c = reqwest::Client::new();
        let pair = |scope: &'static str| {
            let c = c.clone();
            let local = server.local.clone();
            async move {
                let offer: serde_json::Value = c.post(format!("{local}/api/devices/pair")).bearer_auth(TEST_TOKEN)
                    .json(&serde_json::json!({ "scope": scope })).send().await.unwrap().json().await.unwrap();
                offer["code"].as_str().expect("code").to_string()
            }
        };
        let url = format!("https://{tls_addr}");
        // A wrong pin is refused.
        let bad = c.put(format!("{}/api/peer/link", pc.local)).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "url": url, "code": pair("peer").await, "fingerprint": "00".repeat(32) }))
            .send().await.unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        // A phone code is refused with a clear message.
        let phone = c.put(format!("{}/api/peer/link", pc.local)).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "url": url, "code": pair("chat").await, "fingerprint": fp }))
            .send().await.unwrap();
        assert_eq!(phone.status(), StatusCode::BAD_REQUEST);
        assert!(phone.text().await.unwrap().contains("--scope peer"));
        // The right pin links and syncs.
        let ok = c.put(format!("{}/api/peer/link", pc.local)).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "url": url, "code": pair("peer").await, "fingerprint": fp }))
            .send().await.unwrap();
        assert!(ok.status().is_success(), "{}", ok.text().await.unwrap_or_default());
        assert!(eventually(5, || async { peer_status(&pc).await["connected"] == true }).await);
        let s = mock_chat(&pc, "over tls").await;
        assert!(eventually(3, || async { server.state.engine.get_session(s.id).await.is_ok() }).await);
    }

    async fn post(base: &str, path: &str, body: serde_json::Value) -> reqwest::Response {
        reqwest::Client::new().post(format!("{base}{path}")).bearer_auth(TEST_TOKEN).json(&body).send().await.unwrap()
    }

    fn replies(s: &oxide_protocol::Session) -> usize {
        s.timeline.iter().filter(|e| matches!(e, oxide_protocol::TimelineEntry::AssistantMessage { .. })).count()
    }

    /// Replies produced on `machine` (the `origin` stamp says where the turn ran).
    fn replies_on(s: &oxide_protocol::Session, machine: oxide_protocol::ChatHome) -> usize {
        s.timeline.iter().filter(|e| matches!(e, oxide_protocol::TimelineEntry::AssistantMessage { origin: Some(o), .. } if *o == machine)).count()
    }

    fn prompts_with(s: &oxide_protocol::Session, text: &str) -> usize {
        s.timeline.iter().filter(|e| matches!(e, oxide_protocol::TimelineEntry::UserPrompt { text: t, .. } if t == text)).count()
    }

    async fn synced_pc_chat(server: &Node, pc: &Node, name: &str) -> Uuid {
        let s = mock_chat(pc, name).await;
        assert!(eventually(3, || async { server.state.engine.get_session(s.id).await.is_ok() }).await);
        s.id
    }

    /// Cuts the link and keeps the PC out until `reopen` is called.
    async fn take_server_offline(server: &Node, pc: &Node) {
        server.remote_task.abort();
        server.state.peer.disconnect();
        assert!(eventually(3, || async { peer_status(pc).await["connected"] == false }).await);
    }

    async fn reopen(server: &Node) {
        let _ = serve_on(&server.remote_addr.to_string(),
            build_router(AppState { auth: server.state.auth.for_remote(), ..server.state.clone() })).await;
    }

    #[tokio::test]
    async fn prompt_to_pc_chat_from_server_runs_on_pc_and_streams_back() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "pc chat").await;
        let mut events = server.state.engine.subscribe();
        let relayed = tokio::spawn(async move {
            while let Ok(ev) = events.recv().await {
                if matches!(ev, OxideEvent::ThinkingDelta { session_id, .. } | OxideEvent::TimelineAppended { session_id, .. } if session_id == id) {
                    return true;
                }
            }
            false
        });
        let r = post(&server.local, &format!("/api/sessions/{id}/prompt"), serde_json::json!({ "text": "hello pc", "attachments": [] })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["status"], "forwarded");
        assert!(eventually(5, || async { replies_on(&pc.state.engine.get_session(id).await.unwrap(), oxide_protocol::ChatHome::Pc) == 1 }).await, "ran on the PC");
        assert!(eventually(3, || async { replies(&server.state.engine.get_session(id).await.unwrap()) == 1 }).await, "synced back");
        assert!(tokio::time::timeout(std::time::Duration::from_secs(3), relayed).await.unwrap().unwrap(), "live events relayed");
    }

    #[tokio::test]
    async fn forwarded_prompt_is_idempotent_by_client_msg_id() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "dedupe").await;
        let msg = serde_json::json!({ "client_msg_id": "m-1", "session_id": id, "text": "once" });
        post(&server.local, "/api/outbox", msg.clone()).await;
        post(&server.local, "/api/outbox", msg).await;
        assert!(eventually(5, || async { replies_on(&pc.state.engine.get_session(id).await.unwrap(), oxide_protocol::ChatHome::Pc) >= 1 }).await, "ran on the PC");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert_eq!(prompts_with(&pc.state.engine.get_session(id).await.unwrap(), "once"), 1);
    }

    #[tokio::test]
    async fn prompt_queued_while_pc_offline_runs_on_reconnect() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "queued").await;
        take_server_offline(&server, &pc).await;
        let r = post(&server.local, &format!("/api/sessions/{id}/prompt"), serde_json::json!({ "text": "later", "attachments": [] })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["status"], "queued");
        let st = peer_status(&server).await;
        assert_eq!(st["pc_online"], false);
        assert_eq!(st["queued"][id.to_string()], 1);
        reopen(&server).await;
        assert!(eventually(15, || async { replies_on(&pc.state.engine.get_session(id).await.unwrap(), oxide_protocol::ChatHome::Pc) == 1 }).await, "queue drained");
        assert!(eventually(3, || async { peer_status(&server).await["queued"].as_object().map(|m| m.is_empty()).unwrap_or(false) }).await);
    }

    #[tokio::test]
    async fn queued_prompts_dropped_when_chat_deleted() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "doomed").await;
        take_server_offline(&server, &pc).await;
        post(&server.local, &format!("/api/sessions/{id}/prompt"), serde_json::json!({ "text": "never", "attachments": [] })).await;
        assert_eq!(peer_status(&server).await["queued"][id.to_string()], 1);
        server.state.engine.delete_session(id).await.unwrap();
        assert!(peer_status(&server).await["queued"].as_object().unwrap().is_empty(), "badge clears at once");
        reopen(&server).await;
        assert!(eventually(15, || async { pc.state.engine.get_session(id).await.is_err() }).await, "deleted on the PC too");
        assert!(peer_status(&server).await["queued"].as_object().unwrap().is_empty());
    }

    #[tokio::test]
    async fn continue_on_server_while_pc_offline_runs_on_server() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "move me").await;
        take_server_offline(&server, &pc).await;
        post(&server.local, &format!("/api/sessions/{id}/prompt"), serde_json::json!({ "text": "waiting", "attachments": [] })).await;
        let server_chat = mock_chat(&server, "stays").await;
        let to_pc = post(&server.local, &format!("/api/sessions/{}/home", server_chat.id), serde_json::json!({ "to": "pc" })).await;
        assert_eq!(to_pc.status(), StatusCode::CONFLICT, "cannot hand a chat to an offline PC");
        let r = post(&server.local, &format!("/api/sessions/{id}/home"), serde_json::json!({ "to": "server" })).await;
        assert!(r.status().is_success());
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["home"], "server");
        assert!(eventually(5, || async { replies_on(&server.state.engine.get_session(id).await.unwrap(), oxide_protocol::ChatHome::Server) == 1 }).await, "queued prompt ran on the server");
        assert!(peer_status(&server).await["queued"].as_object().unwrap().is_empty());
    }

    #[tokio::test]
    async fn gate_on_pc_chat_resolved_from_server() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "gated").await;
        let rx = pc.state.engine
            .request_approval(id, oxide_protocol::GateKind::ShellCommand, "run ls".into(), "ls".into())
            .await.expect("gate");
        let gate_id = pc.state.engine.get_session(id).await.unwrap().timeline.iter().find_map(|e| match e {
            oxide_protocol::TimelineEntry::Gate { request } => Some(request.gate_id),
            _ => None,
        }).expect("gate entry");
        let r = post(&server.local, &format!("/api/gates/{gate_id}/resolve"), serde_json::json!({ "decision": "approve_once" })).await;
        assert!(r.status().is_success(), "{}", r.status());
        let decision = tokio::time::timeout(std::time::Duration::from_secs(3), rx).await.expect("in time").expect("decided");
        assert_eq!(decision, oxide_protocol::ApprovalDecision::ApproveOnce);
    }

    #[tokio::test]
    async fn stop_and_halt_are_forwarded() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "stop me").await;
        let before = pc.state.engine.get_session(id).await.unwrap().updated_at;
        let mut pc_events = pc.state.engine.subscribe();
        post(&server.local, &format!("/api/sessions/{id}/stop"), serde_json::json!({})).await;
        assert!(eventually(3, || async { pc.state.engine.get_session(id).await.unwrap().updated_at > before }).await, "stop reached the PC");
        post(&server.local, "/api/pc-control/halt", serde_json::json!({})).await;
        let halted = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while let Ok(ev) = pc_events.recv().await {
                if matches!(ev, OxideEvent::PcControlHalted { .. }) {
                    return true;
                }
            }
            false
        }).await.unwrap_or(false);
        assert!(halted, "HALT reached the PC");
    }

    #[tokio::test]
    async fn stop_and_halt_say_when_the_pc_is_out_of_reach() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "unreachable").await;
        take_server_offline(&server, &pc).await;
        let r = post(&server.local, &format!("/api/sessions/{id}/stop"), serde_json::json!({})).await;
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["error"], "PC is offline; the chat keeps running there");
        let r = post(&server.local, "/api/pc-control/halt", serde_json::json!({})).await;
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["pc_reached"], false);
    }

    #[tokio::test]
    async fn server_chat_prompt_from_pc_runs_on_server() {
        let (server, pc) = spawn_pair().await;
        let s = mock_chat(&server, "server chat").await;
        assert!(eventually(3, || async { pc.state.engine.get_session(s.id).await.is_ok() }).await);
        let r = post(&pc.local, &format!("/api/sessions/{}/prompt", s.id), serde_json::json!({ "text": "hi server", "attachments": [] })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert!(eventually(5, || async { replies_on(&server.state.engine.get_session(s.id).await.unwrap(), oxide_protocol::ChatHome::Server) == 1 }).await);
        assert!(eventually(3, || async { replies(&pc.state.engine.get_session(s.id).await.unwrap()) == 1 }).await);
    }

    #[tokio::test]
    async fn new_chat_in_home_folder_on_the_server() {
        let (server, _pc) = spawn_pair().await;
        let r = post(&server.local, "/api/sessions", serde_json::json!({
            "name": "server home", "repo_path": "", "driver": "mock", "model": null, "autonomy": null,
            "isolate_worktree": false, "run_on": "server"
        })).await;
        assert_eq!(r.status(), StatusCode::CREATED);
        let s: serde_json::Value = r.json().await.unwrap();
        assert_eq!(s["repo_path"], server.state.engine.work_root().display().to_string(), "the server's chats live in its work folder");
    }

    #[tokio::test]
    async fn chat_the_pc_asks_the_server_for_gets_a_server_folder_and_no_full_auto() {
        let (server, pc) = spawn_pair().await;
        let r = post(&pc.local, "/api/sessions", serde_json::json!({
            "name": "from pc", "repo_path": "", "driver": "mock", "model": null, "autonomy": "full_auto",
            "isolate_worktree": false, "run_on": "server"
        })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert!(eventually(5, || async {
            server.state.engine.list_sessions().await.iter().any(|s| s.name == "from pc")
        }).await);
        let s = server.state.engine.list_sessions().await.into_iter().find(|s| s.name == "from pc").unwrap();
        assert_eq!(s.repo_path, server.state.engine.work_root().display().to_string());
        assert_eq!(s.autonomy, oxide_protocol::AutonomyMode::AutoEdit, "the other machine can't start a full-auto chat");
    }

    #[tokio::test]
    async fn chat_the_pc_asks_for_outside_the_server_work_folder_is_refused() {
        let (server, pc) = spawn_pair().await;
        let r = post(&pc.local, "/api/sessions", serde_json::json!({
            "name": "escape", "repo_path": "/etc", "driver": "mock", "model": null, "autonomy": null,
            "isolate_worktree": false, "run_on": "server"
        })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!server.state.engine.list_sessions().await.iter().any(|s| s.name == "escape"));
    }

    #[tokio::test]
    async fn new_chat_on_pc_from_the_phone() {
        let (server, pc) = spawn_pair().await;
        let r = post(&server.local, "/api/sessions", serde_json::json!({
            "name": "from phone", "repo_path": "", "driver": "mock", "model": null, "autonomy": null,
            "isolate_worktree": false, "run_on": "pc"
        })).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert!(eventually(5, || async {
            pc.state.engine.list_sessions().await.iter().any(|s| s.name == "from phone" && s.home == Some(oxide_protocol::ChatHome::Pc))
        }).await);
        assert!(eventually(3, || async { server.state.engine.list_sessions().await.iter().any(|s| s.name == "from phone") }).await);
    }

    #[tokio::test]
    async fn history_rewrites_of_a_pc_chat_are_refused_on_the_server() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "rewrites").await;
        let calls = [
            (format!("/api/sessions/{id}/retry"), serde_json::json!({ "turn": 1 })),
            (format!("/api/sessions/{id}/compact"), serde_json::json!({})),
            (format!("/api/sessions/{id}/rewind/cp1"), serde_json::json!({})),
            (format!("/api/sessions/{id}/race"), serde_json::json!({ "text": "x", "drivers": ["mock"] })),
            (format!("/api/sessions/{id}/plan-run"), serde_json::json!({ "goal": "x", "worker_driver": "mock" })),
        ];
        for (path, body) in calls {
            let r = post(&server.local, &path, body).await;
            assert_eq!(r.status(), StatusCode::CONFLICT, "{path}");
            let v: serde_json::Value = r.json().await.unwrap();
            assert_eq!(v["error"], "This chat runs on the PC; continue it here first", "{path}");
        }
    }

    #[tokio::test]
    async fn remote_access_is_retried_until_it_starts() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = calls.clone();
        let started = until_ok(
            move || {
                let c = c.clone();
                async move { c.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2 }
            },
            std::iter::repeat_n(std::time::Duration::from_millis(1), 5),
        ).await;
        assert!(started);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3, "stops once it works");
        let never = until_ok(|| async { false }, std::iter::repeat_n(std::time::Duration::from_millis(1), 2)).await;
        assert!(!never, "gives up after the last delay");
    }

    // ===== Scheduled tasks over the link =====

    fn sched(name: &str, home: &str, repo: &str) -> oxide_protocol::ScheduledAgent {
        serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4(), "name": name, "schedule": "daily 09:00", "prompt": "do it",
            "repo_path": repo, "driver": "mock", "home": home, "tz": "America/Vancouver"
        }))
        .expect("task")
    }

    fn task_on(n: &Node, id: Uuid) -> Option<oxide_protocol::ScheduledAgent> {
        n.state.engine.list_schedules().into_iter().find(|s| s.id == id)
    }

    #[tokio::test]
    async fn task_made_on_the_pc_appears_on_the_server() {
        let (server, pc) = spawn_pair().await;
        let t = pc.state.engine.upsert_schedule(sched("nightly", "pc", "")).expect("save");
        assert!(eventually(5, || async { task_on(&server, t.id).is_some() }).await);
        assert_eq!(task_on(&server, t.id).unwrap().home, Some(oxide_protocol::ChatHome::Pc));
    }

    #[tokio::test]
    async fn task_edit_on_the_server_reaches_the_pc() {
        let (server, pc) = spawn_pair().await;
        let t = pc.state.engine.upsert_schedule(sched("nightly", "pc", "")).expect("save");
        assert!(eventually(5, || async { task_on(&server, t.id).is_some() }).await);
        let mut edit = task_on(&server, t.id).unwrap();
        edit.name = "renamed".into();
        server.state.engine.upsert_schedule(edit).expect("edit");
        assert!(eventually(5, || async { task_on(&pc, t.id).is_some_and(|x| x.name == "renamed") }).await);
    }

    #[tokio::test]
    async fn task_deleted_on_one_side_is_gone_on_both() {
        let (server, pc) = spawn_pair().await;
        let t = pc.state.engine.upsert_schedule(sched("nightly", "server", "")).expect("save");
        assert!(eventually(5, || async { task_on(&server, t.id).is_some() }).await);
        pc.state.engine.delete_schedule(t.id).expect("delete");
        assert!(eventually(5, || async { task_on(&server, t.id).is_none() }).await);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(task_on(&pc, t.id).is_none(), "not revived by the server's copy");
    }

    #[tokio::test]
    async fn pc_task_runs_on_the_pc_when_started_from_the_server() {
        let (server, pc) = spawn_pair().await;
        let dir = pc.home.join("proj");
        std::fs::create_dir_all(&dir).unwrap();
        let t = pc.state.engine.upsert_schedule(sched("pc job", "pc", &dir.display().to_string())).expect("save");
        assert!(eventually(5, || async { task_on(&server, t.id).is_some() }).await);
        assert!(peer::forward_run_schedule(&server.state, t.id));
        assert!(eventually(5, || async {
            pc.state.engine.list_sessions().await.iter().any(|s| s.name == "[SCHED] pc job" && pc.state.engine.is_local_home(s))
        }).await);
        assert!(eventually(5, || async { task_on(&server, t.id).is_some_and(|x| x.last_run_at.is_some()) }).await, "the run reaches the server");
    }

    #[tokio::test]
    async fn task_folder_from_the_link_outside_default_is_not_taken() {
        let (server, pc) = spawn_pair().await;
        let t = pc.state.engine.upsert_schedule(sched("escape", "server", "/etc")).expect("save");
        assert!(eventually(5, || async { task_on(&server, t.id).is_some() }).await);
        assert_eq!(task_on(&server, t.id).unwrap().repo_path, "", "the server picks its own folder");
    }

    async fn synced_task(server: &Node, pc: &Node, home: &str) -> oxide_protocol::ScheduledAgent {
        let dir = pc.home.join("proj");
        std::fs::create_dir_all(&dir).unwrap();
        let t = pc.state.engine.upsert_schedule(sched("job", home, &dir.display().to_string())).expect("save");
        assert!(eventually(5, || async { task_on(server, t.id).is_some() }).await);
        task_on(server, t.id).unwrap()
    }

    async fn error_of(r: reqwest::Response) -> (StatusCode, String) {
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        (status, v["error"].as_str().unwrap_or_default().to_string())
    }

    #[tokio::test]
    async fn run_now_on_the_server_starts_a_pc_task_on_the_pc() {
        let (server, pc) = spawn_pair().await;
        let t = synced_task(&server, &pc, "pc").await;
        let r = post(&server.local, &format!("/api/schedules/{}/run", t.id), serde_json::json!({})).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["status"], "forwarded");
        assert!(eventually(5, || async { pc.state.engine.list_sessions().await.iter().any(|s| s.name == "[SCHED] job") }).await);
    }

    #[tokio::test]
    async fn editing_a_pc_task_while_the_pc_is_offline_is_refused() {
        let (server, pc) = spawn_pair().await;
        let mut t = synced_task(&server, &pc, "pc").await;
        take_server_offline(&server, &pc).await;
        t.name = "renamed".into();
        let r = post(&server.local, "/api/schedules", serde_json::to_value(&t).unwrap()).await;
        assert_eq!(error_of(r).await, (StatusCode::CONFLICT, "PC is offline".to_string()));
        let r = reqwest::Client::new().delete(format!("{}/api/schedules/{}", server.local, t.id)).bearer_auth(TEST_TOKEN).send().await.unwrap();
        assert_eq!(error_of(r).await, (StatusCode::CONFLICT, "PC is offline".to_string()));
        let mut new_one = sched("new", "pc", "");
        new_one.tz = None;
        let r = post(&server.local, "/api/schedules", serde_json::to_value(&new_one).unwrap()).await;
        assert_eq!(error_of(r).await.0, StatusCode::CONFLICT, "nor a new task for the offline PC");
    }

    #[tokio::test]
    async fn moving_a_task_to_the_pc_while_it_is_offline_is_refused() {
        let (server, pc) = spawn_pair().await;
        let t = synced_task(&server, &pc, "server").await;
        take_server_offline(&server, &pc).await;
        let r = post(&server.local, &format!("/api/schedules/{}/home", t.id), serde_json::json!({ "to": "pc" })).await;
        assert_eq!(error_of(r).await, (StatusCode::CONFLICT, "PC is offline".to_string()));
    }

    #[tokio::test]
    async fn moving_a_task_reaches_the_other_machine() {
        let (server, pc) = spawn_pair().await;
        let t = synced_task(&server, &pc, "server").await;
        let r = post(&server.local, &format!("/api/schedules/{}/home", t.id), serde_json::json!({ "to": "pc" })).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert!(eventually(5, || async { task_on(&pc, t.id).is_some_and(|x| x.home == Some(oxide_protocol::ChatHome::Pc)) }).await);
    }

    #[tokio::test]
    async fn run_now_on_an_offline_pc_task_is_refused() {
        let (server, pc) = spawn_pair().await;
        let t = synced_task(&server, &pc, "pc").await;
        take_server_offline(&server, &pc).await;
        let r = post(&server.local, &format!("/api/schedules/{}/run", t.id), serde_json::json!({})).await;
        assert_eq!(error_of(r).await, (StatusCode::CONFLICT, "PC is offline".to_string()));
    }

    #[tokio::test]
    async fn new_task_without_a_server_runs_on_this_pc() {
        let node = spawn_node(oxide_protocol::MachineRole::Pc).await;
        let mut t = sched("solo", "pc", "");
        t.home = None;
        let r = post(&node.local, "/api/schedules", serde_json::to_value(&t).unwrap()).await;
        assert_eq!(r.status(), StatusCode::OK, "no server: nothing to be offline");
        let saved: oxide_protocol::ScheduledAgent = r.json().await.unwrap();
        assert_eq!(saved.home, Some(oxide_protocol::ChatHome::Pc));
    }

    #[tokio::test]
    async fn pc_is_quiet_while_linked() {
        let (server, pc) = spawn_pair().await;
        assert!(eventually(3, || async { peer_status(&pc).await["connected"] == true }).await);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!pc.state.remote.alerts_quiet(), "the server has no topic: the PC keeps alerting");
        take_server_offline(&server, &pc).await;
        server.state.remote.set_ntfy_topic_for_test("t");
        reopen(&server).await;
        assert!(eventually(5, || async { pc.state.remote.alerts_quiet() }).await, "the server alerts for the PC");
        assert!(!server.state.remote.alerts_quiet());
        take_server_offline(&server, &pc).await;
        assert!(eventually(3, || async { !pc.state.remote.alerts_quiet() }).await, "no server: the PC alerts itself");
    }

    #[tokio::test]
    async fn task_from_before_sync_can_be_edited_on_a_pc_without_a_server() {
        let node = spawn_node(oxide_protocol::MachineRole::Pc).await;
        let mut old = sched("old", "pc", "");
        old.home = None;
        old.tz = None;
        node.state.engine.kv_set("scheduled_agents", &serde_json::json!([old])).expect("seed");
        old.name = "renamed".into();
        let r = post(&node.local, "/api/schedules", serde_json::to_value(&old).unwrap()).await;
        assert_eq!(r.status(), StatusCode::OK, "no server: nothing is offline");
    }

    // ===== Review fixes: link robustness =====

    #[tokio::test]
    async fn chat_between_16_and_32_mib_syncs_without_dropping_the_link() {
        let (server, pc) = spawn_pair().await;
        let mut s = mock_chat(&pc, "huge import").await;
        let big = "x".repeat(20 * 1024 * 1024);
        s.timeline.push(oxide_protocol::TimelineEntry::UserPrompt {
            id: Uuid::new_v4(), turn: 1, text: big, attachments: vec![], created_at: chrono::Utc::now(), origin: None,
        });
        s.updated_at = chrono::Utc::now();
        pc.state.engine.apply_synced(s.clone()).await.expect("store big chat");
        assert!(eventually(20, || async {
            server.state.engine.get_session(s.id).await.is_ok_and(|x| !x.timeline.is_empty())
        }).await, "20 MB chat reached the server");
        assert_eq!(peer_status(&pc).await["connected"], true);
    }

    #[tokio::test]
    async fn pc_drops_a_silent_link_and_reconnects() {
        // A "server" that completes the WebSocket handshake and then never answers (a
        // half-open connection: the VPS rebooted without closing it).
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((tcp, _)) = listener.accept().await {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Ok(ws) = tokio_tungstenite::accept_async(tcp).await {
                    held.push(ws); // never read, never answer pings
                }
            }
        });
        let pc = spawn_node(oxide_protocol::MachineRole::Pc).await;
        pc.state.peer.set_heartbeat(std::time::Duration::from_millis(100), std::time::Duration::from_millis(500));
        pc.state.engine.kv_set("peer_link", &serde_json::json!({ "url": format!("http://{addr}") })).unwrap();
        pc.state.engine.secret_set("peer_token", "test-peer-token").unwrap();
        peer::spawn_client(pc.state.clone());
        assert!(eventually(6, || async { accepted.load(std::sync::atomic::Ordering::SeqCst) >= 2 }).await, "reconnected after silence");
        pc.state.peer.disconnect();
        pc.state.engine.secret_delete("peer_token");
    }

    #[tokio::test]
    async fn prompt_lost_on_a_dead_link_is_sent_again_after_reconnect() {
        let (server, pc) = spawn_pair().await;
        let id = synced_pc_chat(&server, &pc, "lost in transit").await;
        server.state.peer.drop_runs_for_test(true); // the frame goes into a dead socket
        let r = post(&server.local, &format!("/api/sessions/{id}/prompt"), serde_json::json!({ "text": "again", "attachments": [] })).await;
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["status"], "forwarded");
        server.state.peer.drop_runs_for_test(false);
        server.state.peer.disconnect(); // the link is noticed dead
        assert!(eventually(10, || async { replies_on(&pc.state.engine.get_session(id).await.unwrap(), oxide_protocol::ChatHome::Pc) == 1 }).await, "re-sent after reconnect");
        assert!(eventually(3, || async { server.state.engine.kv_get("peer_queue").and_then(|v| v.as_array().map(|a| a.len())).unwrap_or(0) == 0 }).await, "acknowledged and cleared");
    }

    #[tokio::test]
    async fn oversized_session_is_skipped_not_fatal() {
        let (server, pc) = spawn_pair().await;
        pc.state.peer.set_max_session_bytes(4_000);
        let big = mock_chat(&pc, &"x".repeat(5_000)).await;
        let small = mock_chat(&pc, "small").await;
        assert!(eventually(3, || async { server.state.engine.get_session(small.id).await.is_ok() }).await);
        assert!(server.state.engine.get_session(big.id).await.is_err());
        assert_eq!(peer_status(&pc).await["connected"], true);
    }

    async fn spawn_test_server() -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let store = OxideStore::open_in_memory().expect("in-memory store");
        let engine = OxideEngine::new(store, None).expect("engine");
        let app = build_router(AppState {
            engine,
            started_at: Instant::now(),
            auth: AuthConfig::new(TEST_TOKEN),
            ui_dir: None,
            terms: Arc::default(),
            remote: Arc::new(remote::RemoteHub::in_memory(&test_home())),
            peer: Arc::new(peer::PeerHub::default()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn api_rejects_missing_token_foreign_origin_and_foreign_host() {
        let (addr, server) = spawn_test_server().await;
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // No token at all -> 401, and the shell endpoint never runs.
        let r = client
            .post(format!("{base}/api/shell/run"))
            .json(&serde_json::json!({ "command": "echo pwned" }))
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Wrong token -> 401.
        let r = client
            .get(format!("{base}/api/health"))
            .bearer_auth("nope")
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Valid token but a foreign Origin (a web page) -> 403.
        let r = client
            .get(format!("{base}/api/health"))
            .bearer_auth(TEST_TOKEN)
            .header("Origin", "https://evil.example")
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::FORBIDDEN);

        // DNS-rebinding style Host header -> 403 even for the UI shell.
        let r = client
            .get(format!("{base}/"))
            .header("Host", "evil.example")
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::FORBIDDEN);

        // WebSocket upgrade without token -> 401.
        let r = client
            .get(format!("{base}/ws"))
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Same-origin request with a valid token works; no CORS header is ever emitted.
        let r = client
            .get(format!("{base}/api/health"))
            .bearer_auth(TEST_TOKEN)
            .header("Origin", format!("http://{addr}"))
            .send()
            .await
            .expect("req");
        assert_eq!(r.status(), StatusCode::OK);
        assert!(r.headers().get("access-control-allow-origin").is_none());

        server.abort();
    }

    #[tokio::test]
    async fn end_to_end_daemon_http_api_smoke_test() {
        let store = OxideStore::open_in_memory().expect("in-memory store");
        let engine = OxideEngine::new(store, None).expect("engine");
        let state = AppState {
            engine,
            started_at: Instant::now(),
            auth: AuthConfig::new(TEST_TOKEN),
            ui_dir: None,
            terms: Arc::default(),
            remote: Arc::new(remote::RemoteHub::in_memory(&test_home())),
            peer: Arc::new(peer::PeerHub::default()),
        };
        let app = build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut hdrs = reqwest::header::HeaderMap::new();
        hdrs.insert(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {TEST_TOKEN}").parse().expect("hdr"),
        );
        let client = reqwest::Client::builder()
            .default_headers(hdrs)
            .build()
            .expect("client");
        let base = format!("http://{addr}");

        // 1. Health
        let health: serde_json::Value = client
            .get(format!("{base}/api/health"))
            .send()
            .await
            .expect("health")
            .json()
            .await
            .expect("json");
        assert_eq!(health["name"], "oxide-daemon");

        // 2. Create session + send prompt with file attachment
        let created: oxide_protocol::Session = client
            .post(format!("{base}/api/sessions"))
            .json(&CreateSessionRequest {
                name: Some("e2e-test".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: None,
                isolate_worktree: Some(true),
            })
            .send()
            .await
            .expect("create")
            .json()
            .await
            .expect("sess json");

        let prompted: oxide_protocol::Session = client
            .post(format!("{base}/api/sessions/{}/prompt", created.id))
            .json(&SendPromptRequest {
                text: "Summarize workspace".into(),
                attachments: vec!["Cargo.toml".into()],
            })
            .send()
            .await
            .expect("prompt")
            .json()
            .await
            .expect("prompt json");
        assert_eq!(prompted.status, oxide_protocol::SessionStatus::ReadyToReview);

        // 3. Linked quotas PUT -> GET persistence
        let updated_quotas: Vec<oxide_protocol::QuotaSnapshot> = client
            .put(format!("{base}/api/quotas"))
            .json(&serde_json::json!([
                { "provider": "Claude Code", "five_hour_percent_remaining": 62.0, "weekly_percent_remaining": 81.0 }
            ]))
            .send()
            .await
            .expect("put quotas")
            .json()
            .await
            .expect("quotas json");
        let claude = updated_quotas
            .iter()
            .find(|q| q.provider == "Claude Code")
            .expect("claude quota");
        assert_eq!(claude.five_hour_percent_remaining, Some(62.0));
        assert_eq!(claude.weekly_percent_remaining, Some(81.0));

        // 4. Native FS list + git diff + shell run
        let fs_res: serde_json::Value = client
            .get(format!("{base}/api/fs/list?path=."))
            .send()
            .await
            .expect("fs list")
            .json()
            .await
            .expect("fs json");
        assert!(fs_res["entries"].is_array());
        assert!(!fs_res["dir"].as_str().unwrap_or("").starts_with(r"\\?\"));

        let shell_res: serde_json::Value = client
            .post(format!("{base}/api/shell/run"))
            .json(&serde_json::json!({ "cwd": ".", "command": "echo oxide-ok" }))
            .send()
            .await
            .expect("shell")
            .json()
            .await
            .expect("shell json");
        assert_eq!(shell_res["exit_code"], 0);
        assert!(shell_res["stdout"].as_str().unwrap_or("").contains("oxide-ok"));

        // 5. Delete session
        let del_status = client
            .delete(format!("{base}/api/sessions/{}", created.id))
            .send()
            .await
            .expect("delete")
            .status();
        assert_eq!(del_status, StatusCode::NO_CONTENT);

        server.abort();
    }

    #[tokio::test]
    async fn paired_device_gets_a_scoped_token_and_remote_refuses_the_owner_token() {
        let home = test_home();
        let hub = Arc::new(remote::RemoteHub::in_memory(&home));
        let auth = AuthConfig::new(TEST_TOKEN).with_devices(Arc::clone(&hub.devices));
        let store = OxideStore::open_in_memory().expect("in-memory store");
        let engine = OxideEngine::new(store, Some(home.clone())).expect("engine");
        hub.spawn_recorder(engine.subscribe());
        let state = AppState {
            engine,
            started_at: Instant::now(),
            auth: auth.clone(),
            ui_dir: None,
            terms: Arc::default(),
            remote: Arc::clone(&hub),
            peer: Arc::new(peer::PeerHub::default()),
        };
        let serve = |app: Router| async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = l.local_addr().expect("addr");
            tokio::spawn(async move { let _ = axum::serve(l, app).await; });
            format!("http://{addr}")
        };
        let local = serve(build_router(state.clone())).await;
        let state_for_tls = state.clone();
        let remote = serve(build_router(AppState { auth: auth.for_remote(), ..state })).await;
        let c = reqwest::Client::new();

        // Owner starts pairing; the device redeems the code without a token.
        let offer: serde_json::Value = c.post(format!("{local}/api/devices/pair")).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "scope": "chat" })).send().await.unwrap().json().await.unwrap();
        let code = offer["code"].as_str().expect("code").to_string();
        assert!(offer["qr_svg"].as_str().unwrap().contains("<svg"));
        let paired: serde_json::Value = c.post(format!("{remote}/api/pair"))
            .json(&serde_json::json!({ "code": code, "device_name": "Test phone", "platform": "android" }))
            .send().await.unwrap().json().await.unwrap();
        let token = paired["token"].as_str().expect("token").to_string();
        let again = c.post(format!("{remote}/api/pair")).json(&serde_json::json!({ "code": code })).send().await.unwrap();
        assert_eq!(again.status(), StatusCode::UNAUTHORIZED, "codes work once");

        // Chat scope: chats yes, terminal/devices no.
        let get = |base: &str, path: &str, t: &str| c.get(format!("{base}{path}")).bearer_auth(t.to_string()).send();
        assert_eq!(get(&remote, "/api/sessions", &token).await.unwrap().status(), StatusCode::OK);
        assert_eq!(get(&remote, "/api/term", &token).await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(get(&local, "/api/devices", &token).await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(get(&local, "/api/devices", TEST_TOKEN).await.unwrap().status(), StatusCode::OK);

        // The remote listener never takes the owner token and never serves the UI page.
        assert_eq!(get(&remote, "/api/sessions", TEST_TOKEN).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        // `/` sends a browser to the phone page instead, and nothing else outside `/phone/` is served.
        let no_redirect = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        for path in ["/", "/index.html"] {
            let r = no_redirect.get(format!("{remote}{path}")).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::TEMPORARY_REDIRECT, "{path}");
            assert_eq!(r.headers()[axum::http::header::LOCATION], "/phone/");
            assert!(!r.text().await.unwrap().contains(TEST_TOKEN), "{path} must not carry the owner token");
        }
        for path in ["/js/core.js", "/mcp/x", "/css/base.css"] {
            let r = no_redirect.get(format!("{remote}{path}")).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{path}");
        }

        // Outbox: the same message id is delivered once; the event shows up in the sync log.
        let session: serde_json::Value = c.post(format!("{local}/api/sessions")).bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({ "name": "Phone chat", "driver": "mock", "repo_path": std::env::temp_dir().display().to_string() }))
            .send().await.unwrap().json().await.unwrap();
        let sid = session["id"].as_str().expect("session id").to_string();
        let msg = serde_json::json!({ "client_msg_id": "m-1", "session_id": sid, "text": "hello from the phone" });
        let first: serde_json::Value = c.post(format!("{remote}/api/outbox")).bearer_auth(&token).json(&msg).send().await.unwrap().json().await.unwrap();
        assert_eq!(first["status"], "accepted");
        let second: serde_json::Value = c.post(format!("{remote}/api/outbox")).bearer_auth(&token).json(&msg).send().await.unwrap().json().await.unwrap();
        assert_eq!(second["status"], "duplicate");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let page: serde_json::Value = get(&remote, "/api/sync/events?since=0", &token).await.unwrap().json().await.unwrap();
        assert!(page["latest_seq"].as_u64().unwrap() >= 2, "{page}");
        assert!(page["events"].as_array().unwrap().iter().any(|e| e["event"]["event"] == "session_created"), "{page}");

        // The real remote listener speaks TLS with the pinned self-signed certificate.
        let tls_addr = hub.serve_tls_for_test(&auth, state_for_tls).await.expect("tls listener");
        let tls_client = reqwest::Client::builder().danger_accept_invalid_certs(true).build().unwrap();
        let r = tls_client.get(format!("https://{tls_addr}/api/sessions")).bearer_auth(&token).send().await.expect("https");
        assert_eq!(r.status(), StatusCode::OK);
        let plain = c.get(format!("http://{tls_addr}/api/sessions")).bearer_auth(&token).send().await;
        assert!(plain.map(|r| !r.status().is_success()).unwrap_or(true), "plain HTTP is not served");

        // Revoked devices are out immediately.
        let id = paired["device"]["id"].as_str().unwrap();
        c.delete(format!("{local}/api/devices/{id}")).bearer_auth(TEST_TOKEN).send().await.unwrap();
        assert_eq!(get(&remote, "/api/sessions", &token).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        let _ = std::fs::remove_dir_all(home);
    }

    #[tokio::test]
    async fn mcp_endpoint_handshake_tools_and_auth() {
        let home = test_home();
        let hub = Arc::new(remote::RemoteHub::in_memory(&home));
        let auth = AuthConfig::new(TEST_TOKEN).with_devices(Arc::clone(&hub.devices));
        let store = OxideStore::open_in_memory().expect("in-memory store");
        let engine = OxideEngine::new(store, Some(home.clone())).expect("engine");
        let session = engine
            .create_session(CreateSessionRequest {
                name: Some("mcp".into()),
                repo_path: std::env::temp_dir().display().to_string(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(oxide_protocol::AutonomyMode::FullAuto),
                isolate_worktree: Some(false),
            })
            .await
            .expect("session");
        let sid = session.id;
        let state = AppState {
            engine: Arc::clone(&engine),
            started_at: Instant::now(),
            auth: auth.clone(),
            ui_dir: None,
            terms: Arc::default(),
            remote: Arc::clone(&hub),
            peer: Arc::new(peer::PeerHub::default()),
        };
        let serve = |app: Router| async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = l.local_addr().expect("addr");
            tokio::spawn(async move { let _ = axum::serve(l, app).await; });
            format!("http://{addr}")
        };
        let local = serve(build_router(state.clone())).await;
        let remote_base = serve(build_router(AppState { auth: auth.for_remote(), ..state })).await;
        engine.set_mcp_endpoint(local.clone(), TEST_TOKEN);
        let token = engine.mcp_token_for(sid).expect("token");
        assert!(token.starts_with("oxm_"));
        let c = reqwest::Client::new();
        let url = format!("{local}/mcp/{sid}");
        let rpc = |body: serde_json::Value, t: String| c.post(&url).bearer_auth(t).json(&body).send();

        // Wrong token, the owner token, and another chat's token are all refused.
        let init = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } });
        assert_eq!(rpc(init.clone(), "oxm_nope".into()).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(rpc(init.clone(), TEST_TOKEN.into()).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        let other = engine.mcp_token_for(Uuid::new_v4()).unwrap();
        assert_eq!(rpc(init.clone(), other).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        // The remote listener never serves MCP, even with the right token.
        let r = c.post(format!("{remote_base}/mcp/{sid}")).bearer_auth(&token).json(&init).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);

        // Handshake.
        let r: serde_json::Value = rpc(init, token.clone()).await.unwrap().json().await.unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "oxide");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let n = rpc(serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), token.clone()).await.unwrap();
        assert_eq!(n.status(), StatusCode::ACCEPTED);

        // Tools: browser + terminal; pc_* only while PC control is on.
        let r: serde_json::Value = rpc(serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), token.clone())
            .await.unwrap().json().await.unwrap();
        let names: Vec<String> = r["result"]["tools"].as_array().unwrap().iter()
            .map(|t| t["name"].as_str().unwrap().to_string()).collect();
        for want in ["browser_open", "browser_read", "browser_click", "browser_type", "terminal_run", "terminal_read"] {
            assert!(names.iter().any(|n| n == want), "missing {want} in {names:?}");
        }
        assert!(!names.iter().any(|n| n.starts_with("pc_")), "pc tools listed while unarmed: {names:?}");
        assert!(r["result"]["tools"][0]["inputSchema"].is_object());

        // Calls outside a running turn are refused (as a tool error, not a crash).
        let call = serde_json::json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "terminal_read", "arguments": {} } });
        let r: serde_json::Value = rpc(call.clone(), token.clone()).await.unwrap().json().await.unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("turn"));

        // During a turn the call runs and lands in the turn's timeline stream.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        engine.mcp_begin_turn(sid, tx).await;
        let r: serde_json::Value = rpc(call, token.clone()).await.unwrap().json().await.unwrap();
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("no terminal"));
        let pc_call = serde_json::json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "pc_click", "arguments": { "x": 1, "y": 1 } } });
        let r: serde_json::Value = rpc(pc_call, token.clone()).await.unwrap().json().await.unwrap();
        assert_eq!(r["result"]["isError"], true, "pc tools refuse while unarmed");
        // terminal_run opens the chat's own terminal, returns its output and shows in the timeline.
        let run = serde_json::json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": { "name": "terminal_run", "arguments": { "command": "echo oxide-mcp-ok", "wait_seconds": 60 } } });
        let r: serde_json::Value = rpc(run, token.clone()).await.unwrap().json().await.unwrap();
        let text = r["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(text.contains("oxide-mcp-ok"), "terminal output: {text}");
        match rx.try_recv() {
            Ok(oxide_core::drivers::DriverStreamEvent::ToolCall { tool_name, ok, .. }) => {
                assert_eq!(tool_name, "oxide:terminal_run");
                assert!(ok);
            }
            other => panic!("expected a timeline tool call, got {other:?}"),
        }
        // Claude Code's permission question becomes an approval card. "Allow for this chat"
        // covers the next command too, but not an edit; picking a mode again takes it back.
        engine.set_autonomy(sid, oxide_protocol::AutonomyMode::Ask).await.expect("ask mode");
        let ask = |tool: &str, input: serde_json::Value| serde_json::json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "ask_permission", "arguments": { "tool_name": tool, "input": input, "tool_use_id": "t1" } } });
        let answer = |r: serde_json::Value| serde_json::from_str::<serde_json::Value>(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let open_gate = || async {
            for _ in 0..200 {
                let s = engine.get_session(sid).await.unwrap();
                if let Some(oxide_protocol::TimelineEntry::Gate { request }) = s.timeline.last()
                    && request.resolved.is_none()
                {
                    return request.clone();
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            panic!("no approval card");
        };
        let npm = ask("Bash", serde_json::json!({ "command": "npm test" }));
        let waiting = tokio::spawn(rpc(npm.clone(), token.clone()));
        let gate = open_gate().await;
        assert_eq!(gate.kind, oxide_protocol::GateKind::ShellCommand);
        engine.resolve_approval(gate.gate_id, oxide_protocol::ApprovalDecision::ApproveSession).await.unwrap();
        let a = answer(waiting.await.unwrap().unwrap().json().await.unwrap());
        assert_eq!((a["behavior"].as_str(), a["updatedInput"]["command"].as_str()), (Some("allow"), Some("npm test")));
        let again = answer(rpc(npm.clone(), token.clone()).await.unwrap().json().await.unwrap());
        assert_eq!(again["behavior"], "allow", "allowed for the whole chat");
        let waiting = tokio::spawn(rpc(ask("Write", serde_json::json!({ "file_path": "a.txt", "content": "x" })), token.clone()));
        let gate = open_gate().await;
        assert_eq!(gate.kind, oxide_protocol::GateKind::FileWrite);
        engine.resolve_approval(gate.gate_id, oxide_protocol::ApprovalDecision::Deny).await.unwrap();
        assert_eq!(answer(waiting.await.unwrap().unwrap().json().await.unwrap())["behavior"], "deny");
        engine.set_autonomy(sid, oxide_protocol::AutonomyMode::Ask).await.unwrap();
        let waiting = tokio::spawn(rpc(npm, token.clone()));
        let gate = open_gate().await;
        engine.resolve_approval(gate.gate_id, oxide_protocol::ApprovalDecision::Deny).await.unwrap();
        assert_eq!(answer(waiting.await.unwrap().unwrap().json().await.unwrap())["behavior"], "deny");

        engine.mcp_end_turn(sid).await;
        let unknown: serde_json::Value = rpc(serde_json::json!({ "jsonrpc": "2.0", "id": 5, "method": "nope" }), token)
            .await.unwrap().json().await.unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn serves_the_built_in_ui_with_a_strict_policy() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, Some(test_home())).expect("engine");
        let state = AppState {
            engine,
            started_at: Instant::now(),
            auth: AuthConfig::new(TEST_TOKEN),
            ui_dir: None,
            terms: Arc::default(),
            remote: Arc::new(remote::RemoteHub::in_memory(&test_home())),
            peer: Arc::new(peer::PeerHub::default()),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, build_router(state)).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        let idx = client.get(format!("{base}/")).send().await.expect("index");
        assert_eq!(idx.status(), StatusCode::OK);
        let policy = idx.headers()["content-security-policy"].to_str().expect("csp").to_string();
        assert!(policy.contains("script-src 'self';") && policy.contains("frame-ancestors 'none'"), "{policy}");
        let html = idx.text().await.expect("html");
        assert!(html.contains("<meta name=\"oxide-token\""));
        assert!(!html.contains("onclick=") && !html.contains("<script>"), "the policy would block inline scripts");

        for (path, kind) in [
            ("/app.css", "text/css"),
            ("/js/main.js", "text/javascript"),
            ("/vendor/mermaid/mermaid.min.js", "text/javascript"),
            ("/phone/", "text/html"),
        ] {
            let resp = client.get(format!("{base}{path}")).send().await.expect(path);
            assert_eq!(resp.status(), StatusCode::OK, "{path}");
            assert!(resp.headers()["content-type"].to_str().expect("type").starts_with(kind), "{path}");
        }
        // The page without its token, files outside the UI and unknown names are not served.
        for path in ["/js/nope.js", "/package.json", "/js/%2e%2e/package.json"] {
            let status = client.get(format!("{base}{path}")).send().await.expect(path).status();
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }

        server.abort();
    }
}
