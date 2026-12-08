# OXIDE

**OXIDE** is a lightweight, native Rust multi-agent desktop control center (`tao` + `wry` WebView2, vanilla HTML/CSS/JS — zero Electron, zero JS frameworks, zero bundler, `unsafe_code = "forbid"`).

<p align="center">
  <a href="docs/OXIDE-intro.mp4"><img src="docs/oxide-preview.webp" alt="OXIDE intro film: one window for every coding agent" width="960"></a>
</p>

<p align="center"><b><a href="docs/OXIDE-intro.mp4">▶ Watch the full intro film with sound (1080p, 42 s)</a></b></p>

---

## Highlights

- **Multi-Agent CLI Streaming & Native Resume:** Drive **Claude Code**, **Codex CLI**, **Antigravity CLI (`agy`)**, **Gemini CLI**, **OpenCode**, plus **Groq**, **OpenAI-compatible**, and **Local GPU** servers from one workspace — with live NDJSON streaming and native CLI session resume (`--resume`, `codex exec resume`, `--conversation`, `-r`, `--session`).
- **Quota-Aware `Auto` Router:** Picks the next connected driver with remaining 5h/weekly quota (configurable fallback order: Claude → Codex → Antigravity → Gemini → Groq) and automatically fails over mid-chat on rate/usage limits.
- **Race / Council Mode (`⚔ RACE` / `/race`):** Send one prompt to 2–4 drivers in parallel, compare answers side-by-side in Split View, pick a winner to continue the chat, or ask a judge driver to merge the answers.
- **Real Git Worktrees & Planner → Workers (`/plan`):** Sessions with worktree isolation get real `git worktree add` checkouts (`wt/*`), clean `MERGE`, and automatic cleanup. Planner → Workers decomposes a goal into subtasks, runs workers in parallel worktrees on a chosen driver, and merges back with a reviewable diff.
- **Universal Chat Importer & SQLite FTS5 Search:** Import chats read-only from Claude Code, Codex, Antigravity, Gemini CLI, and OpenCode, continue them on any driver, and search every native & imported chat instantaneously via SQLite FTS5.
- **Built-in Terminal, Agent Browser & Opt-in PC Control:**
  - Real ConPTY shell tabs (`TERM`) with xterm.js and scrollback replay.
  - Isolated headless Edge/Chrome agent browser (`WEB`) over CDP.
  - Opt-in PC Control with Execution Gate approvals, failsafe top-left corner halt, and **Window-Scoped Lock** (restrict agent clicks/keys to one chosen app).
- **MCP Server + Real MCP Client (stdio & HTTP):** Exposes OXIDE's browser, terminal, and PC tools to CLI drivers via loopback `/mcp/{chat}`, and connects external stdio/HTTP MCP servers to API drivers through the same Execution Gate.
- **Daily-Use QoL:** Per-hunk `STAGE` / `REVERT` in the `DIFF` tab, on-disk `↺ REWIND` git snapshots, scheduled cron-like agents with Windows toast notifications, crash recovery for interrupted chats, optional Start with Windows, Dark Swiss + 6 additional themes, Simple/Pro UI switch, and optional zero-idle-RAM local voice (`whisper.cpp` STT + `Piper` TTS).
- **Phone App over Tailscale:** scan the QR code with your phone camera to open the OXIDE web app (installable to the home screen): chats, live replies, approve or deny gates, HALT PC, and an offline queue. Tailscale mode uses a real HTTPS certificate, so there is no browser warning. Scoped, revocable device tokens (see [`docs/REMOTE.md`](docs/REMOTE.md)).
- **Always-On Server:** run OXIDE on a cheap Linux server so the phone always has somewhere to send a message; chats stay the same on the PC, the server and the phone, PC chats wait for the PC or continue on the server (see [`docs/SERVER.md`](docs/SERVER.md)).
- **Big & Chunky Mode:** Settings → GENERAL → UI SIZE (NORMAL / BIG / HUGE), on the desktop and the phone.

---

## Quick Start

```powershell
# Run the native desktop app (starts embedded daemon on 127.0.0.1:4096)
cargo run -p oxide-desktop

# Or run the daemon + CLI separately
cargo run -p oxide-daemon
cargo run -p oxide-cli -- --help

# Run the full test suite & clippy
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

---

## Architecture & Docs

- [`ARCHITECTURE.md`](ARCHITECTURE.md) — Crate layout, security model, and event bus
- [`ROADMAP.md`](ROADMAP.md) — Completed chunks and upcoming plans
- [`docs/REMOTE.md`](docs/REMOTE.md) — Remote access, pairing, sync, and outbox protocol
- [`docs/SERVER.md`](docs/SERVER.md) — Always-on server setup and PC ↔ server chat sync
