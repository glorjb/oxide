# Working on Oxide

Read [ARCHITECTURE.md](../ARCHITECTURE.md) for how it is built and [ROADMAP.md](../ROADMAP.md) for what is done and what comes next. The owner cares about low memory use: the window is tao and WebView2, not Electron, and the interface has no framework and no bundler. Keep it that way.

## Rules the owner set (keep them)

- **Never touch the real `~/.oxide`** in tests or experiments. Set `OXIDE_HOME` to a temp folder (and `OXIDE_PORT=4097` so it doesn't clash with a running OXIDE). Run test chats with `repo_path` in a temp folder too: every turn snapshots the work tree into `refs/oxide/checkpoints/...` of that repo.
- No secrets on a command line. Tokens go through environment variables (`OXIDE_MCP_TOKEN`, `OXIDE_TOKEN`).
- Security model, don't weaken it: per-launch owner token, loopback Host allow-list, Origin must match, no CORS. Remote listener = TLS, device tokens only (stored as SHA-256), never serves the UI or `/mcp`.
- `unsafe_code` is forbidden workspace-wide.
- Work chunk by chunk, test each, commit each. No AI co-author or "generated with" lines.
- Update `ROADMAP.md` when something ships or a "Later" item gets done.

- Text on screen is plain and short. It never promises something the engine does not enforce.
- Public pictures and films use the demo home from `docs/film/tools/demo.mjs`, never real chats.

## Build, run, test (Windows, PowerShell)

```powershell
cargo test --workspace
```

```powershell
cargo clippy --workspace --all-targets -- -D warnings
```

```powershell
node --test "ui/test/*.test.js"
```

```powershell
$env:OXIDE_HOME="$env:TEMP\oxide-sandbox"; $env:OXIDE_PORT="4097"; $env:OXIDE_NO_KEYCHAIN="1"; $env:OXIDE_UI_DIR="$PWD\ui"; cargo run -p oxide-daemon
```

Then open http://localhost:4097. The API token is in `$env:OXIDE_HOME\daemon.token` (send `Authorization: Bearer <token>`). Four tests that need a real screen or browser are ignored by default.

## Releasing

1. Set the version in `Cargo.toml` and describe the changes in `CHANGELOG.md`.
2. `packaging\build.ps1` makes the installer, the zip and their checksums in `dist\`. It needs WiX 5 (`dotnet tool install --global wix --version 5.0.2`).
3. Pushing a tag such as `v1.0.0` does the same on GitHub and leaves a draft release to review.

## The film

`docs/film/film.html` is the film as a page. The tools need Edge, ffmpeg and Python with numpy.

```powershell
node docs/film/tools/demo.mjs
```

With that running, in a second window: `shoot.mjs` photographs the interface, `soundtrack.py` makes the sound, and `render.mjs video` writes `target/film/oxide-film.mp4`.

## Agents, as Oxide starts them

| Agent | Prompt | Ask first | Edit freely | Full access |
|---|---|---|---|---|
| Claude Code | stdin | asks through `ask_permission` | `acceptEdits`, the rest asks | `bypassPermissions` |
| Codex | stdin | read-only sandbox | `workspace-write` sandbox | `danger-full-access` |
| Gemini CLI | stdin | `default`, refuses what it would ask | `auto_edit` | `yolo` |
| OpenCode | stdin | edits and shell denied | shell denied | nothing denied |
| Antigravity | stdin | refuses what it would ask | `accept-edits` | skips permissions |

All but Antigravity also get Oxide's own browser and terminal over MCP, which always go through the approval card unless the chat has full access.
