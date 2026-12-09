# Always-on Server with Chat Sync Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run OXIDE headless on a Linux server that is the home base for all chats: the PC syncs chats with it both ways, the phone pairs only with it, and prompts for PC chats are forwarded to the PC.

**Architecture:** A pure merge module in `oxide-core` reconciles two copies of a `Session` (entry union, history epochs, home-wins). The store emits change notifications; a peer link (one WebSocket opened by the PC to the server's `/api/peer/ws`) carries full session snapshots, tombstones, live events and forwarded commands. Each chat has a `home` (Server or Pc); only the home runs turns, everything else forwards or queues.

**Tech Stack:** Rust (axum 0.8, tokio, rusqlite, rustls 0.23, tokio-tungstenite 0.29), vanilla JS (`ui/phone/`, `ui/js/`), bash + systemd for the server.

**Spec:** `docs/superpowers/specs/2026-12-08-server-chat-sync-design.md`

## Global Constraints

- No OXIDE port reachable from the public internet; the peer link and phone use the existing Tailscale remote listener only.
- No secrets in URLs except the existing `/ws?token=` pattern; the peer token is stored in the PC keychain (`crate::secrets::Keychain`), never logged.
- A merge must never lose or duplicate a timeline entry.
- One PC, one server, one user. `ChatHome` has exactly two values: `Server`, `Pc`.
- Not synced: settings, API keys, MCP servers, provider logins, project memory, attachment files, workspaces.
- Never run `cargo fmt --all` (the repo is not rustfmt-clean); format only files you touch, or not at all.
- Tests must never touch the real `~/.oxide`: use `OxideStore::open_in_memory()`, `RemoteHub::in_memory(..)`, or a temp `OXIDE_HOME`.
- No Co-authored-by or "Generated with" lines in commits.
- Existing behaviour without a peer link must not change: a PC with no server configured works exactly as today.

## Review Focus

1. **Server restarts or the link drops mid-turn** → the PC reconnects with backoff, re-sends the manifest, nothing is duplicated. Test: `peer_reconnect_after_server_restart_converges` (Task 4).
2. **The same phone message delivered twice** (outbox retry while forwarding) → it runs once on the PC. Test: `forwarded_prompt_is_idempotent_by_client_msg_id` (Task 5).
3. **A PC chat is deleted while the server holds queued prompts for it** → the queue entries are dropped and the phone sees the chat disappear, with no error loop. Test: `queued_prompts_dropped_when_chat_deleted` (Task 5).
4. **Clock skew between PC and server** (last-writer-wins on metadata) → merge stays deterministic and never loses entries; metadata ties resolve to the home copy. Test: `merge_metadata_tie_prefers_home` (Task 2).
5. **A very large imported chat on first sync** → it syncs in one frame up to the WebSocket limit; a chat that is too large is skipped with a warning instead of killing the link. Test: `oversized_session_is_skipped_not_fatal` (Task 4).

---

### Task 1: Headless Linux build, server role and `ox` admin commands

**Files:**
- Modify: `crates/oxide-core/Cargo.toml`, `crates/oxide-core/src/pc.rs`
- Modify: `crates/oxide-daemon/Cargo.toml`, `crates/oxide-daemon/src/lib.rs:743-760` (`fs_pick_folder`, `fs_pick_file`), `crates/oxide-daemon/src/main.rs`, `crates/oxide-daemon/src/remote.rs:635` (host name)
- Modify: `crates/oxide-core/src/engine.rs` (role)
- Modify: `crates/oxide-cli/src/main.rs`

**Interfaces:**
- Produces: cargo feature `desktop` (default on) in `oxide-core` and `oxide-daemon`; `oxide_protocol::MachineRole { Pc, Server }` (serde `snake_case`, default `Pc`); `OxideEngine::set_role(&self, role: MachineRole)` and `OxideEngine::role(&self) -> MachineRole`; env `OXIDE_ROLE=server` read in `oxide-daemon/src/main.rs`; `ox pair --scope chat|peer`, `ox remote off|lan|tailscale`, `ox devices` subcommands.

- [ ] **Step 1:** In `oxide-core/Cargo.toml` make `enigo` and `xcap` optional and add `[features] default = ["desktop"]`, `desktop = ["dep:enigo", "dep:xcap"]`. In `oxide-daemon/Cargo.toml` make `rfd` optional, `default = ["desktop"]`, `desktop = ["dep:rfd", "oxide-core/desktop"]`; depend on `oxide-core` with `default-features = false`.
- [ ] **Step 2:** In `pc.rs`, put every `enigo`/`xcap` use behind `#[cfg(feature = "desktop")]`; without it, every input/screen function returns `PcError` with message `"PC control is not available on the server"`. File-picker handlers without `desktop` return `400` with `"File dialogs are not available on the server"`.
- [ ] **Step 3: Verify the headless build compiles.** Run: `cargo check -p oxide-daemon --no-default-features` → finishes without errors. Run: `cargo test -p oxide-core -p oxide-daemon` → all pass (desktop build unchanged).
- [ ] **Step 4:** Add `MachineRole` to `oxide-protocol`, `role: std::sync::RwLock<MachineRole>` to `OxideEngine` with `set_role`/`role`; `main.rs` sets `Server` when `OXIDE_ROLE` equals `server` (case-insensitive). `remote.rs:635` falls back to `HOSTNAME`, then `/etc/hostname`, then `"oxide"` when `COMPUTERNAME` is unset.
- [ ] **Step 5:** Add the `ox` subcommands, each a thin call with the owner token: `pair` → `POST /api/devices/pair {scope}`, prints code, pairing URL and fingerprint; `remote <mode>` → `PUT /api/remote` keeping the other `RemoteConfig` fields from `GET /api/remote`; `devices` → `GET /api/devices` as a table. `Scope` gains a `peer` value in Task 4; until then `--scope peer` is rejected by the daemon.
- [ ] **Step 6: Verify.** `cargo test --workspace` passes; `cargo clippy --workspace --lib --bins -- -D warnings` clean; `cargo clippy -p oxide-daemon --no-default-features --lib --bins -- -D warnings` clean.
- [ ] **Step 7: Commit** `feat(server): headless build without desktop deps, server role, ox pair/remote/devices`.

---

### Task 2: Protocol fields and the pure merge module

**Files:**
- Modify: `crates/oxide-protocol/src/lib.rs` (Session, new types)
- Create: `crates/oxide-core/src/sync.rs` (merge + digest), register in `crates/oxide-core/src/lib.rs`

**Interfaces:**
- Produces (protocol):
  - `enum ChatHome { Server, Pc }` (serde `snake_case`).
  - `struct HistoryEpoch { id: Uuid, at: DateTime<Utc> }`.
  - `struct ChatLocation { repo_path: String, worktree_path: Option<String>, branch: String, cli_session_id: Option<String> }`.
  - `Session` new fields, all `#[serde(default)]`: `home: Option<ChatHome>` (None = "this machine", resolved at load by role), `history_epoch: Option<HistoryEpoch>`, `parked_location: Option<ChatLocation>` (the non-home machine's location; the existing `repo_path`/`worktree_path`/`branch`/`cli_session_id` always describe the home machine).
  - `TimelineEntry::UserPrompt` and `TimelineEntry::AssistantMessage` gain `#[serde(default, skip_serializing_if = "Option::is_none")] origin: Option<ChatHome>` (which machine produced the turn; set in Task 3). UIs draw a "continued on SERVER/PC" divider where `origin` changes between consecutive prompts.
- Produces (core): `pub fn entry_key(e: &TimelineEntry) -> Uuid` (id, or `request.gate_id` for `Gate`); `pub fn merge_sessions(local: &Session, remote: &Session, local_is_home: bool) -> MergeOutcome`; `pub struct MergeOutcome { pub session: Session, pub changed: bool, pub foreign_entries: bool }` (`changed` = result differs from `local`; `foreign_entries` = the result contains entries `local` did not have); `pub fn session_digest(s: &Session) -> [u8; 32]` (sha256 over entry keys in order, each gate's `resolved`, name, pinned, archived, group, driver, model, autonomy, home, epoch id, `updated_at`).

Merge rules (from the spec; implement exactly):
1. Higher epoch wins the timeline: compare `history_epoch.at` (None < Some), ties by `id`. The loser's entries whose `created_at` > the winner's `epoch.at` and whose key is absent are appended. Same epoch → union by key.
2. Same key, different content: a `Gate` with `resolved: Some(_)` beats `None`; otherwise the copy from the session's home machine wins (the home machine's copy is whichever side has `home` equal to its own location — callers pass `local_is_home`).
3. Order by `created_at`, ties by key. Renumber `turn` on `UserPrompt`/`AssistantMessage`: each `UserPrompt` starts turn n+1; an `AssistantMessage` takes the turn of the latest preceding `UserPrompt`.
4. Metadata (name, pinned, archived, group, driver, model, autonomy, home, `parked_location`, location fields): from the side with the newer `updated_at`; tie → home copy.
5. `usage`, `tasks`, `thinking_text`, `status`: from the home copy.
6. `updated_at` = max of both.

- [ ] **Step 1: Write the failing tests** in `sync.rs` `#[cfg(test)]`, building sessions with a helper `fn sess(entries: Vec<TimelineEntry>) -> Session`:
  - `union_by_key_no_duplicates`: local [a,b], remote [b,c] → keys [a,b,c], `foreign_entries == true`.
  - `merge_is_idempotent`: `merge(x, x).changed == false`.
  - `resolved_gate_beats_unresolved`: same `gate_id`, remote resolved `ApproveOnce` → result resolved `ApproveOnce` regardless of side.
  - `home_copy_wins_conflicting_entry`: same id, different text; `local_is_home = true` → local text.
  - `newer_epoch_replaces_timeline`: local epoch at t1 with [a,b,c]; remote epoch at t2>t1 with [a]; → [a].
  - `entries_after_rewrite_are_kept`: same as above plus local entry d created after t2 → [a,d].
  - `turns_renumbered_after_merge`: interleaved prompts from two sides → turns 1,1,2,2.
  - `merge_metadata_tie_prefers_home`: equal `updated_at`, different names → home name.
  - `digest_stable_and_sensitive`: digest(x)==digest(x.clone()); changing a gate's `resolved` changes it.
- [ ] **Step 2:** Run `cargo test -p oxide-core sync::` → fails to compile (module missing).
- [ ] **Step 3:** Add the protocol types and implement `sync.rs`.
- [ ] **Step 4:** Run `cargo test -p oxide-core sync::` → all pass; `cargo test --workspace` passes (old sessions deserialize with the new defaults).
- [ ] **Step 5: Commit** `feat(sync): session merge with history epochs and home-wins`.

---

### Task 3: Store change feed, tombstones, and engine sync operations

**Files:**
- Modify: `crates/oxide-core/src/storage.rs`
- Modify: `crates/oxide-core/src/engine.rs`

**Interfaces:**
- Consumes: Task 2 types and `merge_sessions`.
- Produces (store): `pub enum StoreChange { Saved(Uuid), Deleted(Uuid) }`; `OxideStore::subscribe_changes(&self) -> tokio::sync::broadcast::Receiver<StoreChange>` (fired by `save_session` and `delete_session`); table `session_tombstones(id TEXT PRIMARY KEY, deleted_at TEXT NOT NULL)`; `OxideStore::add_tombstone(id, at)`, `OxideStore::tombstones(&self) -> OxideResult<Vec<(Uuid, DateTime<Utc>)>>`. `delete_session` records a tombstone.
- Produces (engine):
  - `OxideEngine::store_changes(&self) -> broadcast::Receiver<StoreChange>`.
  - `async fn apply_synced(&self, remote: Session) -> OxideResult<Option<Session>>`: ignores it if a tombstone for the id exists with `deleted_at >= remote.updated_at`; otherwise merges (`local_is_home` = local session's resolved home equals this machine's role), saves, emits `SessionUpdated`/`SessionCreated`; when `foreign_entries` and this machine is home, sets `cli_session_id = None`. Returns the merged session when `changed`.
  - `async fn apply_tombstone(&self, id: Uuid, deleted_at: DateTime<Utc>) -> OxideResult<()>`: deletes locally if the local `updated_at <= deleted_at`, records the tombstone, and emits the new `OxideEvent::SessionDeleted { session_id }`.
  - `async fn move_home(&self, id: Uuid, to: ChatHome) -> OxideResult<Session>`: swaps the active location fields with `parked_location`; moving to `Server` on a fresh chat creates `~/work/<slug(name)>-<first 8 of id>` (under `$HOME` of the daemon user) and uses it as `repo_path`; clears `cli_session_id`; bumps `updated_at`; saves; emits `SessionUpdated`.
  - `fn home_of(&self, s: &Session) -> ChatHome` (resolves `None` by role) and `fn is_local_home(&self, s: &Session) -> bool`.
  - `pub fn emit_external(&self, event: OxideEvent)` (rebroadcast relayed PC events on the server).
  - `send_prompt` sets `origin = Some(self.role_home())` on the `UserPrompt` and `AssistantMessage` it creates (`role_home`: `Server` for `MachineRole::Server`, else `Pc`).
  - History epoch bump (`history_epoch = Some(HistoryEpoch { id: new, at: now })`) in `retry_turn`, `rewind_with_files`, `rewind_checkpoint`, `compact_session`, and `import_parsed` when it replaces an existing session's timeline.
- New protocol event: `OxideEvent::SessionDeleted { session_id: Uuid }`; make `delete_session` emit it too.

- [ ] **Step 1: Write the failing tests** (engine tests module, in-memory store):
  - `store_emits_saved_and_deleted_changes`.
  - `delete_records_tombstone_and_blocks_older_resync`: delete, then `apply_synced` an older copy → `Ok(None)` and still absent.
  - `apply_synced_merges_and_clears_cli_session_on_foreign_entries`.
  - `move_home_swaps_locations_and_clears_cli_session`: PC chat with repo `C:\\x`, move to Server → `repo_path` under `work/`, `parked_location.repo_path == "C:\\x"`; move back → `repo_path == "C:\\x"`.
  - `compact_and_retry_bump_history_epoch`.
  - `send_prompt_sets_origin_by_role`: role `Server` → new `UserPrompt.origin == Some(ChatHome::Server)`.
- [ ] **Step 2:** Run `cargo test -p oxide-core` → new tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test --workspace` → all pass.
- [ ] **Step 5: Commit** `feat(sync): store change feed, tombstones, apply_synced, move_home, history epochs`.

---

### Task 4: Peer scope and the snapshot sync link

**Files:**
- Create: `crates/oxide-daemon/src/peer.rs` (frames, server endpoint, PC client)
- Modify: `crates/oxide-daemon/src/auth.rs` (Scope::Peer, path rules), `crates/oxide-daemon/src/lib.rs` (routes, AppState, startup), `crates/oxide-daemon/Cargo.toml` (tokio-tungstenite with rustls)

**Interfaces:**
- Consumes: Task 3 engine API.
- Produces:
  - `Scope::Peer`: may reach only `/api/peer/ws`; `Chat`/`Full` devices may not reach `/api/peer/*` except `GET /api/peer/status` (Chat and Full may read it).
  - `enum PeerFrame` (serde tag `"t"`, `snake_case`): `Hello { manifest: Vec<ManifestItem>, tombstones: Vec<(Uuid, DateTime<Utc>)> }`, `Session { session: Session }`, `Tombstone { id: Uuid, deleted_at: DateTime<Utc> }`, `Want { ids: Vec<Uuid> }`, plus the Task 5 frames. `struct ManifestItem { id: Uuid, digest: String /* hex */ }`.
  - Server: `GET /api/peer/ws` (WebSocket; token via `?token=` like `/ws`), accepts one PC at a time (a new connection replaces the old).
  - PC: `PeerLinkConfig { url: String, fingerprint: Option<String> }` in kv `peer_link`, token in keychain key `peer_token`; `peer::spawn_client(state: AppState)` started in `spawn_daemon` when the config exists; reconnect backoff 1s doubling to 30s.
  - Owner API on the PC: `PUT /api/peer/link { url, code }` (redeems the code at `{url}/api/pair` with `platform: "oxide-pc"`, stores config + token, starts the client), `DELETE /api/peer/link`, `GET /api/peer/status` → `{ role, configured, connected, last_sync_at, pc_online, queued: {session_id: count}, error }`.
  - TLS: `wss://` uses webpki roots (Tailscale cert); when `fingerprint` is set and the cert does not chain, accept only a leaf whose sha256 matches. `ws://` allowed (tests).
- Sync algorithm: on connect each side sends `Hello`; each side replies `Want` for ids whose digest differs or that it lacks, and applies the other's tombstones; requested sessions are sent as `Session` frames and applied with `apply_synced`. After the handshake, each side forwards `StoreChange::Saved` (debounced 300 ms per id, skipped when the digest equals the last digest sent to or received from the peer) and `StoreChange::Deleted` as `Tombstone`. Sessions whose JSON exceeds 32 MiB are skipped with a `tracing::warn!`.

- [ ] **Step 1: Write the failing integration tests** in `crates/oxide-daemon/src/lib.rs` tests, using a helper `spawn_pair() -> (server_base, pc_base, server_state, pc_state)` that starts two in-memory daemons (server role `Server`, PC role `Pc`), pairs the PC with `Scope::Peer` through `/api/devices/pair` + `PUT /api/peer/link` over `http://`:
  - `peer_scope_reaches_only_peer_ws`: peer token gets 403 on `/api/sessions`; chat token gets 403 on `/api/peer/ws`.
  - `pc_chat_appears_on_server_and_back`: create on PC → visible on server within 3 s; rename on server → visible on PC.
  - `delete_propagates_both_ways`.
  - `peer_reconnect_after_server_restart_converges`: drop server, create two chats on PC, restart server router on the same state → server has both, no duplicates.
  - `oversized_session_is_skipped_not_fatal`: a session above the limit is skipped, a normal one still syncs.
- [ ] **Step 2:** Run `cargo test -p oxide-daemon peer` → fail.
- [ ] **Step 3:** Implement `peer.rs`, routes and scope.
- [ ] **Step 4:** Run `cargo test --workspace` → pass; clippy (both feature sets) clean.
- [ ] **Step 5: Commit** `feat(peer): PC↔server chat sync over one WebSocket`.

---

### Task 5: Forwarding, the server queue and the live relay

**Files:**
- Modify: `crates/oxide-daemon/src/peer.rs`, `crates/oxide-daemon/src/lib.rs` (handlers `send_prompt`, `outbox_send`, `stop_session`, `resolve_gate`, `halt_pc_control`, `create_session`)
- Modify: `crates/oxide-protocol/src/lib.rs` (`OxideEvent::PeerStatus`), `crates/oxide-daemon/src/auth.rs` (phone may call the new home route)

**Interfaces:**
- Consumes: Task 4 link, Task 3 `move_home`, `is_local_home`, `emit_external`.
- Produces:
  - Frames: `Run { client_msg_id: String, session_id: Uuid, text: String, attachments: Vec<String> }`, `Stop { session_id }`, `ResolveGate { gate_id: Uuid, decision: ApprovalDecision }`, `HaltPc { reason: String }`, `Create { request: CreateSessionRequest, home: ChatHome, client_msg_id: String }`, `Live { event: OxideEvent }`, `Ack { client_msg_id: String, ok: bool, error: Option<String> }`.
  - Routing rule in every handler above: if the session's home is this machine → run locally as today; else if the peer is connected → send the frame and return `202 {status: "forwarded"}` (prompt) or the current session; else on the **server** → queue it (prompts only; persisted in kv `peer_queue`, keyed by `client_msg_id`) and return `202 {status: "queued"}`; else on the **PC** → `503 "Server unreachable"`.
  - The server flushes the queue in order after each `Hello`; drops entries whose chat was deleted.
  - Dedup: both sides keep the last 1,000 `client_msg_id`s (reuse `RemoteHub::outbox_first_time`); a repeated `Run` is acknowledged without running.
  - Live relay: the PC sends `Live` for `AssistantDelta`, `ThinkingDelta`, `TimelineAppended`, `TasksUpdated`, `ApprovalRequested`, `ApprovalResolved`, `PcControlHalted` of chats whose home is `Pc`; the server calls `emit_external`. `SessionCreated/Updated` still travel as snapshots.
  - `OxideEvent::PeerStatus { pc_online: bool, queued: HashMap<Uuid, u32> }` emitted by the server on connect, disconnect and queue changes; `GET /api/peer/status` returns the same.
  - `POST /api/sessions/{id}/home { to: "server" | "pc" }` → `move_home` on the home machine (forwarded if needed; moving to `pc` requires the PC online, else `409 "PC is offline"`). Moving to `server` while the PC is offline runs on the server directly; queued prompts for that chat then run on the server.
  - `POST /api/sessions` with `{ ..., run_on: "server" | "pc" }` (optional, default this machine) → `Create` frame when the target is the other machine.
- [ ] **Step 1: Write the failing tests** (reuse `spawn_pair`, `mock` driver):
  - `prompt_to_pc_chat_from_server_runs_on_pc_and_streams_back`: server sees the assistant entry and received at least one `AssistantDelta` on its `/ws`.
  - `forwarded_prompt_is_idempotent_by_client_msg_id`.
  - `prompt_queued_while_pc_offline_runs_on_reconnect`.
  - `queued_prompts_dropped_when_chat_deleted`.
  - `continue_on_server_while_pc_offline_runs_on_server`.
  - `gate_on_pc_chat_resolved_from_server`: PC engine `request_approval` on a PC chat → server `/api/gates/{id}/resolve` → PC gate resolved.
  - `stop_and_halt_are_forwarded`.
  - `server_chat_prompt_from_pc_runs_on_server`.
- [ ] **Step 2:** Run → fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test --workspace` → pass; clippy (both feature sets) clean.
- [ ] **Step 5: Commit** `feat(peer): forward prompts, gates, stop and HALT; server queue; live relay`.

---

### Task 6: Phone app

**Files:** Modify `ui/phone/app.js`, `ui/phone/app.css`, `ui/phone/index.html`.

**Interfaces:** Consumes `GET /api/peer/status`, `PeerStatus` and `SessionDeleted` WS events, `POST /api/sessions/{id}/home`, `run_on` on create, `202 queued/forwarded` responses.

- [ ] **Step 1:** Each chat row and the chat header show a pill `SERVER` or `PC`; a PC chat shows `WAITING FOR PC · n` when `queued[id] > 0`.
- [ ] **Step 2:** Header gets a second small dot labelled `PC` (green when `pc_online`); hidden when the paired daemon is not a server (`role != "server"`).
- [ ] **Step 3:** Chat view menu: **Continue on server** (PC chats) and **Continue on PC** (server chats, disabled while the PC is offline), calling the home route; show the API error text in the toast.
- [ ] **Step 3b:** In the timeline, draw a thin divider `CONTINUED ON SERVER` / `CONTINUED ON PC` before a `UserPrompt` whose `origin` differs from the previous prompt's `origin` (entries without `origin` never trigger it). Same rule in the desktop timeline (Task 7).
- [ ] **Step 4:** New-chat sheet: **Run on: SERVER / PC** segmented control (PC disabled while offline; default SERVER). Sending a prompt that returns `queued` shows the message with a `queued` note instead of an error.
- [ ] **Step 5: Verify in the browser:** run two sandbox daemons (`OXIDE_HOME` = scratchpad dirs, ports 4097 server role / 4098 PC role, linked with `ox pair --scope peer` + `PUT /api/peer/link`), pair the phone page with the server, and check: both chats listed with pills; prompt to a PC chat streams; stop the PC daemon → PC dot red, prompt shows queued; Continue on server → reply arrives; start PC daemon → queue drained. Screenshot as proof.
- [ ] **Step 6: Commit** `feat(phone): server/PC badges, PC status, continue on server/PC, run-on picker`.

---

### Task 7: Desktop app

**Files:** Modify `ui/js/core.js`, `ui/js/views.js`, `ui/js/panels.js`, `ui/styles.css`.

**Interfaces:** Consumes `PUT/DELETE /api/peer/link`, `GET /api/peer/status`, the home route, `PeerStatus`/`SessionDeleted` events.

- [ ] **Step 1:** Settings → 07 / DEVICES gets a **SYNC WITH SERVER** block: server URL + pairing code inputs, CONNECT / DISCONNECT, and a status line (`Connected · last sync 12:04`, `Not connected: <error>`).
- [ ] **Step 2:** Sidebar rows and the chat header show the same `SERVER`/`PC` pill when a server is configured; chat menu gets **Continue on server** / **Continue on PC**; removing a chat on `SessionDeleted` without a reload.
- [ ] **Step 3: Verify in the browser** against the Task 6 sandbox pair (desktop UI on the PC-role daemon): connect, see server chats, move a chat both ways. Screenshot.
- [ ] **Step 4: Commit** `feat(desktop): sync-with-server settings, home badges and moves`.

---

### Task 8: Server setup script, service and guide

**Files:**
- Create: `deploy/server/setup.sh`, `deploy/server/oxide.service`, `docs/SERVER.md`
- Modify: `README.md` (one bullet + link), `ROADMAP.md` (Chunk J entry)

**Interfaces:** Consumes the Task 1 build flags, `OXIDE_ROLE`, `ox pair`/`ox remote`.

- [ ] **Step 1:** `setup.sh` (bash, `set -euo pipefail`, idempotent, run as root on Ubuntu 24.04): apt update/upgrade; install Tailscale if missing and run `tailscale up --ssh --hostname oxide-server` if not logged in; ufw: `default deny incoming`, `allow in on tailscale0`, enable — **only after** checking `tailscale status` succeeds; create user `oxide`; install `build-essential pkg-config git curl` and rustup (as `oxide`); clone or `git pull` `https://github.com/glorjb/oxide` into `/home/oxide/oxide`; `cargo build --release -p oxide-daemon -p oxide-cli --no-default-features`; install Node.js 22 LTS and `@anthropic-ai/claude-code` + `@openai/codex` globally; install the unit; `systemctl enable --now oxide`; run `ox remote tailscale` as `oxide`; print next steps (log in to `claude` and `codex` as `oxide`, `ox pair --scope chat` for the phone, `ox pair --scope peer` for the PC).
- [ ] **Step 2:** `oxide.service`: `User=oxide`, `Environment=OXIDE_ROLE=server OXIDE_HOME=/home/oxide/.oxide OXIDE_UI_DIR=/home/oxide/oxide/ui`, `ExecStart=/home/oxide/oxide/target/release/oxide-daemon`, `Restart=on-failure`, `RestartSec=5`, `WantedBy=multi-user.target`.
- [ ] **Step 3:** `docs/SERVER.md`: Contabo order (Ubuntu 24.04, no add-ons) → first SSH → Tailscale → `setup.sh` → CLI logins → pair phone → connect PC (Settings → DEVICES → SYNC WITH SERVER) → updating (`git pull` + rebuild, or re-run `setup.sh`) → what does not work on the server.
- [ ] **Step 4: Verify:** `bash -n deploy/server/setup.sh` passes; `shellcheck` if available. The real run happens on the user's server with them; afterwards, from the PC, a port scan of the server's **public** IP (`Test-NetConnection <ip> -Port 4096` and the remote port) shows them closed, and the phone pairs through the Tailscale URL.
- [ ] **Step 5: Commit** `feat(server): setup script, systemd unit, SERVER.md`.

---

## Final check

- [ ] `cargo test --workspace` passes; `cargo clippy --workspace --lib --bins -- -D warnings` and `cargo clippy -p oxide-daemon --no-default-features --lib --bins -- -D warnings` are clean.
- [ ] Spec success criteria walked through on the sandbox pair (PC off / PC on / PC restarted mid-day).
- [ ] Push to `origin/main` only when the user asks.
