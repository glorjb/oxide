# Calm Simple mode, agent home, assistants and preview — design

Date: 2026-12-08. Status: draft, waiting for the user's approval.
Background research: [`docs/research/2026-12-08-aionui-vs-oxide.md`](../../research/2026-12-08-aionui-vs-oxide.md).

## 1. Intent

The user finds OXIDE's desktop UI busy. They want a calmer, smoother option inspired by AionUi, without losing any feature. They also want AionUi's best first-run idea: open the app, see a team of ready assistants (finance, coach, game dev, 3D…), and start working, including making their own. Assistants that make diagrams, mockups, 3D scenes, charts and office documents must show their results inside OXIDE.

What success looks like: SIMPLE becomes the default way to use OXIDE day to day. A new user can start a useful chat in two clicks, and nothing on screen moves or shouts unless it means something. PRO users lose nothing.

## 2. Goals, non-goals, anti-goals

**Goals**
1. **Calm SIMPLE mode** replaces today's SIMPLE (decided by the user). PRO stays visually and functionally as it is.
2. **Home screen** for a new chat: an *Agents* row (readiness, sign-in, quota) and an *Assistants* gallery.
3. **Assistants:** a starter set, a gallery, create, edit and duplicate your own, and "Save chat as assistant". Stored as files.
4. **Preview panel** (sandboxed): HTML, SVG, images, Mermaid (also inline in chat), PDF, CSV/XLSX as a table, and Word/Excel/PowerPoint through optional LibreOffice conversion to PDF.
5. **Document-generating assistants** (Documents, Slides, Spreadsheet) plus a setup check for Python and the libraries they need.
6. **All themes work in both modes:** the 7 built-in themes, their colour schemes, and `~/.oxide/themes` files.

**Non-goals (later projects)**
- Phone app restyle.
- Discord / Telegram command channels.
- A built-in agent that works without any CLI (its own tool loop on API drivers).
- Multi-account profiles (see the research report §5).
- Generic ACP driver, i18n, macOS/Linux desktop.
- Editing files inside the preview.

**Anti-goals (would be a failure even if it works)**
- A feature that becomes unreachable from SIMPLE. Each must be reachable by Ctrl+K, settings or a visible "⋯" menu.
- Two copies of the chat UI that drift apart (that rules out a separate shell, §4).
- PRO changing look, layout or behaviour.
- Preview content able to reach the daemon API, read files outside the chat's folder, or run with the app's privileges.
- New chrome that is always visible when it has nothing to say: the plan bar, preview and approvals appear only when relevant.

## 3. Constraints

- Vanilla HTML/CSS/JS, no framework or bundler; `tao` + `wry` (WebView2); `unsafe_code = "forbid"`. Vendored libraries go in `ui/vendor/` like xterm.
- UI files: `ui/index.html`, `ui/styles.css`, `ui/js/{core,panels,views,effects}.js`. Mode is `state.uiMode` ('simple' | 'pro'), applied as `#app.mode-simple` / `#app.mode-pro` in `applyLayout()` (`ui/js/panels.js:1-20`). `.pro-only` hides elements in SIMPLE.
- Themes are JS objects in `ui/js/core.js` (`THEMES`, each with `schemes` that set CSS variables on `#app`), plus `data-theme` CSS rules in `ui/styles.css`. The animated backdrop is the canvas loop in `ui/js/effects.js:183`.
- Another session is building server schedules on a branch off `feat/server-sync`. **Do not edit peer/sync/schedule code** (`crates/oxide-daemon/src/peer.rs`, `crates/oxide-core/src/sync.rs`, schedule handlers). This design changes nothing that syncs: `Session` stays as it is (assistant links live in a PC-side table, §5.4).
- The daemon also runs headless on the Linux server (`feature = "desktop"` off). Everything here must degrade there: no LibreOffice → no Office preview, no file dialogs.
- Commits and PRs carry no AI co-author or "Generated with" lines.

## 4. Approaches (decided)

1. **Restyle the same DOM (chosen).** SIMPLE stays the same page and code, restyled and regrouped under `#app.mode-simple`. Labels move to sentence case in the source, and PRO keeps its look with `#app.mode-pro … { text-transform: uppercase }`. New pieces are shared by both modes. *Why:* features and fixes land in both modes for free, and there's no drift.
2. Separate calm shell (`simple.js` / `simple.css`) on the same state. Rejected: it duplicates the timeline, composer, gates and slash commands, and SIMPLE would fall behind.
3. A "Calm" theme only. Rejected: the clutter is the controls, not the colours.

## 5. Design

### 5.1 Calm SIMPLE layout

```
┌──────────────────────────────────────────────────────────────┐
│ ● OXIDE     Simple | Pro                Usage 62%   ⚙  — □ × │
├──────────────┬───────────────────────────────────────────────┤
│ + New chat   │      🧑‍💼 Warren · Finance   on Claude ▾   ⋯    │
│ 🔍 Search    │                                               │
│              │      (messages, centred, max ~760px)          │
│ Pinned       │                                               │
│ Today        │   ┌ Plan 3/5 ─────────────────── ▾ ┐ (only     │
│  Fix sync…   │   │ 2 files changed · Open preview │  when     │
│  Phone CSS ◐ │   │ Ask anything…                  │  relevant)│
│ Yesterday    │   │ Auto ▾   📎  🎤   ⋯       Send ↵│           │
│ ⋯ More       │   └────────────────────────────────┘           │
└──────────────┴───────────────────────────────────────────────┘
```

**Header (SIMPLE):** brand, the Simple/Pro switch, a usage pill (opens the existing usage popover), a settings gear, window controls. These move out of the SIMPLE header and stay in PRO's:
- DIR pill → the home screen's folder picker and the chat header.
- Daemon status → a coloured dot on the brand, with the text on hover. A red banner shows only when disconnected.
- Theme select and swatches → Settings → Themes, and Ctrl+K.
- MCP pill and HALT PC → HALT shows in SIMPLE only while PC control is armed.

**Sidebar (SIMPLE):** New chat, search, chats grouped Pinned / Today / Yesterday / Earlier. A "⋯ More" menu at the bottom holds Workspaces, Archived, Group by, Import. Status icons per chat:
- *working*: a soft pulse;
- *needs you*: an accent dot, used when a gate or question is pending;
- *unread reply*: a bold title.

Width can be dragged and snaps closed below ~160px. The chosen width is saved in prefs.

**Chat header:** assistant avatar and name (or agent name), the agent/model picker, a folder chip, and "⋯" (rename, pin, archive, fork, export, compact, move to group, delete, open in Pro). Git branch and worktree badges stay `.pro-only`.

**Composer (SIMPLE):**
- *Picker:* one agent picker with friendly names (Auto, Claude, Codex, Gemini, Antigravity, OpenCode, Groq, Local, Custom API). The model choice is a submenu.
- *Buttons:* attach, mic, and "⋯" (Gate: Ask / Auto-edit / Full, Race, /compact, Export, Split view). Send turns into Stop while running.
- *Placeholder:* "Ask anything… / for commands".

**Above the composer, only when relevant:**
- the **plan bar**: today's `task-strip`, moved here in both modes and collapsible, shown in SIMPLE too;
- a **changes chip** ("2 files changed · Review"): opens the DIFF view, which switches to PRO as it does today;
- **approval cards**: gates, already in the timeline; restyled, not moved.

**Tone:**
- *Text:* sentence case and `--font-ui` for all chrome. `--font-mono` only for code, paths and numbers. Fewer borders: separation by spacing and `--card` backgrounds.
- *Motion:* 120–200 ms fades and slides on panels, popovers and new messages, using the existing `--ease`. `prefers-reduced-motion` turns them off.
- *Backdrop:* in SIMPLE the canvas draws one still frame (redrawn on resize and theme change), with no mouse tracking or ripples. Settings → Themes gets a **Motion in Simple** toggle (off by default). PRO keeps today's behaviour.

**Everything else** (terminal, web, MCP, memory, tasks/planner, PC control, import) stays reachable by Ctrl+K, settings, the chat "⋯" or the "⋯ More" menu. Opening one of them switches to PRO, as `/term` already does.

### 5.2 Themes in both modes

- SIMPLE styling uses only theme tokens (`--bg --content --sidebar --card --border --fg --muted --primary --primary-fg --success --warning --error --r --border-style --font-ui --font-mono`). No hard-coded colours.
- ASCII, 1-bit Dither and CRT keep their mono `--font-ui`, square corners and dashed borders in SIMPLE. That is their character, and sentence case still applies.
- The CRT scanline overlay stays in both modes.
- External `~/.oxide/themes/*.toml` themes are covered by the same token rule.
- **Acceptance:** every built-in theme × every scheme × both modes is checked in the running app. Screenshots go in the PR: contrast of text, focus rings, the selected chat, and the primary button.

### 5.3 Home screen (new chat)

Shown in the timeline area when the active chat has no messages, in both modes.

```
Start in  oxide/ ▾                                   (folder picker)

Agents
┌ Auto ─────┐ ┌ Claude Code ┐ ┌ Codex ────┐ ┌ Gemini ───┐ ┌ + more ┐
│ best now  │ │ ● ready 62% │ │ ● ready 88│ │ ○ sign in │ │        │
└───────────┘ └─────────────┘ └───────────┘ └───────────┘ └────────┘

Assistants                                         [ + New assistant ]
┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐
│ (ava) │ │ (ava) │ │ (ava) │ │ (ava) │ │ (ava) │ │ (ava) │  …
│ Warren│ │ Hana  │ │ Max   │ │ Ben   │ │ Stella│ │ Dara  │
│Finance│ │ Coach │ │GameDev│ │Diagram│ │ UI/UX │ │ Data  │
│"quote"│ │       │ │       │ │       │ │       │ │       │
└───────┘ └───────┘ └───────┘ └───────┘ └───────┘ └───────┘
```

- **Agent cards** come from `/quotas` (connected, binary path, remaining %). A missing CLI shows "Not installed", with a link to install instructions.
- **Sign-in state is best-effort.** OXIDE has no sign-in detection today (`connected` only means the binary was found). Add a cheap check that only tests whether each CLI's credential file **exists**, never reading it: `~/.claude/.credentials.json`, `~/.codex/auth.json`, `~/.gemini/oauth_creds.json` (or an API key set in OXIDE). If no file is found, the card says "Sign in", which opens a terminal tab running the CLI's login command (switches to PRO). For CLIs with no known file (`agy`, `opencode`), or when the check can't tell, the card just says "Installed". No CLI is run at startup.
- Clicking an agent card sets the chat's driver. Clicking an assistant applies the assistant (5.4) and focuses the composer with its starter prompts shown as chips.
- The page closes on the first message sent. In SIMPLE it replaces the empty timeline; in PRO it shows in the same place.

### 5.4 Assistants

**File format.** Extend the existing `~/.oxide/agents/*.toml` (`RawAgentFile` in `crates/oxide-core/src/extensions.rs`: `id, name, driver, model, system_prompt`) with optional fields, all `#[serde(default)]`:

```toml
id = "finance"
name = "Warren"
specialty = "Finance & investing"
tagline = "Markets, budgets and models, in plain words."
avatar = "finance.svg"        # file next to the toml, or a built-in avatar id
driver = "auto"               # any DriverKind or "auto"; default auto
model = "default"
starters = ["Explain this stock's last earnings", "Build me a monthly budget"]
system_prompt = """..."""
```

Existing files stay valid. `driver` default changes from Claude to **auto** only for files that use the new fields. Builder's call on how, as long as old files behave as before.

**Built-in starter set** (shipped in the binary, shown with a "Built-in" tag, can be duplicated but not edited): Finance & investing, Personal coach, Game dev, Social media, Everyday automation, Diagrams & architecture, 3D design, Data analysis, UI/UX design, Writer, Researcher, Planner, Documents (Word/PDF), Slides (PowerPoint), Spreadsheet (Excel). The finance assistant's instructions say it gives general information, not personalised investment advice.

Instructions per assistant (outline):
- *Diagrams:* answer in Mermaid fenced blocks, or write `.svg` / `.html` files.
- *3D:* write a single self-contained `.html` file using three.js from a CDN or inline. Builder's call; preview CSP must allow it (5.5).
- *UI/UX:* write `.html` mockups.
- *Data:* write `.csv` / `.html` charts, or `.png` via Python.
- *Documents / Slides / Spreadsheet:* write real `.docx` / `.pptx` / `.xlsx` / `.pdf` with python-docx, python-pptx, openpyxl, reportlab, and report the output path.

**Avatars:** a set of simple, flat, theme-tinted SVG avatars drawn for OXIDE (no copying AionUi's art), vendored in `ui/assets/avatars/`. User assistants can pick one or point to their own image file.

**Applying an assistant to a chat:**
- **Storage:** the link is kept **outside `Session`**, in a PC-side kv table (`chat_assistants`: session id → assistant id + a snapshot of name and avatar), set through a new optional `assistant_id` on `CreateSessionRequest` (or `POST /sessions/{id}/assistant`). Neither `Session` nor anything that syncs changes, so an older server can never drop the link in a merge, and no peer/sync code is touched.
- The engine looks the link up when a turn is sent.
- **Chats homed on the server** (`Session.home = Server`): the server has no assistant files. The PC prepends the instructions to the first prompt text before it is sent, so they travel with the existing prompt sync and the server needs no changes. Later turns rely on the CLI's native history. Preview is PC-only in this version; server-homed chats show file chips without the preview action.
- **Claude Code:** pass `--append-system-prompt` on every spawn (resume included), in `binary_and_args` (`crates/oxide-core/src/drivers.rs:635`).
- **Other CLIs and API drivers:** prepend the instructions to the first prompt of the session only, in a clearly marked block (API drivers may use a system message instead). Resume keeps it in the native history.
- Switching the agent mid-chat keeps the assistant. On a non-Claude driver that hasn't seen it yet, prepend the instructions once on its first turn.
- Race, worktrees, gates, Auto failover: unchanged. The assistant applies to each raced driver.
- The **phone app** gets no changes; it shows these chats as ordinary chats.

**Gallery and editor (both modes):**
- The gallery is on the home screen and in Settings → Assistants (new tab, replacing the read-only "Custom agents" box in EXTENSIONS).
- The editor form has name, specialty, tagline, avatar, agent, model, starters and instructions.
- Saving writes a `.toml` to `~/.oxide/agents/`; deleting moves the file to the recycle bin. Builder's call; never a hard delete.
- **Save chat as assistant** (chat "⋯") opens the editor pre-filled: the agent and model, plus instructions drafted from the chat's first user message (the user edits them).
- New daemon routes, auth like the others: `GET/POST /assistants`, `DELETE /assistants/{id}`, `GET /assistants/{id}/avatar`. `/extensions` keeps working.

### 5.5 Preview panel

**Where:** a panel that slides in from the right of the chat, in both modes. In PRO it is a new inspector tab, PREVIEW. It has tabs for open files, a maximize toggle that hides the chat, close, "Open in default app" and "Show in folder".

**What opens it:**
- file chips in chat messages (any path the agent reports that exists inside the chat's folder or worktree);
- clicking a file in FILES;
- Mermaid blocks: "Open large".

The builder decides how file paths in replies become chips. A regex on paths inside the chat's folder that exist on disk is fine.

| Type | How |
|---|---|
| `.html`, `.htm` | sandboxed iframe |
| `.svg`, `.png`, `.jpg`, `.gif`, `.webp` | `<img>` with zoom/pan |
| Mermaid | inline in chat (vendored `mermaid.min.js`, rendered with the theme's tokens), plus "Open large" |
| `.md` | existing `renderMd` |
| `.pdf` | iframe on the raw file (WebView2's PDF viewer) |
| `.csv`, `.xlsx` | table view: CSV parsed in JS. XLSX via LibreOffice → PDF when present; otherwise the first sheet via a vendored small reader (builder's call, permissive licence) or the "Install LibreOffice" hint |
| `.docx`, `.pptx`, `.odt`, `.odp`, `.ods`, `.doc`, `.ppt`, `.xls` | if LibreOffice (`soffice`) is found: convert in the background to PDF, cache, show as PDF; otherwise show the "Install LibreOffice for previews" hint and "Open in default app" |
| other text | existing FILES text view |

**Daemon:**
- **Access token:** an iframe cannot send the `Authorization` header, and the owner token must never appear in a URL. So the UI calls `POST /preview/token {session}` (normal bearer auth), which returns a random **preview token**. The token is bound to that session's folder, read-only, valid for preview routes only, expires after 30 minutes of no use, and is kept in memory. It is accepted only from loopback; remote devices get no preview in this version.
- `GET /preview/f/{preview_token}/{relative/path}` serves bytes with the right `Content-Type`. It is path-style so an HTML page's relative links (its `.js`, `.css`, textures next to it) work. Paths are canonicalised and must be inside the session's `repo_path` or `worktree_path`, otherwise 403. Size cap (for example 50 MB). Worst case if a page leaks its own token: someone could read files in that one chat folder for a short while, from this PC only.
- Response headers: `Content-Security-Policy: sandbox allow-scripts; default-src 'self' data: blob: https:; connect-src 'none'`, `X-Content-Type-Options: nosniff`.
- `POST /preview/convert {session, path}` runs `soffice --headless --convert-to pdf` into a cache dir under the OXIDE home. It is keyed by path + mtime + size, has a timeout (60 s), one conversion at a time, and returns the PDF's preview URL.
- `GET /preview/capabilities` reports `{ libreoffice: bool, python: bool, python_libs: {docx, pptx, openpyxl, reportlab} }`.

**Sandbox:**
- The iframe uses `sandbox="allow-scripts"` without `allow-same-origin`, so preview pages run in an opaque origin. They cannot read OXIDE's cookies or token or call the daemon API (`connect-src 'none'`).
- Network access for CDN scripts (three.js) is allowed by `https:` in `default-src`. Builder's call whether to tighten to a short CDN allowlist.
- Navigation away from the file and popups are blocked. No `allow-top-navigation`, no `allow-popups`.
- Builder must check how WebView2 + `wry` treat sandboxed iframes and PDF inside them, and adjust headers, not the sandbox, if needed.

### 5.6 Document generation setup check

- **Settings → Assistants** has a "Documents setup" box, and the Documents/Slides/Spreadsheet assistant cards carry a small warning badge when something is missing.
- The check shows: Python found (version), each library found, LibreOffice found. It uses `/preview/capabilities`.
- A **"Copy install command"** button copies `python -m pip install --user python-docx python-pptx openpyxl reportlab`. A **"Run in terminal"** button opens a terminal tab with it pre-typed but **not executed**; the user presses Enter. LibreOffice links to its download page.
- OXIDE never installs anything by itself.

## 6. Decisions made by Claude (the user can override)

- Built-in assistants ship in the binary and are read-only. Duplicating one makes an editable copy in `~/.oxide/agents`.
- The plan bar moves above the composer in both modes.
- SIMPLE backdrop is still by default, with a toggle.
- Opening terminal, web, MCP, tasks or the diff from SIMPLE switches to PRO (keeps today's behaviour).
- Finance assistant disclaimer in its instructions.
- Delete of user assistants goes to the recycle bin.
- No auto-install of Python packages or LibreOffice.
- Assistant links live in a PC-side table, not on `Session`, so sync is untouched and an older server can't drop them.
- Server-homed chats get the instructions inside the first prompt; preview is PC-only for now.
- Preview uses short-lived, folder-scoped, loopback-only tokens in path-style URLs; the owner token never goes in a URL.
- Sign-in state comes from whether a credential file exists; otherwise the card says "Installed".

## 7. Left to the builder

- Exact spacing, sizes and transition timings within §5.1's limits.
- Avatar drawings and the starter prompts' wording; the assistants' full instructions.
- How file paths in replies become chips.
- Small XLSX reader choice, or none.
- Order of work. Suggested order:
  1. calm SIMPLE plus the theme matrix;
  2. home screen and assistants;
  3. preview (web types, then PDF, then Office);
  4. the setup check.
- Test approach. Rust unit tests for path containment, the conversion cache key, assistant TOML parsing (old and new files), and `--append-system-prompt` args. Manual app checks for the UI, with screenshots.

## 8. Acceptance

1. A first-run user in SIMPLE sees the calm header, sidebar and home screen. They pick an assistant and get a reply that follows its instructions, with no more than two clicks before typing.
2. Every action reachable in PRO today is reachable from SIMPLE through a visible menu, Ctrl+K or settings. The builder lists them in the PR.
3. PRO screenshots before and after are identical apart from the new PREVIEW tab, the plan bar position, and the home screen on empty chats.
4. Theme matrix screenshots (7 themes × schemes × 2 modes) are attached; no unreadable text.
5. HTML, SVG, PNG, Mermaid, PDF previews work. DOCX/PPTX/XLSX preview works with LibreOffice installed and shows the hint without it. A preview page cannot fetch `/api/*` (tested). Paths outside the chat folder get 403 (tested).
6. Documents/Slides/Spreadsheet assistants produce a `.docx`/`.pptx`/`.xlsx` that opens in the preview, given Python and the libraries.
7. Old `~/.oxide/agents/*.toml` files and chats with no assistant link still load. A server or phone on the previous version works unchanged, and server-homed chats started from an assistant follow its instructions.
8. `cargo clippy --workspace -- -D warnings` and `cargo test --workspace` pass.
