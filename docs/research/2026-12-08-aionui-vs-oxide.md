# AionUi vs OXIDE — research report

Date: 2026-12-08. Branch at time of writing: `feat/server-sync`.

## 1. What AionUi is

AionUi is a free, open-source (Apache-2.0) desktop "Cowork" app: one window that drives many AI coding agents on your computer, with you approving their actions. Tagline: *"Open-source 24/7 Cowork app for OpenClaw, Hermes, Claude Code, Codex, OpenCode and 20+ more CLI Agent"*. About 34.7k stars at the time of reading. Electron front end with a local backend ("AionCore") and an embedded Rust agent engine ("aionrs") so it works with no CLI installed. Runs on macOS, Windows and Linux; also as a headless WebUI server (Dockerfile in repo). [README](https://github.com/iOfficeAI/AionUi), [wiki](https://github.com/iOfficeAI/AionUi/wiki)

How it drives agents: it scans `PATH` at startup for known CLIs and connects to them through **ACP (Agent Client Protocol)** or a compatibility adapter. Each CLI keeps its own login. Any ACP-compliant CLI can be added as a Custom Agent. The supported list includes Claude Code, Codex, Gemini CLI, Qwen Code, Goose, OpenClaw, Augment, CodeBuddy, Kimi, OpenCode, Factory Droid, GitHub Copilot, Qoder, Mistral Vibe, Nanobot, Snow, Hermes, Cursor Agent, Pi, Kiro and Antigravity (`agy`). [ACP-Setup](https://github.com/iOfficeAI/AionUi/wiki/ACP-Setup)

Note: the marketing site (https://www.aionui.com/en/) renders in JavaScript and returned no readable text to the fetcher, so everything here comes from the GitHub README, wiki and release notes.

## 2. AionUi UI and interaction design

- **Layout:** a conversation sidebar on the left (resizable, snaps to collapse, archive-first with an Archived page), the chat in the centre, and a right-docked **Files / Changes** panel. A **preview panel** opens files in tabs and has a maximize toggle that hides the chat. ([v2.1.60, v2.1.61, v2.2.2 releases](https://github.com/iOfficeAI/AionUi/releases))
- **Chat flow:** the welcome screen lists the agents it detected → pick an agent (or Built-in) → pick a project folder → type. The model picker sits at the bottom-left of the input box. Each conversation is bound to one agent; many run in parallel. ([ACP-Setup](https://github.com/iOfficeAI/AionUi/wiki/ACP-Setup), [LLM-Configuration](https://github.com/iOfficeAI/AionUi/wiki/LLM-Configuration))
- **While the agent works:** a collapsible **plan / to-do bar** is pinned above the send box (v2.1.61). In Claude and Codex chats you can type **mid-turn** and the message is delivered with a badge (v2.1.57). Tool steps are labelled by what they do (v2.1.58).
- **Attention:** the sidebar icon tells apart "still working" and "needs your input" (permission or question), and a desktop notification names the chat when a turn ends (v2.2.1). Permissions can be approved once or persistently.
- **Settings:** a short, task-named tree: Models, Agent Management, Skills, Appearance, Channels, WebUI. Appearance offers colour-token themes (with a "Neo-Brutalism" example) and font family/weight per region (app, chat, markdown, code). Seven built-in community themes were removed in v2.1.56 in favour of tokens.
- **Onboarding:** "install, enter any API key, then start coworking"; a built-in "AionUi Butler" assistant helps with setup. ([README](https://github.com/iOfficeAI/AionUi))
- **Smoothness:** no explicit animation or performance claims were found. The calm feel comes from restraint: sentence-case labels, one accent, few controls on screen, and panels that appear only when there is something to show.
- **Shortcuts:** only Tab / Shift+Tab to accept a slash command and Ctrl/Cmd+W for preview tabs were documented.

## 3. Feature gap table

Effort: **S** ≈ 1 day, **M** ≈ 2–5 days, **L** ≈ 1–3 weeks, for one person in this codebase.

### AionUi has, OXIDE lacks (or has partly)

| Feature (AionUi name) | AionUi | OXIDE today | Effort | Source |
|---|---|---|---|---|
| 20+ agents via a generic **ACP** driver, custom agents | Yes | 5 hand-written CLI drivers + 3 API drivers | **L** (one generic ACP driver; then each agent is config) | [ACP-Setup](https://github.com/iOfficeAI/AionUi/wiki/ACP-Setup) |
| Built-in agent with no CLI needed | aionrs engine | API drivers exist (Groq / OpenAI-compatible / local) with the MCP client, no file-editing tool loop of its own | **L** | [README](https://github.com/iOfficeAI/AionUi) |
| 30+ provider presets (Anthropic, Gemini, Bedrock, DeepSeek, OpenRouter, Ollama…) | Yes | Groq, one custom OpenAI-compatible endpoint, local GPU | **S–M** (presets on top of the OpenAI-compatible driver; native Anthropic/Gemini API **M**) | [LLM-Configuration](https://github.com/iOfficeAI/AionUi/wiki/LLM-Configuration) |
| **Multi-API key rotation** (comma-separated keys, 90 s blacklist on 401/429/503) | Yes | One key per provider | **S–M** | [LLM-Configuration](https://github.com/iOfficeAI/AionUi/wiki/LLM-Configuration) |
| **Team Mode** (leader + teammates, mailbox, shared task board) | Yes | Planner → Workers and Race cover part of it | **L** | [README](https://github.com/iOfficeAI/AionUi) |
| **Interject mid-turn** | Claude, Codex | Must stop or wait | **M** (Claude stream-json stdin; Codex varies) | [v2.1.57](https://github.com/iOfficeAI/AionUi/releases) |
| **@@ conversation mentions** (send to another chat) | Yes | No | **M** | [v2.1.60](https://github.com/iOfficeAI/AionUi/releases) |
| Rich **preview panel**: PDF, Word, Excel, PowerPoint, images, HTML, Mermaid, KaTeX, WaveDrom, diff; editable markdown/code/HTML | Yes | FILES tab shows text; DIFF tab | **M** (images, PDF via WebView2, Mermaid/KaTeX vendored) to **L** (Office) | [README](https://github.com/iOfficeAI/AionUi), releases |
| File management (new file/folder, rename, drag to move, "Auto Organize") | Yes | Read-only tree, reveal in Explorer | **M** | [v2.1.59, v2.2.2](https://github.com/iOfficeAI/AionUi/releases) |
| **Assistants** gallery (21 presets: PPT/Word/Excel creator, etc.) and **Skills** manager (import/create) | Yes | `~/.oxide` extensions and prompts, no gallery UI | **M** | [README](https://github.com/iOfficeAI/AionUi) |
| Office document generation (OfficeCLI) | Yes | No | **L** (or rely on CLI skills) | [README](https://github.com/iOfficeAI/AionUi) |
| Image generation | Yes (Gemini etc.) | No | **M** | [wiki](https://github.com/iOfficeAI/AionUi/wiki) |
| **Channels**: Telegram, Lark, DingTalk, WeChat, WeCom, Discord (Slack in wiki) | Yes | Own phone PWA only | **M** for a channel framework + Telegram; **S–M** per extra channel | [README](https://github.com/iOfficeAI/AionUi), [v2.1.54](https://github.com/iOfficeAI/AionUi/releases) |
| Full desktop UI in any browser (WebUI with QR / password) | Yes | Phone app is a reduced UI; desktop UI only in the native window | **M** (serve `ui/` behind device auth) | [README](https://github.com/iOfficeAI/AionUi) |
| Plan / to-do bar above the composer | Yes | `task-strip` exists but is Pro-only and above the timeline | **S** | [v2.1.61](https://github.com/iOfficeAI/AionUi/releases) |
| "Needs your input" vs "working" sidebar states, Mark Unread | Yes | Status dot; desktop notification only when unfocused | **S** | [v2.1.56, v2.2.1](https://github.com/iOfficeAI/AionUi/releases) |
| Resizable sidebar with snap-collapse | Yes | Fixed width, toggle with Ctrl+B | **S** | [v2.1.60](https://github.com/iOfficeAI/AionUi/releases) |
| Custom colour-token themes, per-region fonts | Yes | 7 fixed themes, swatches, UI size | **S** | [v2.1.58, v2.1.61](https://github.com/iOfficeAI/AionUi/releases) |
| Welcome screen listing detected agents | Yes | Empty timeline + driver dropdown | **S** | [ACP-Setup](https://github.com/iOfficeAI/AionUi/wiki/ACP-Setup) |
| 13 languages, RTL, locale-aware dates | Yes | English only, strings inline in JS | **L** | [v2.1.58](https://github.com/iOfficeAI/AionUi/releases) |
| macOS / Linux desktop builds, Homebrew | Yes | Windows-first (WebView2, ConPTY, PC control); server runs on Linux | **L** | [README](https://github.com/iOfficeAI/AionUi) |
| Cron with timezone, interval, one-time; missed-trigger detection; keep-awake | Yes | Local schedules exist; server schedules being built on another branch | **S** to close the gaps | [README](https://github.com/iOfficeAI/AionUi) |

### OXIDE has, AionUi lacks (from what its docs describe)

| OXIDE feature | Notes |
|---|---|
| Quota-aware **Auto** router with mid-chat failover on usage limits, live 5h/weekly usage view | AionUi rotates API keys only; no subscription-quota awareness was found. |
| **Race / Council** (2–4 drivers on one prompt, pick winner or judge-merge) | No equivalent found. |
| Real **git worktree** isolation, Planner → Workers with merge, per-hunk **STAGE / REVERT**, **↺ REWIND** snapshots | AionUi shows Changes and worktrees but no commit, hunk or rewind features were found. |
| **Universal chat importer** (Claude Code, Codex, Antigravity, Gemini, OpenCode) + SQLite **FTS5** search across all chats | Not found. |
| Built-in **terminal** (ConPTY + xterm.js) | Not found. |
| Isolated **agent browser** over CDP | Not found. |
| **PC Control** with Execution Gate, failsafe corner, window-scoped lock, HALT | Not found. |
| **MCP server** exposing OXIDE's tools to CLI drivers, plus MCP client | AionUi syncs MCP config into agents; it does not serve its own tools. |
| Local **voice** (whisper.cpp STT + Piper TTS) | Not found. |
| Installable **phone PWA** with offline queue, gate approval, HALT; **always-on server** sync | AionUi relies on WebUI / chat channels instead. |
| Tiny footprint: native Rust + WebView2, no Electron, no JS framework | AionUi is Electron. |
| Crash recovery of interrupted chats, Split View, compact, fork, retry, export MD | Fork exists in AionUi (Aion CLI only). |

## 4. Why OXIDE feels busy (and AionUi doesn't)

OXIDE already has a **Simple / Pro** switch (`setUiMode`, `ui/js/panels.js:13`; CSS `ui/styles.css:166-169`). Simple mode only hides the right inspector and `.pro-only` items and centres the chat. What stays on screen is most of the noise:

1. **Header**: brand, mode switch, DIR pill, daemon status, USAGE, theme `<select>` with 7 themes, colour swatches, [CFG], window buttons.
2. **Sidebar**: NEW CHAT, WORKSPACES list + FOLDER, ACTIVE / ARCHIVED, FTS search, group-by segment, IMPORT, usage dock — before the first chat.
3. **Composer**: driver dropdown with 10 long uppercase options, model, GATE, + FILE, MIC, RACE, RUN, plus a long placeholder.
4. **Tone**: monospace, uppercase, letter-spaced labels everywhere (`[CFG]`, `RUN ↵`, `00 / API KEYS & MODELS`); a full-screen animated canvas backdrop that speeds up while thinking (`ui/js/effects.js:183`); click ripples.

Calm comes from fewer things on screen at once, sentence case, one accent colour, a still background, and panels that appear only when there is something to show (plan bar, approvals, files changed).

## 5. Multiple subscribed accounts per tool

### How drivers authenticate today
- **CLI drivers** (Claude Code, Codex, Gemini, Antigravity, OpenCode) are spawned with the user's normal environment (`crates/oxide-core/src/drivers.rs:812-834`). Each CLI uses its own login under the home folder (`~/.claude`, `~/.codex`, `~/.gemini`, …). OXIDE never touches those credentials; it only adds MCP env vars, and `GEMINI_API_KEY` if one is set (`crates/oxide-core/src/engine.rs:2816`).
- **Usage numbers** are read from the CLIs' own logs in the default homes: `~/.claude/projects/**.jsonl` and `~/.codex/sessions/**` (`crates/oxide-core/src/usage.rs:186,307`).
- **API keys** (Groq, OpenAI-compatible, Gemini) live in the OS keychain, one per provider, with the database as fallback (`crates/oxide-core/src/secrets.rs`).

### What is feasible
- **Account profiles per CLI (M):** most CLIs can be pointed at a different config home with an env var: `CLAUDE_CONFIG_DIR` for Claude Code, `CODEX_HOME` for Codex. Gemini, OpenCode and `agy` need checking: OpenCode keeps auth under the XDG data dir, so `XDG_DATA_HOME` may work. OXIDE would store profiles like "Claude — work" → `%USERPROFILE%\.oxide\profiles\claude-work`, run `claude /login` once inside that profile (in the built-in terminal), then set the env var when spawning. The driver already has `extra_env` for this. `usage.rs` would need to read each profile's logs, and **native resume** must stay on the profile that created the session (session files live in that profile's home). Hooks or settings that hard-code `~/.claude` would not follow.
- **Manual switching** per chat or as the default: **S** once profiles exist.
- **Automatic rotation when one account hits its limit:** technically **S** on top of profiles, because the Auto router already fails over on usage limits (`engine.rs:1411`).
- **API key rotation** like AionUi (several keys per provider, back off on 401/429): **S–M**.

### Terms-of-service concerns
- **OpenAI** Terms of Use forbid circumventing rate limits or restrictions, and the Business Terms explicitly forbid configuring the services to avoid Usage Limits and sharing credentials between users. ([Terms of Use](https://openai.com/en-GB/policies/row-terms-of-use/), [Business terms](https://openai.com/ms-MY/policies/business-terms/))
- **Anthropic**'s consumer terms forbid sharing credentials with others. Third-party guides agree that keeping separate accounts for separate contexts (for example work and personal, each paid by its owner) is the accepted pattern, and that adding accounts to get past a plan's limits is the risky one. I did not read Anthropic's terms directly here; check them before shipping. ([dev.to: two architectures](https://dev.to/vainamoinen/two-multi-account-claude-code-architectures-one-anthropic-accepts-one-they-ban-2om7), [agentsroom guide](https://agentsroom.dev/blog/how-to-use-multiple-claude-code-accounts))
- **Recommendation:** build **profiles with manual switching** (work vs personal, team vs own plan). Do **not** build automatic rotation across subscriptions to get past usage limits: it is the pattern both vendors' terms target and risks bans on all linked accounts. Keep Auto failover across *different* tools (Claude → Codex → Gemini), which is fine. Key rotation for paid API keys is lower risk, but check each provider's terms; for free tiers it is the same evasion problem.

## Sources
- https://github.com/iOfficeAI/AionUi
- https://github.com/iOfficeAI/AionUi/releases
- https://github.com/iOfficeAI/AionUi/wiki
- https://github.com/iOfficeAI/AionUi/wiki/LLM-Configuration
- https://github.com/iOfficeAI/AionUi/wiki/ACP-Setup
- https://openai.com/en-GB/policies/row-terms-of-use/
- https://openai.com/ms-MY/policies/business-terms/
- https://dev.to/vainamoinen/two-multi-account-claude-code-architectures-one-anthropic-accepts-one-they-ban-2om7
- https://agentsroom.dev/blog/how-to-use-multiple-claude-code-accounts
- https://github.com/anthropics/claude-code/issues/12786
