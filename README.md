<p align="center"><img src="ui/icon.svg" width="72" alt=""></p>
<h1 align="center">Oxide</h1>
<p align="center">One calm window for all your coding agents.</p>

<p align="center">
  <a href="docs/oxide-film.mp4"><img src="docs/oxide-preview.webp" alt="A tour of Oxide: asking for a change, previewing it, approving a command, comparing two agents, importing chats and switching themes" width="960"></a>
</p>
<p align="center"><a href="docs/oxide-film.mp4">Watch the film with sound (42 seconds)</a></p>

Oxide puts Claude Code, Codex, Gemini CLI, Antigravity, OpenCode, API models and models on your own PC in one place. It uses the subscriptions you already have, works in your project folders, and does not act without your permission. It is written in Rust, is a single program file, and keeps your chats on your computer.

## What it does

**Chat with any agent.** Replies stream in live. Switch agents in the middle of a chat, or choose Auto, which uses one that still has quota left and moves on when it runs out.

**Bring your chats with you.** Import from Claude Code, Codex, Gemini CLI, Antigravity and OpenCode in one go. The originals are only read. You can carry on an imported chat with any agent and search across all of them.

**Stay in charge.** Choose per chat: ask first, edit freely, or full access. With Claude Code, API models and local models, every command and file change waits for your yes; agents that cannot stop and ask are held to looking only. Each chat can work in its own copy of a git project, and your files change only when you merge. Every reply can be rewound, on disk too.

**See what you get.** Web pages, documents, spreadsheets, PDFs, images and diagrams open beside the chat. So do the changes, line by line, a real terminal, and the browser that agents use.

**Ask more than one.** Send a question to two, three or four agents, then keep one answer or merge them. Or let one agent plan a job and hand the parts to others.

**Know your limits.** The five-hour and weekly limits for Claude Code and Codex are read automatically and shown under your chats.

**Take it with you.** Scan a code to use your chats from your phone, over Wi-Fi or Tailscale. A small Linux server can keep working while your PC is off.

It also has assistants for everyday jobs, scheduled prompts, MCP servers, dictation and spoken replies that can run entirely on your PC, optional control of the mouse and keyboard, eight themes and three sizes.

## Get it

Oxide runs on Windows 10 and 11. Installers and a portable zip are attached to each [release](https://github.com/glorjb/oxide/releases). They are not signed yet, so Windows may ask whether you trust them.

To build it yourself you need [Rust](https://rustup.rs) and Git:

```powershell
cargo build --release -p oxide-desktop
```

That gives you `target\release\oxide.exe`, which needs nothing else beside it.

Then install at least one agent, such as [Claude Code](https://code.claude.com) or [Codex](https://github.com/openai/codex), and sign in to it as usual. Oxide finds it by itself. With no agent installed you can still use an API key or a local model.

## Privacy

Oxide has no account, no analytics and no server of its own. Chats live in `~/.oxide` on your PC, and API keys in the Windows credential store. What you write goes only to the agent you chose, and to your own server or phone if you connect one. Push notifications are off until you pick a topic, and never contain what a chat says.

The interface talks to a small engine that listens only on your own computer and asks for a key that changes at every start. [ARCHITECTURE.md](ARCHITECTURE.md) explains how it is kept safe.

## For developers

```powershell
cargo test --workspace
```

```powershell
node --test "ui/test/*.test.js"
```

To try things without touching your own chats, point Oxide at another folder and port. With `OXIDE_UI_DIR` set, changes to the interface show up when you reload.

```powershell
$env:OXIDE_HOME="$env:TEMP\oxide-sandbox"; $env:OXIDE_PORT="4097"; $env:OXIDE_UI_DIR="$PWD\ui"; cargo run -p oxide-desktop
```

`packaging\build.ps1` makes the installer and the zip.

- [ARCHITECTURE.md](ARCHITECTURE.md): how it is put together
- [docs/REMOTE.md](docs/REMOTE.md): the phone and sync protocol
- [docs/SERVER.md](docs/SERVER.md): running it on a server
- [ROADMAP.md](ROADMAP.md): what is done and what may come
- [CHANGELOG.md](CHANGELOG.md): what changed

## Licence

[MIT](LICENSE). The film and the pictures show the real interface with made-up chats.
