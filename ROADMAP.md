# Oxide roadmap

## ✅ 1.0 — One calm window
- New interface in `ui/`: plain ES modules, one layout instead of Simple and Pro, a side panel for changes, files, preview, terminal, browser and plan, Ctrl+K for everything, eight themes, three sizes. It is compiled into `oxide.exe`.
- Approvals work for Claude Code through `--permission-prompt-tool`; every agent is given its permission mode explicitly.
- Claude Code's limits are read with its own `/usage` command (2.1.341 or newer), which runs no model.
- No time limit on turns, readable agent errors, Stop ends the whole process tree, no console windows.
- MIT licence, per-user installer (WiX), portable zip, CI and a release workflow that makes a draft.
- The film in `docs/film/` is rendered from the real interface with made-up chats.

**Next**
- Sign the program, so Windows does not warn about it.
- Updates from inside the app.
- Split `engine.rs` (over 4,000 lines) into turns, approvals, comparing and planning.
- Approvals for Codex, Gemini CLI and OpenCode once they can ask without a terminal.
- macOS and Linux windows. The engine already runs on Linux.

The chunks below are the history before 1.0. Names such as Simple, Pro or `06 / GENERAL` in them belong to the old interface.


Work ships one chunk at a time, each as its own commit set with tests. Status: ✅ done · 🚧 in progress · ⏳ planned.

## ✅ Chunk 0 — Foundations
- Git repository + baseline commit.
- **Daemon security:** per-launch bearer token, loopback `Host` allow-list (DNS-rebinding), `Origin` must match, no CORS. Token injected into the UI; `ox` reads `~/.oxide/daemon.token`.

## ✅ Chunk 1 — UI polish, Simple/Pro mode, message actions, usage UI
- Global scrollbar fix (thin themed scrollbars, no horizontal bar on inspector tabs); strip Windows `\\?\` prefixes from paths.
- `[SIMPLE | PRO]` switch. Simple = 2-pane chat (hides inspector, HALT PC, MCP, worktree, /compact). Pro = full 3-pane with collapsible left/right rails.
- Under every message: `COPY`, `⑂ FORK` (new chat from that turn), `↻ RETRY` (re-run the user turn). Syntax-highlighted code blocks with per-block COPY. Long CLI errors collapse to a one-line summary.
- Per-turn driver/model badge stored on each turn (old replies keep their real driver after a switch).
- Usage popover: 5h + weekly bars (green → amber → red), live reset countdowns, per provider; sidebar search (`Ctrl+F`) and pinned (`★`) chats.
- Motion: animated tab indicator, panel collapse, message entry, typing shimmer; respects `prefers-reduced-motion`.
- Real usage data: Codex `rate_limits` from rollout logs (LIVE), Claude 5h blocks estimated from local JSONL (EST), Gemini daily reset at Pacific midnight, manual calibration (MAN) with staleness.
- Codex default model = the last model that actually answered (config.toml may name one the plan can't use).

## ✅ Chunk 2 — Universal chat importer + "Continue Anywhere"
- `oxide-core::import` reads, read-only: Claude Code (`~/.claude/projects/*/*.jsonl`), Codex (`~/.codex/sessions/**/rollout-*.jsonl[.zst]`, titles from `session_index.jsonl`), Antigravity (`conversation_summaries.db` search index: user/agent text per step), Gemini CLI (`~/.gemini/tmp/<project>/chats/*.json`), OpenCode (`opencode.db`). Harness noise (slash-command echoes, environment blocks, reviewer/subagent threads) is skipped; tool calls keep a one-line summary; messages over 20k chars are cut.
- Parsed per file in parallel and cached by mtime (DBs by db + WAL mtime): ~8 s first scan of ~220 chats in release, ~0.1 s after.
- Imported sessions carry `source {app, external_id, path, project_dir, source_mtime, entries}`. Re-import is idempotent and updates in place; turns added in OXIDE after the imported ones are kept.
- Session list ships imported timelines lazily (`timeline_lazy`), so hundreds of imported chats stay a ~200 KB list.
- Sidebar: group by RECENT / APP / PROJECT / CUSTOM (collapsible, remembered); `⌗` moves a chat to a custom group. Import dialog with per-app filters, folder grouping, NEW TURNS badges, RE-SYNC on the chat banner.
- Continue Anywhere: any driver continues an imported chat; drivers now send as much recent history as fits a character budget (12k CLI / 24k API) instead of a fixed 6/12 turns, with a note naming the source app.
- Later: native resume (`claude --resume <id>`, `codex resume`) when the chat continues on its own app's driver in its own folder.

## ✅ Chunk 3 — Real terminal + agent browser
- **Terminal:** `oxide-daemon::term` runs shells in a pseudo-terminal (ConPTY; PowerShell 7 when installed) streamed over `/api/term/{id}/ws`; 512 KB scrollback replays on reconnect. TERM tab uses vendored xterm.js with terminal tabs; shell code blocks get **▶ TERM** (pastes, never presses Enter).
- **Agent browser:** `oxide-core::browser` drives headless Edge/Chrome over CDP with its own profile (`~/.oxide/browser-profile`, no personal logins), DevTools bound to 127.0.0.1, only http(s) pages. API-driver agents get `browser_open` / `browser_read` / `browser_click` / `browser_type`; open, click and type go through the Execution Gate (`BrowserAction`) in ASK and AUTO-EDIT. WEB tab shows a live screencast you can click, scroll and type into; STOP kills the process.
- ✅ OXIDE MCP server (see below) gives CLI drivers the browser and terminal too.
- Later: pop-out/fullscreen web view.

## ✅ Chunk 4 — PC control (opt-in)
- `oxide-core::pc`: primary-screen capture (`xcap`, JPEG scaled to ≤1280 wide), window list, mouse/keyboard/scroll (`enigo`). Coordinates are screenshot pixels, mapped back to the screen (DPI-safe).
- Agent tools for API drivers, offered only while armed: `pc_screenshot` (image attached for vision models), `pc_windows` (text, any model), `pc_click`, `pc_type`, `pc_key`, `pc_scroll`. Input tools ask at the Execution Gate in ASK and AUTO-EDIT.
- Off by default and never remembered across restarts. Kill switches: `■ HALT PC` (pulses while armed), `POST /api/pc-control/halt`, and the failsafe corner (mouse to top-left disarms within 150 ms, also checked before each action). Input is serialized so agents never interleave keystrokes.
- Daemon: `GET /api/pc-control`, `GET /api/pc-control/screen`, `POST /api/pc-control/action` (the user's own remote view; same armed + failsafe rules, ready for the phone).
- Settings → PC CONTROL: on/off, the safety rules in plain words, live view of the screen (click-through while on).
- Later: window-scoped lock (agent may only touch one app).

## ✅ Chunk 5 — Remote access infrastructure (no site/APK yet)
- Protocol written down in `docs/REMOTE.md`.
- Paired devices: QR with addresses + TLS fingerprint + one-time code (10 chars, 5 min, single use, rate-limited) → per-device token stored as a SHA-256 hash, scoped `chat` or `full`, revocable in Settings → 07.
- Remote listener: OFF (default) / TAILSCALE (binds the 100.x address only) / LAN. HTTPS with a self-signed cert devices pin by fingerprint. Serves the API only, device tokens only; the owner token and the UI page never leave loopback. Mode changes apply live.
- Sync: `GET /api/sync/events?since=` (seq-numbered log of 2000 events, `boot_id` + `reset` for restarts); outbox `POST /api/outbox` delivers each `client_msg_id` once.
- Push before the app exists: ntfy topic for "needs approval" / "finished" / "error" / "PC control halted" (titles only).
- Later: OpenAPI/JSON schema export from `oxide-protocol`; FCM relay; Wake-on-LAN helper; E2E-encrypted mailbox relay.

## ✅ Chunk 6 — Quality-of-life extras (from your list)
- API keys live in the Windows Credential Manager (macOS Keychain), one namespace per OXIDE home; old keys in SQLite move there automatically. The API only ever returns them masked (`••••••••abcd`).
- Real on-disk rewind: after every agent turn the work tree (tracked + untracked, `.gitignore` honoured) is snapshotted to `refs/oxide/checkpoints/<chat>/<cp>` through a private index, so your staging area, HEAD and branches are never touched. `↺ REWIND` restores changed files, removes files created since, and saves the state before as an undo ref.
- Tray icon (show/hide, halt PC control, quit); closing the window keeps agents running in the tray. Chime (different for done / approval / error) and a Windows notification when OXIDE is in the background. Both toggle in Settings → 06.
- Slash commands: type `/` for built-ins (`/new`, `/compact`, `/export`, `/term`, `/web`, `/prompts`) and your own prompts from `~/.oxide/prompts/*.md`, `<project>/.oxide/prompts/*.md` and `~/.claude/commands/*.md` (`$ARGUMENTS` supported).
- Split view: `◫` on any chat opens it beside the current one, with its own composer, live streaming, ⇄ SWAP and STOP.
- Later: real worktree isolation (`git worktree add`); today the `wt/*` branch is only a label.

## ✅ OXIDE MCP server for CLI drivers
- The daemon serves MCP (streamable HTTP, JSON-RPC) at `POST /mcp/{chat}` on loopback only; the remote listener never serves it.
- Each chat gets its own token (`oxm_…`, derived from the per-launch owner token, so nothing is stored). It reaches the CLI through the `OXIDE_MCP_TOKEN` environment variable, never the command line. Calls are accepted only while that chat has a turn running.
- Claude Code gets it with `--mcp-config` (+ `--allowedTools mcp__oxide`), Codex with `-c mcp_servers.oxide.*` (`default_tools_approval_mode = "approve"`, because `codex exec` cannot ask), Gemini CLI with a per-turn `GEMINI_CLI_SYSTEM_SETTINGS_PATH` file (`$OXIDE_MCP_TOKEN`, `trust: true`, `--allowed-mcp-server-names oxide`, prompt via stdin), and OpenCode with `OPENCODE_CONFIG_CONTENT` (`{env:OXIDE_MCP_TOKEN}`, `--standalone --auto`, prompt via stdin). OXIDE's own Execution Gate asks the user, per the chat's autonomy mode, exactly as for API drivers.
- Tools: `browser_open/read/click/type` (the shared WEB-tab browser), `terminal_run` / `terminal_read` (the chat's own `agent …` terminal in the TERM tab, good for dev servers), and `pc_*` (listed only while PC control is on). Every call appears in the timeline as `oxide:<tool>`.
- Verified live: Claude Code 2.1 and Codex 0.164 both called `browser_open` through the gate; Gemini CLI and OpenCode MCP configs/stdin are unit-tested (Gemini CLI needs user login before live testing).
- Also added **Antigravity CLI (`agy`)** as a first-class subscription driver (`agy -p --output-format text`, prompt via stdin, default driver for imported Antigravity chats).
- Later: wire OXIDE's MCP server into Antigravity CLI (`agy --settings`) once verified.

## ✅ Chunk A — UI modularization
- Split monolithic `ui/index.html` into plain, framework-free files served by `oxide-daemon`: `ui/index.html` (markup), `ui/styles.css`, and `ui/js/{core,panels,views,effects}.js`.
- Verified with `node --check` on every JS file and daemon asset-serving integration test (`serves_split_ui_assets`).

## ✅ Chunk B — Live CLI JSON streaming, native resume & `agy` MCP
- Switched all 5 CLI drivers to NDJSON streaming modes (`claude --output-format stream-json --verbose --include-partial-messages`, `codex exec --json`, `agy --output-format stream-json`, `gemini -o stream-json`, `opencode run --format json`) with real-time `AssistantDelta`, `Thinking`, and `ToolCall` timeline streaming.
- Captured CLI session/thread/conversation IDs and wired native resume (`--resume`, `codex exec resume`, `--conversation`, `-r`, `--session`) for both ongoing chats and imported chats continuing on their own driver in their own folder (skipping redundant history resends).
- Wired OXIDE's MCP server into Antigravity CLI (`agy --settings` referencing `${OXIDE_MCP_TOKEN}` in env).

## ✅ Chunk C — Quota-aware `Auto` driver
- Added `DriverKind::Auto` (`AUTO (QUOTA-AWARE)`) with configurable `auto_fallback_order` (default: Claude → Codex → Antigravity → Gemini → Groq) in Settings → 00.
- Picks the first connected driver with remaining quota (`> 2%` on all known windows and within monthly USD budget) and automatically fails over mid-chat when a driver reports a usage/rate limit, logging the switch directly in the timeline (`auto_router`).

## ✅ Chunk D — Race / Council
- Added `POST /api/sessions/{id}/race` and `POST /api/sessions/{id}/race/resolve` to run one prompt across 2–4 chosen drivers in parallel (`JoinSet`), returning per-driver replies, latency, tokens, and cost.
- Reused `#split-pane` (available in both Simple and Pro modes via `⚔ RACE` or `/race`) to show the parallel answers side-by-side, pick a winner (`★ PICK WINNER`) to continue the chat, or invoke a chosen judge driver (`⚖ MERGE WITH JUDGE`) to synthesize a unified answer.

## ✅ Chunk E — Real git worktrees + Planner → Workers
- Real `git worktree add` isolation in `oxide-core::worktree` (`create_worktree`, `remove_worktree`, `diff_worktree`, `merge_worktree_branch`). Sessions with `isolate_worktree` in a git repo now get a real checkout under `<OXIDE_HOME>/worktrees/` on branch `wt/<slug>-<short>`, merge cleanly on `MERGE`, and clean up on delete.
- Added `POST /api/sessions/{id}/plan-run` (`OxideEngine::run_planner_workers`): planner decomposes a goal into 2–4 subtasks, each worker runs in parallel on a chosen driver in its own git worktree, changes merge back sequentially, and the combined diff opens for review in the `DIFF` tab (accessible from `TASKS` tab or `/plan`).

## ✅ Chunk F — Daily-use features
- **Full-text search (SQLite FTS5):** `sessions_fts` virtual table indexes all native and imported chats; `GET /api/sessions/search?q=...` powers live sidebar search with inline match snippets.
- **Per-hunk accept/reject:** `parse_diff_hunks` + `apply_hunk` (`POST /api/git/hunk`) let you stage (`✓ STAGE`) or revert (`✕ REVERT`) individual diff hunks right inside the `DIFF` tab.
- **Scheduled agents:** cron-like schedules (`every Nm`, `every Nh`, `daily HH:MM`, `M H * * *`) with a 60s daemon ticker, `GET/POST/DELETE /api/schedules`, manual `▶ RUN`, and Windows toast notifications on completion.
- **Crash recovery & Start with Windows:** interrupted `Thinking`/`Running` sessions are recovered cleanly on restart (`GET /api/recovery` + auto-reopen), plus an optional `HKCU\...\Run` toggle in Settings → `06 / GENERAL`.

## ✅ Chunk G — Real MCP client (stdio + HTTP) & PC window-scoped lock
- Implemented real JSON-RPC 2.0 MCP client in `oxide-core::mcp` supporting both **stdio** and **Streamable HTTP** transports (`initialize`, `tools/list`, `tools/call`). Enabled external MCP servers automatically expose their tools (`mcp__<server>__<tool>`) to API drivers through the same Execution Gate (`GateKind::McpTool`), plus `POST /api/mcps` and `POST /api/mcps/{id}/probe` in Settings → `04`.
- Added **window-scoped lock** to `oxide-core::pc` (`check_window_lock`, `GET /api/pc-control/windows`, `POST /api/pc-control/lock`): when locked to one app, pointer clicks outside that app's window bounds and keyboard input while another app is focused are refused (`PcError::WindowLocked`).

## ✅ Chunk H — Local optional voice (`whisper.cpp` STT + `Piper` TTS)
- Implemented `WhisperCppStt` (`SttProvider` for `VoiceBackendKind::LocalWhisper`) and `PiperTts` (`TtsProvider` for `VoiceBackendKind::LocalPiper`) in `oxide-core::voice` using on-demand subprocess execution with automatic temp-file cleanup so **0 MB RAM** is used when idle and no heavy ML crates are linked.
- Added `GET /api/voice/status`, `POST /api/voice/stt`, and `POST /api/voice/tts` in `oxide-daemon` plus `LOCAL_PIPER` option in Settings → `03 / VOICE`.

## ✅ Chunk I — Phone web app over Tailscale
- `ui/phone/`: installable web app (manifest, icons, offline shell) served by the remote listener at `/phone/`. Pair by scanning the QR code with the phone camera; chats, live streaming replies, approve/deny gates, new chats, STOP, HALT PC, and an offline outbox that sends once the PC is back. NORMAL / BIG / HUGE size.
- Tailscale mode gets a real `*.ts.net` certificate through `tailscale cert`, renewed daily and swapped in place; falls back to the self-signed one with a note explaining what to turn on.
- The QR code is now a link (`/phone/#pair=…`); the code stays in the URL fragment.
- Desktop: Settings → GENERAL → **UI SIZE** (NORMAL / BIG / HUGE) zooms the window through WebView2 and makes the UI chunkier.

## ✅ Chunk J — Always-on server and chat sync
- Headless build (`--no-default-features`, no screen/input crates) and `OXIDE_ROLE=server`.
- Peer link: the PC keeps one WebSocket to the server (`peer` device scope); chats merge entry by entry (newer history wins, the chat's home wins a conflict), deletions travel as tombstones.
- Each chat has a home (SERVER / PC). Prompts, approvals, STOP and HALT go to the home; live replies stream back. While the PC is off the server queues its prompts; **Continue on server / PC** moves a chat.
- Phone and desktop: SERVER / PC badges, PC status dot, WAITING FOR PC, run-on picker, SYNC WITH SERVER settings.
- `deploy/server/setup.sh` + `oxide.service` and [`docs/SERVER.md`](docs/SERVER.md).
- Scheduled tasks on the server: one list on both machines (newer edit wins, deletions kept), each task runs on its home (SERVER by default, or PC), time zone per task, **RUN NOW** forwarded to the home, **Move** between machines, a phone SCHEDULED TASKS screen. While linked only the server sends ntfy alerts.

---

## How the APK can work while the PC is off

The subscription CLIs (Claude Code, Codex, Gemini CLI) run **on the PC**, so "PC off" means those drivers are unavailable unless something else runs them. The design gives the phone four tiers, tried in order:

| Tier | When | How |
|---|---|---|
| **1. Direct** | PC online (LAN/Tailscale) | Phone talks to `oxide-daemon` with its paired-device token. Full feature set. |
| **2. Wake** | PC asleep/off but plugged in | Phone sends Wake-on-LAN through an always-on box on the home network (router with WoL, Raspberry Pi, or a Tailscale subnet router). PC boots, OXIDE autostarts, drains the queue, optionally sleeps again. |
| **3. Standalone** | PC unreachable | Phone runs chats itself against **API drivers** (Groq, OpenRouter, Anthropic/OpenAI API keys stored in Android Keystore). Same protocol types, local SQLite on the phone. |
| **4. Queue** | Work that needs the PC (CLI subscriptions, repo edits, PC control) | Phone writes the task to an **outbox**. Delivered on next contact; result pushed back as a notification. |

**Optional always-on runner:** a small Linux VPS or home server running headless `oxide-daemon` (Claude Code and Codex CLIs both run on Linux with subscription login). The phone pairs with it like a second PC; repos sync via git. This is the only way to use subscription CLIs with the PC truly off.

**Sync model:** sessions are an append-only event log (turn added, tool result, gate decision…) with per-device sequence numbers. Phone and PC exchange events since their last known sequence; conflicts are impossible for appends, and edits (rename, pin, group) are last-writer-wins by timestamp. This is why Chunk 5 adds the `/api/sync/events` endpoint before any client exists.

**Relay for queueing without exposing the PC:** a tiny mailbox service (e.g. a Cloudflare Worker + Durable Object, free tier) stores **end-to-end encrypted** blobs keyed by device. The relay can't read them; PC and phone hold the keys from QR pairing. Without a relay, the queue still works over Tailscale whenever both are online.

---

## More ideas worth considering

- Export a chat as a web page to share.
- Wake the PC from the phone.
- An encrypted mailbox for messages while the PC is off and there is no server.
