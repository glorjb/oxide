# OXIDE handoff — for Antigravity / Gemini

Written 2026-12-08 at commit `94eaae4`. Read this first, then `ROADMAP.md` (what is done and why) and `ARCHITECTURE.md` (the original design; parts are older than the roadmap). `docs/REMOTE.md` covers the phone protocol.

## What OXIDE is

A local, light Rust desktop app that drives several coding agents from one UI: subscription CLIs (Claude Code, Codex, Gemini CLI, OpenCode), API providers (Groq, OpenRouter, any OpenAI-compatible endpoint) and local GPU servers. The owner cares about low RAM: it is tao + wry (WebView2), **not** Electron. Don't add a JS framework or a bundler.

## Layout

| Crate / file | What lives there |
|---|---|
| `crates/oxide-protocol` | Shared serde types: `Session`, `TimelineEntry`, `DriverKind`, `AutonomyMode`, gates, events. snake_case on the wire. |
| `crates/oxide-core` | `engine.rs` (sessions, turns, gates, event bus), `drivers.rs` (CLI + API drivers, agent tool loop), `browser.rs` (headless Edge/Chrome over CDP), `pc.rs` (screen/mouse/keyboard, armed + failsafe), `import.rs` (chat import from 5 apps), `secrets.rs` (OS keychain), `worktree.rs` (git snapshots for rewind), `extensions.rs` (slash prompts), `mcp.rs` (MCP token derivation), `storage.rs` (SQLite). |
| `crates/oxide-daemon` | axum 0.8 server. `lib.rs` (routes + handlers + most tests), `auth.rs` (token guard, devices, scopes), `remote.rs` (TLS listener, pairing, sync log, outbox, ntfy), `term.rs` (ConPTY terminals over WebSocket), `mcp.rs` (the MCP server for CLI drivers). |
| `crates/oxide-desktop` | The `oxide` binary: window, tray, toasts; starts the daemon in-process on 127.0.0.1:4096. |
| `crates/oxide-cli` | `ox` companion CLI. |
| `ui/index.html` | The whole UI, one file (~3.3k lines, vanilla JS, vendored xterm.js). |

## Rules the owner set (keep them)

- **Never touch the real `~/.oxide`** in tests or experiments. Set `OXIDE_HOME` to a temp folder (and `OXIDE_PORT=4097` so it doesn't clash with a running OXIDE). Run test chats with `repo_path` in a temp folder too: every turn snapshots the work tree into `refs/oxide/checkpoints/...` of that repo.
- No secrets on a command line. Tokens go through environment variables (`OXIDE_MCP_TOKEN`, `OXIDE_TOKEN`).
- Security model, don't weaken it: per-launch owner token, loopback Host allow-list, Origin must match, no CORS. Remote listener = TLS, device tokens only (stored as SHA-256), never serves the UI or `/mcp`.
- `unsafe_code` is forbidden workspace-wide.
- Work chunk by chunk, test each, commit each. Commit messages end with a `Co-Authored-By:` line for the model that did the work.
- Update `ROADMAP.md` when something ships or a "Later" item gets done.

## Build, run, test (Windows, PowerShell)

```powershell
cargo test --workspace
```

```powershell
cargo clippy --workspace
```

```powershell
$env:OXIDE_HOME="$env:TEMP\oxide-sandbox"; $env:OXIDE_PORT="4097"; cargo run -p oxide-daemon
```

Then open http://localhost:4097. The API token is in `$env:OXIDE_HOME\daemon.token` (send `Authorization: Bearer <token>`).

Expected now: core 28 passed + 4 ignored (live hardware/browser), daemon 16, protocol 1. Clippy has 2 old non-test warnings (`sort_by_key` in drivers.rs/usage.rs, a redundant closure in daemon lib.rs); the many `unwrap`/`expect` warnings are in tests only.

Editing `ui/index.html`: after any change, extract the `<script>` and run `node --check` on it. A literal newline inside a JS string once broke the whole UI.

## Where things stand

Chunks 0–6 and the MCP server are done (see `ROADMAP.md`). Highlights relevant to you:

- **CLI drivers** run as subprocesses (`CliAgentDriver` in `drivers.rs`, `binary_and_args`). Claude and Codex get the prompt on stdin; **Gemini CLI and OpenCode get it as an argv argument** (`gemini -p <prompt>`, `opencode run <prompt>`). On Windows `.cmd` shims go through `cmd.exe /C`, so long or quote-heavy prompts in argv are fragile. Moving them to stdin is worth doing.
- **OXIDE MCP server** (`crates/oxide-daemon/src/mcp.rs`): `POST /mcp/{chat}`, JSON-RPC (`initialize`, `tools/list`, `tools/call`, `ping`). Token per chat = `oxide_core::mcp::session_token(owner_token, chat_id)`, `oxm_…`; `engine.mcp_access(chat)` gives url + token. Calls only work while the chat has a turn running (`engine.mcp_begin_turn` / `mcp_end_turn`, done by `send_prompt`). Acting tools ask at the Execution Gate via `engine.mcp_gate`; calls show in the timeline as `oxide:<tool>` via `engine.mcp_record`.
- Wired today for **Claude Code** (`claude_mcp_args`: `--mcp-config` JSON with `"Authorization": "Bearer ${OXIDE_MCP_TOKEN}"`, `--allowedTools mcp__oxide`) and **Codex** (`codex_mcp_args`: `-c mcp_servers.oxide.url=…`, `bearer_token_env_var`, `default_tools_approval_mode="approve"` because `codex exec` can't ask). Both verified live.

## Your next task: connect Gemini CLI and OpenCode to the OXIDE MCP server

Goal: a Gemini CLI turn (and an OpenCode turn) started from OXIDE can call `browser_open`; the gate asks; `oxide:browser_open` lands in the timeline; the model answers.

1. In `drivers.rs`, `binary_and_args` gets `mcp: Option<&McpAccess>`; add the Gemini and OpenCode branches (the `MCP_PROMPT_NOTE` append in `execute` is currently limited to Claude/Codex; widen it).
2. **Gemini CLI** (0.64 installed) reads MCP servers from `settings.json` (`mcpServers.<name>` with `httpUrl` + `headers`) and expands `$VAR` in settings. It has no inline-config flag that we know of. Options to check, in order of preference:
   - an env var that points Gemini at an extra/system settings file (e.g. `GEMINI_CLI_SYSTEM_SETTINGS_PATH`): write a per-turn settings file into `OXIDE_HOME` (not the user's repo, not `~/.gemini`), header `"Authorization": "Bearer $OXIDE_MCP_TOKEN"`;
   - otherwise a temp `GEMINI_CLI_HOME`-style override, if it exists in 0.64.
   Also make sure Gemini doesn't ask for its own confirmation in non-interactive mode (`trust: true` on the server entry, or `--allowed-mcp-server-names oxide` / `--yolo` scoped only if nothing else works). **Verify every name above against the installed version (`gemini --help`, its docs) before relying on it.** Never edit the user's own `~/.gemini/settings.json`.
3. **OpenCode** (v2.2.0): config can come from `OPENCODE_CONFIG` (file path) or `OPENCODE_CONFIG_CONTENT` (inline JSON) — verify. Remote MCP entry: `{"mcp": {"oxide": {"type": "remote", "url": "…", "headers": {"Authorization": "Bearer {env:OXIDE_MCP_TOKEN}"}}}}`. Same rule: per-turn file or env, never the user's config.
4. Tests: unit-test the generated settings/args (token must not appear in argv or in a file in the repo; it's fine in an env var). The handshake/listing/auth tests in `crates/oxide-daemon/src/lib.rs` (`mcp_endpoint_handshake_tools_and_auth`) already cover the server side.
5. Live check in a sandbox daemon (see above): create a chat with `driver: "gemini_cli"`, `autonomy: "ask"`, `repo_path` = a temp folder; prompt "Use the oxide MCP tool browser_open to open https://example.com, then tell me the page title"; approve the gate with `POST /api/gates/{gate_id}/resolve {"decision":"approve_once"}`; check the session timeline for `oxide:browser_open`.
6. Update `ROADMAP.md` (the "OXIDE MCP server" section's "Later" line) and commit.

## Known open items (not yours unless asked)

- Gemini CLI on this PC needs the owner to log in before any live Gemini test works. If it isn't logged in, stop and say so; don't try to log in for them.
- Groq has no API key set.
- Some mock "First Question" chats from early testing are in the owner's real DB; leave them, the owner decides.
- Tray icon and native toasts were never checked live (desktop app not launched during development); PC-control input was only unit-tested.
- Bigger ideas are listed at the end of `ROADMAP.md` (council/race, quota-aware router, real MCP client, streaming CLI JSON modes).
