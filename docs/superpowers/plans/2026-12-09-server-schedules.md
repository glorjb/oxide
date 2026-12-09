# Scheduled Tasks on the Server Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Scheduled tasks get a home (Server or PC), sync between both machines, run only on their home, fire in the time zone they were written in, and can be managed from the phone.

**Architecture:** `ScheduledAgent` gains home, time zone, edit stamp, run state and a parked folder. The engine owns merging, moving, pinning and the due check. The peer link carries the whole list in one `Schedules` frame plus a `RunSchedule` frame. The daemon API applies the home/offline rules. The phone gets a Schedules screen and the desktop panel shows homes.

**Tech Stack:** Rust (tokio, axum, chrono, new `chrono-tz` and `iana-time-zone`), vanilla JS.

**Spec:** `docs/superpowers/specs/2026-12-09-server-schedules-design.md`

## Global Constraints

- Branch `feat/server-schedules`, cut from `feat/server-sync`. Never merge or push without the user's OK.
- No Co-authored-by / "Generated with" lines in commits.
- Lint denies `unwrap`/`expect` outside tests; check with `cargo clippy --workspace --lib --bins -- -D warnings` and again with `--no-default-features`.
- Never run `cargo fmt --all`. Edit files with `.superpowers/ed.py` or the Edit tool; all touched files are LF.
- Tests never touch the real `~/.oxide`: use in-memory stores and temp homes (`sync_engine`, `spawn_pair`).
- Old stored tasks (no new fields) must still load: every new field is `#[serde(default)]`.
- Phone CSP blocks inline styles: use CSS classes.

## Review Focus

1. A task edited on the phone while its PC run is in progress: it must not start twice, and the run's result must not be lost.
2. Two machines editing the same task while the link is down and both reconnect: newest edit wins on both, and they agree after one exchange.
3. A deleted task must not come back from the other machine's older copy.
4. `daily 09:00` with `tz = America/Vancouver` evaluated on a Europe/Berlin machine fires at 09:00 Vancouver, including across a DST change.
5. With ntfy set only on the server and the PC connected, a PC chat that finishes alerts once; with the link down, the PC alerts.

---

### Task 1: Task fields and time-zone-aware due check

**Files:**
- Modify: `crates/oxide-protocol/src/lib.rs` (`ScheduledAgent`, `OxideEvent`)
- Modify: `crates/oxide-core/src/engine.rs` (`is_schedule_due` ~2671)
- Modify: `Cargo.toml`, `crates/oxide-core/Cargo.toml` (add `chrono-tz = "0.10"`, `iana-time-zone = "0.1"`)

**Interfaces:**
- Produces on `ScheduledAgent` (all `#[serde(default)]`): `home: Option<ChatHome>`, `tz: Option<String>`, `updated_at: Option<DateTime<Utc>>`, `running: bool`, `parked_repo_path: Option<String>`, `deleted_at: Option<DateTime<Utc>>`.
- Produces `OxideEvent::SchedulesChanged` (unit variant, `schedules_changed` on the wire).
- Produces `pub fn is_schedule_due(schedule: &str, tz: Option<&str>, last_run: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool`. `None` or an unknown zone name = `chrono::Local` (today's behaviour).
- Produces `pub fn local_tz_name() -> Option<String>` (via `iana-time-zone`).

- [ ] **Step 1: Write the failing tests** in `engine.rs` tests:
  - `daily_time_uses_the_task_time_zone`: `now` = 2026-12-09T17:00:00Z; `is_schedule_due("daily 09:00", Some("America/Vancouver"), None, now)` is true; with `Some("Europe/Berlin")` false.
  - `daily_time_follows_dst`: `now` = 2026-07-09T16:00:00Z, `Some("America/Vancouver")` → true for `daily 09:00`.
  - `cron_uses_the_task_time_zone`: `"0 9 * * *"`, same `now` as the first test → true for Vancouver.
  - `old_task_without_new_fields_loads`: deserialize `{"id":<uuid>,"name":"a","schedule":"every 5m","prompt":"p","repo_path":"/x","driver":"mock"}` → `home == None`, `tz == None`, `running == false`.
- [ ] **Step 2:** Run `cargo test -p oxide-core --lib -- time_zone follows_dst old_task_without` → FAIL (compile: arity of `is_schedule_due`).
- [ ] **Step 3:** Implement: parse `tz` with `chrono_tz::Tz`, compute the local time in that zone, keep the same-minute guard in that zone. Update every caller of `is_schedule_due` to pass `s.tz.as_deref()`.
- [ ] **Step 4:** Run the same tests and the whole `oxide-core` lib suite → PASS.
- [ ] **Step 5:** Commit `feat(schedules): per-task time zone and home fields`.

### Task 2: Engine — homes, runs, moves, deletes, merge

**Files:**
- Modify: `crates/oxide-core/src/engine.rs` (schedules block ~323–435)

**Interfaces:**
- Consumes Task 1 fields.
- Produces:
  - `pub fn list_schedules(&self) -> Vec<ScheduledAgent>` — live tasks only (no `deleted_at`).
  - `pub fn schedules_for_sync(&self) -> Vec<ScheduledAgent>` — including tombstones.
  - `pub fn upsert_schedule(&self, sched: ScheduledAgent) -> OxideResult<ScheduledAgent>` — stamps `updated_at = now`; a new task without `home` gets `ChatHome::Server`; `tz` kept from the stored copy unless the task is new or `schedule` text changed (then the incoming `tz`, else `local_tz_name()`). Emits `SchedulesChanged`.
  - `pub fn delete_schedule(&self, id) -> OxideResult<()>` — sets `deleted_at` and `updated_at`, keeps the entry. Emits `SchedulesChanged`.
  - `pub fn pin_schedule_homes(&self)` — tasks without `home` get `role_home()`, tasks without `tz` get `local_tz_name()`; does not bump `updated_at`.
  - `pub fn move_schedule(&self, id, to: ChatHome) -> OxideResult<ScheduledAgent>` — `InvalidInput("this task is running; wait for it")` if `running`; swaps `repo_path` with `parked_repo_path` (empty when nothing parked); sets `home`, bumps `updated_at`.
  - `pub fn merge_schedules(&self, remote: Vec<ScheduledAgent>) -> bool` — per id, the copy with the newer `updated_at` wins (missing = oldest); on a win from the other machine, if `repo_path` differs from ours and fails `folder_ok(&str) -> bool` (passed in by the caller as a closure parameter: `merge_schedules(remote, folder_ok: impl Fn(&str) -> bool)`), keep ours and take the rest. Caps `full`-autonomy fields if any (none today). Returns true if anything changed; emits `SchedulesChanged` then.
  - `pub async fn run_scheduled_agent(...)`: stamps `last_run_at = now`, `running = true`, saves, then runs; at the end sets `running = false`, `last_summary`, bumps `updated_at`. A task with empty `repo_path` runs in `work_folder("sched-"+name, id)` on the server and `home_folder` on the PC (expose `pub fn default_chat_folder(&self) -> String` for this; PC = `USERPROFILE`/`HOME`).
  - `tick_schedules`: only tasks where `home == Some(role_home())`, enabled, not running, not deleted, and due.
  - On startup, clear `running` on tasks homed here (a crash left it set).

- [ ] **Step 1: Write the failing tests** (engine tests, `sync_engine`):
  - `new_task_defaults_to_the_server_and_stamps_zone`
  - `editing_without_new_timing_keeps_the_zone`
  - `pinning_old_tasks_gives_this_machine_and_zone`
  - `deleted_task_stays_deleted_after_older_copy_arrives`
  - `newer_copy_wins_both_ways` (two engines exchange lists, both end equal)
  - `move_parks_and_restores_the_folder`
  - `move_refused_while_running`
  - `tick_runs_only_tasks_homed_here` (server engine, PC-homed due task: no `[SCHED]` chat appears)
  - `run_stamps_start_and_clears_running` (mock driver)
  - `merge_keeps_local_folder_when_incoming_one_is_refused`
- [ ] **Step 2:** Run `cargo test -p oxide-core --lib -- task_ tick_runs run_stamps move_ merge_keeps newer_copy pinning_old deleted_task editing_without` → FAIL.
- [ ] **Step 3:** Implement the interfaces above.
- [ ] **Step 4:** Run those tests and the full `oxide-core` suite → PASS.
- [ ] **Step 5:** Commit `feat(schedules): homes, moves, tombstones and merge in the engine`.

### Task 3: Peer link carries tasks

**Files:**
- Modify: `crates/oxide-daemon/src/peer.rs`

**Interfaces:**
- Consumes Task 2.
- Produces frames `PeerFrame::Schedules { list: Vec<ScheduledAgent> }` and `PeerFrame::RunSchedule { id: Uuid }`.
- `run_link`: after `pin_homes`, call `pin_schedule_homes()`, send `Schedules { list: schedules_for_sync() }` after `Hello`; subscribe to engine events and send the list again on every `SchedulesChanged` that this side caused (skip the echo: do not resend immediately after a `merge_schedules` that changed nothing).
- On `Schedules`: `merge_schedules(list, |p| inside(p, &default_folder(&st.engine)))`.
- On `RunSchedule { id }`: if the task is homed here, spawn `run_scheduled_agent(id)`.
- `pub fn forward_run_schedule(st, id) -> bool` (send or false).

- [ ] **Step 1: Write the failing tests** in `lib.rs` tests (`spawn_pair`):
  - `task_made_on_the_pc_appears_on_the_server`
  - `task_edit_on_the_server_reaches_the_pc`
  - `task_deleted_on_one_side_is_gone_on_both`
  - `pc_task_runs_on_the_pc_when_started_from_the_server` (POST `/api/schedules/{id}/run` on server → `[SCHED]` chat created on PC, with origin PC)
  - `task_folder_from_the_link_outside_default_is_not_taken`
- [ ] **Step 2:** Run `cargo test -p oxide-daemon --lib -- task_` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run those and the full `oxide-daemon` suite → PASS.
- [ ] **Step 5:** Commit `feat(peer): sync scheduled tasks and forward run-now`.

### Task 4: API rules and phone access

**Files:**
- Modify: `crates/oxide-daemon/src/lib.rs` (schedule handlers ~1085, routes ~169)
- Modify: `crates/oxide-daemon/src/auth.rs` (`chat_allowed`)

**Interfaces:**
- `POST /api/schedules`: if the task (stored or incoming) is homed on the other machine and the link is down → 409 "<X> is offline". Otherwise `upsert_schedule`.
- `DELETE /api/schedules/{id}`: same 409 rule.
- `POST /api/schedules/{id}/run`: home here → run (spawned; respond 202 `{"status":"started"}`); else forward → 202 `{"status":"forwarded"}`; else 409.
- `POST /api/schedules/{id}/home` body `{ "to": "server"|"pc" }`: target offline → 409 "<X> is offline"; else `move_schedule` (any machine may do the move while linked; the list syncs).
- `chat_allowed` adds `/api/schedules`.

- [ ] **Step 1: Write the failing tests** (`spawn_pair` + `take_server_offline`):
  - `editing_a_pc_task_while_the_pc_is_offline_is_refused` (409, message `PC is offline`)
  - `moving_a_task_to_the_pc_while_it_is_offline_is_refused`
  - `run_now_on_an_offline_pc_task_is_refused`
  - `chat_scope_phone_can_list_schedules` (auth unit test beside the existing `chat_allowed` tests: `chat_allowed("/api/schedules")` and `"/api/schedules/x/run"` true)
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run those and the full daemon suite → PASS.
- [ ] **Step 5:** Commit `feat(api): schedule home rules, run-now forwarding, phone access`.

### Task 5: One alert per event

**Files:**
- Modify: `crates/oxide-daemon/src/remote.rs` (`spawn_recorder` ~475), `crates/oxide-daemon/src/peer.rs` (connect/disconnect)

**Interfaces:**
- `RemoteHub` gains `quiet: AtomicBool` and `pub fn set_alerts_quiet(&self, on: bool)`. `spawn_recorder` skips the ntfy send while quiet (still records).
- The PC sets quiet = true when its link to the server connects and false when it drops. The server never sets it.

- [ ] **Step 1: Write the failing test** in `remote.rs` tests: `quiet_hub_sends_no_alert` — a hub with an ntfy topic pointing at a local test HTTP listener; with `set_alerts_quiet(true)` a finished-chat event produces no request within 300 ms; with `false` it produces one. And in `lib.rs`: `pc_is_quiet_while_linked` (after `spawn_pair`, `pc.state.remote.alerts_quiet()` true; after `take_server_offline`, false).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run those and the full daemon suite → PASS.
- [ ] **Step 5:** Commit `fix(alerts): the PC stays quiet while the server is alerting`.

### Task 6: Phone Schedules screen

**Files:**
- Modify: `ui/phone/app.js`, `ui/phone/app.css`, `ui/phone/index.html`

**Interfaces:**
- Consumes the Task 4 API and `schedules_changed` WS event.
- A Schedules entry in the header menu opens a list: name, timing, home pill (`homePill`-style), enabled switch, last run (`ago`) and summary. Tap opens a sheet to edit name, timing, prompt, folder (blank = default folder), tool (driver list from `/api/models` or the existing new-chat sheet's list), runs on (Server/PC), enabled. Buttons: Save, Run now, Move to <other>, Delete (confirm).
- Save sends `tz: Intl.DateTimeFormat().resolvedOptions().timeZone`.
- Errors from the API go to `toast(e.message)`.
- `schedules_changed` refreshes the list when it is open.

- [ ] **Step 1:** Build it.
- [ ] **Step 2:** Verify with the preview tools on the `sync-server`/`sync-pc` sandbox pair (`.claude/launch.json` at the workspace root): create a Server task and a PC task from the phone page (`/phone/`), see both on the other daemon's `/api/schedules`, run now, move, delete; screenshot the list.
- [ ] **Step 3:** Commit `feat(phone): schedules screen`.

### Task 7: Desktop panel shows homes

**Files:**
- Modify: `ui/js/views.js` (~598–640, ~1326), `ui/js/core.js` (WS handling)

- [ ] **Step 1:** In the schedule form add "Runs on" (Server/PC, shown only when sync is on, default Server) and send `tz`. Each row shows the home pill, last run and a "Move to <other>" action (`POST /api/schedules/{id}/home`). Handle `schedules_changed` by reloading `state.schedules`. Show API errors with `toast`.
- [ ] **Step 2:** Verify in the preview on the sandbox pair: the desktop UI lists the phone-made tasks with the right pills; move works.
- [ ] **Step 3:** Commit `feat(desktop): schedule homes and moves`.

### Task 8: Docs

**Files:**
- Modify: `docs/SERVER.md`, `ROADMAP.md`

- [ ] **Step 1:** SERVER.md: "Scheduled tasks" (runs on, missed runs are skipped, time zone) and "Alerts" (set the ntfy topic on the server: `sudo -iu oxide` then OXIDE settings, or edit `~/.oxide/remote.json` `ntfy_topic` and restart). ROADMAP: mark done.
- [ ] **Step 2:** Run `cargo test --workspace` and both clippy configurations → all green.
- [ ] **Step 3:** Commit `docs: scheduled tasks and alerts on the server`.
