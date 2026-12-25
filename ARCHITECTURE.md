# How Oxide is put together

Oxide is one Rust program with a web interface inside. The window (tao and WebView2) shows a page, and the page talks to an engine in the same process over HTTP and a WebSocket on `127.0.0.1`. The `ox` command line tool, the phone page and an optional server use the same API.

```text
oxide.exe ─ window, tray, notifications          oxide-desktop
   └ daemon ─ HTTP, WebSocket, auth, terminals   oxide-daemon
        └ engine ─ chats, turns, approvals       oxide-core
             └ agents: CLI programs and APIs
ox.exe ──── the same API                         oxide-cli
phone ───── the same API, over TLS               ui/phone
```

## Crates

| Crate | What it holds |
|---|---|
| `oxide-protocol` | The types everyone shares: chats, timeline entries, events, limits. |
| `oxide-core` | `engine.rs` runs chats: turns, approvals, comparing, planning, schedules. `drivers.rs` starts agents and reads their streams. `usage.rs` works out limits, `import.rs` reads other apps' chats, `worktree.rs` handles git copies and rewinding, `browser.rs` and `pc.rs` are the agents' browser and PC control, `mcp.rs` is the MCP client, `storage.rs` the SQLite store with full-text search, `secrets.rs` the credential store, `quiet.rs` starts programs without a console window. |
| `oxide-daemon` | `lib.rs` has the routes, `auth.rs` the tokens and scopes, `ui.rs` the compiled-in interface, `preview.rs` the file previews, `term.rs` the terminals, `mcp.rs` the MCP server that agents call, `remote.rs` the TLS listener for phones, `peer.rs` the link to a server, `instance.rs` the one-copy check. |
| `oxide-desktop` | The window. One copy runs at a time; starting it again brings the first one forward. |
| `oxide-cli` | `ox`, for scripts and for pairing on a server. |

## Interface

`ui/` is plain HTML, CSS and JavaScript modules: no framework and no build step. `build.rs` compiles the files into the program; set `OXIDE_UI_DIR` to serve them from disk instead while you work on them.

- `state.js` holds all shared state and says which part of the screen to redraw. `main.js` loads it and follows the event stream.
- Each part has its own file: `sidebar.js`, `chat.js`, `composer.js`, `panel.js`, `settings.js` and so on. A chat's messages are redrawn one at a time, so long chats stay quick.
- `util.js`, `markdown.js` and `api.js` are tested with `node --test`.
- Everything an agent writes is escaped before it is shown. The `html` helper does this by default.
- `themes.js` is plain colour data. `app.css` uses only those tokens.

## A turn

1. The page posts a prompt. The engine saves it and picks the agent.
2. The driver starts the CLI (or calls the API) and turns its output into events. A prompt never goes on a command line when the agent can read it from standard input.
3. Events go to every open client over the WebSocket. Clients that reconnect ask for what they missed.
4. Claude Code sends its permission questions to Oxide over MCP (`ask_permission`); API agents and Oxide's own tools use the same gate. Agents that cannot ask are started read-only instead. When a step needs approval, the turn waits on that question until someone answers, stops the chat, or closes Oxide.
5. After the turn, the folder is saved to a private git ref, so it can be rewound without touching your branches or staging area.

## Security

- The engine listens on loopback and checks the `Host` header against an allow-list, which stops DNS rebinding. `Origin` must match, there is no CORS, and every API call needs a token that changes at every start.
- Phones and servers use a separate TLS listener, off by default. It accepts only device tokens, stored as SHA-256 and revocable, and never serves the desktop page or the MCP endpoint.
- Previews run in a sandboxed frame with a short-lived token that opens only that chat's folder. They cannot reach the API. Mermaid diagrams are drawn in a sandboxed frame and shown as images.
- Agents reach Oxide's own tools over MCP with a token for one chat, valid only while that chat is running, passed in an environment variable.
- PC control is off at every start, asks before each click or key unless the chat may work on its own, can be limited to one app, and stops when the mouse is pushed into the top-left corner.
- `unsafe` code is forbidden in every crate.
- Limits are read by asking the installed CLIs or reading their logs. Oxide never opens their sign-in tokens.
