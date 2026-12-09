# Always-on server with chat sync: design

Date: 2026-12-08. Status: draft for approval.

## Intent

The user wants to use OXIDE from their phone at any time, including when the PC is off. They rented a small
always-on Linux server (Contabo Cloud VPS 10: x86_64, Ubuntu 24.04, ~8 GB RAM, EU). The server runs OXIDE
headless. **The chats must be the same on the phone, the PC and the server.** Live coding on real project files
still happens on the PC; the phone reaches PC chats through the server.

Chosen approach: **the server is the home base (hub)**.

## Goals

1. The phone pairs **once, with the server only**, and always sees one complete chat list, PC on or off.
2. When the PC is on, the PC's OXIDE syncs chats with the server both ways, continuously, within seconds.
3. Every chat **runs on** exactly one machine: the server or the PC. The phone (and the desktop) can send to
   either; the server forwards PC-chat work to the PC.
4. With the PC off, a PC chat can be **continued on the server** (its history becomes context for the server's
   agent, as Continue Anywhere already does) and later moved back.
5. New chats can be started from the phone on the server (always) or on the PC (when it is on).
6. Live streaming, tool timeline, and approval gates of PC chats show on the phone through the server.

## Non-goals

- Syncing files or code between PC and server (the "work"). Server chats work in their own folder on the server.
- Syncing settings, API keys, MCP servers, provider logins, project memory, attachment files.
- More than one PC, or more than one user.
- PC control, voice, file-picker dialogs and the desktop window on the server.

## Anti-goals (failure even if it "works")

- Any OXIDE port reachable from the public internet. Everything goes through Tailscale.
- A sync or merge that loses or duplicates chat messages.
- The phone needing two pairings or two lists.
- Secrets (owner token, device tokens, API keys) travelling in URLs or logs.

## Constraints from the current code

- Chats are stored whole: SQLite table `sessions(id, payload JSON, updated_at)`; `Session` has
  `timeline: Vec<TimelineEntry>` and every entry has a UUID `id` and `created_at`. This makes a merge by entry id
  possible without changing the storage format.
- `RemoteHub` already has pairing, device tokens with scopes, an in-memory event log (`/api/sync/events`,
  capped, not persistent), an idempotent outbox (`client_msg_id`) and the TLS listener with Tailscale certificates.
- `oxide-daemon` is already a separate headless binary (binds 127.0.0.1, `OXIDE_PORT`, `OXIDE_UI_DIR`,
  `OXIDE_HOME`). It has never been built on Linux. Linux blockers: `rfd` (GTK), `xcap` and `enigo` (X11/Wayland
  libraries) in `oxide-core`/`oxide-daemon`; `keyring` already falls back on Linux; autostart is a no-op off Windows.
- The phone web app (`ui/phone/`) talks to one daemon over HTTPS + WebSocket with a device token.

## Approaches considered

1. **Server as home base (chosen).** Server holds the master copy; PC syncs with it; phone pairs with the server
   only; server forwards PC-chat prompts to the PC. Most work (PC sync client + forwarding), simplest phone, one
   pairing.
2. **Two equal peers.** PC and server exchange chats; the phone pairs with both and merges. Less server logic, but
   two pairings and merging logic in every client.
3. **Mirror only.** PC copies chats to the server; nothing runs while the PC is off. Cheapest, but defeats the
   purpose of an always-on server.

## Design

### Roles

- **Server:** headless `oxide-daemon` on Linux under systemd, user `oxide`, `OXIDE_HOME=/var/lib/oxide` (builder
  may choose the exact path). Remote listener on in Tailscale mode. Claude Code and Codex CLIs installed and logged
  in once by the user. Server chats work in `~/work/<chat-folder>` (a default workspace on the server).
- **PC:** the existing desktop OXIDE plus a new **"Sync with server"** connection in Settings → DEVICES.
- **Phone:** the existing phone web app, paired with the server. Pairing the phone directly with the PC stays
  possible but is not needed.

### Peer link (PC ↔ server)

- The PC pairs with the server like a device, with a new scope **`peer`**: it may read and write all chats,
  receive forwarded prompts and gate decisions, and push live events. The PC stores the server URL and peer token
  (in its keychain).
- The **PC opens** a single long-lived WebSocket to the server (`/api/peer`) and reconnects with backoff. The
  server never connects to the PC.
- On every (re)connect: both sides exchange a manifest (session id, `updated_at`, timeline entry ids or a hash),
  then send each other what the other is missing. While connected, every change is pushed as it happens.

### Merge rules

- **Timeline:** union of entries by key, ordered by `created_at` (ties by key). The key is the entry's `id`, or
  `request.gate_id` for gate entries. An entry with the same key is never duplicated. Streaming text is not synced
  as deltas between machines except as the live relay below; the final entries are.
- **Same entry, different content** (designer's call): a resolved gate beats an unresolved one; otherwise the copy
  from the chat's home machine wins.
- **History rewrites** (designer's call): rewind/edit-turn, checkpoint restore, compaction and re-import shrink or
  replace the timeline, so a plain union would bring removed entries back. Each `Session` gets a
  `history_epoch` (a UUID + timestamp) that changes on every rewrite. The higher epoch's timeline replaces the
  other side's; entries the other side added *after* the rewrite's timestamp are appended to it. Same epoch → union.
- **Turn numbers** are renumbered by timeline order after a merge (they are display order, not identity).
- **Metadata** (name, pinned, archived, group, driver, model, autonomy): last writer wins by a per-session
  `updated_at`.
- **Chat deletes:** tombstones (session id + deleted_at), kept so a delete on one side is not undone by the other.
- **Usage, tasks, thinking text:** taken from the chat's home machine.

### Where a chat runs ("home")

- New field on `Session`: `home: Server | Pc { device_id }` (default for existing PC chats: the PC; for chats
  created on the server: the server).
- Only the home machine runs turns. A prompt for a PC chat arriving at the server is **forwarded** over the peer
  link if the PC is connected; otherwise it is **queued** on the server and the chat shows "waiting for PC".
- **Continue on server:** a button on a PC chat (phone or desktop) that moves its home to the server. The server's
  agent starts a new CLI session with the chat history as context (reuse the Continue Anywhere path). Queued
  prompts then run on the server.
- **Continue on PC:** the reverse, available when the PC is connected.
- If both sides added turns while cut off from each other, the timelines merge by time and a small divider notes
  where the chat continued on the other machine. No forks.
- **Running while cut off** (designer's call): `home` is a synced field (last writer wins), not a lock. The PC never
  blocks its own chats because the server is unreachable; your PC keeps working offline. After any merge that brought
  in turns from the other machine, the home machine drops that chat's `cli_session_id` and its next turn starts a
  fresh CLI session with the merged history as context, so no CLI session ever misses turns.
- **Per-machine fields** (designer's call): `repo_path`, `worktree_path`, `branch` and `cli_session_id` become a
  per-machine map (`locations: { pc: {...}, server: {...} }`), so moving a chat never overwrites the other machine's
  paths. "Continue on server" gives the chat a server folder `~/work/<short-chat-name>-<id8>` (empty, not a copy of
  the PC files); "Continue on PC" uses the PC paths it had before. Old sessions migrate by putting their current
  fields under `pc`.

### Imported chats (designer's call)

- Chats imported from other apps are synced like any other (text only; a one-time first sync of a few MB is fine),
  so the phone can read and continue them. RE-SYNC from the source app stays a PC-only action; it is a history
  rewrite and syncs by the epoch rule. The server lists them lazily the same way the PC does.

### Live relay

- While a PC chat runs, the PC pushes its live events (assistant/thinking deltas, timeline appends, approval
  requested/resolved, session updated) over the peer link; the server rebroadcasts them on its `/ws` to the phone.
- Gate decisions from the phone go to the server and are forwarded to the PC, which resolves the gate locally.
- STOP on a PC chat is forwarded the same way. HALT PC from the phone is forwarded to the PC.

### Phone app changes

- Each chat row and the chat view show where it runs: **SERVER** or **PC**, and "waiting for PC" when queued.
- "Continue on server" / "Continue on PC" in the chat view.
- New-chat sheet gets **Run on: Server / PC** (PC disabled when not connected).
- The connection dot keeps meaning "connected to the server"; a second small indicator shows whether the PC is
  online.

### Desktop app changes

- Settings → DEVICES: **Sync with server** (server URL, pairing code, status: connected / last synced / error).
- The chat list includes server chats, with the same SERVER/PC badge; sending to a server chat goes through the
  server.

### Linux server build

- A cargo feature (e.g. `desktop`, default on) gates `rfd`, `xcap` and `enigo`. The server builds
  `oxide-daemon` without it; those endpoints answer "not available on the server".
- Headless admin on the server: a CLI command to create pairing codes and show status, so the server needs no
  browser. (The owner web UI stays bound to 127.0.0.1 and is reachable only through an SSH tunnel if ever needed.)

### Server setup

- `deploy/server/setup.sh` (run once as root over SSH), idempotent:
  - updates the system, installs Tailscale and joins the tailnet (`tailscale up --ssh`);
  - firewall (ufw): deny all inbound on the public interface, allow everything on `tailscale0`; SSH only through
    Tailscale after setup is confirmed;
  - creates user `oxide`, installs build tools and Rust, clones the public repo, builds `oxide-daemon` without the
    `desktop` feature, installs the binary and `ui/`;
  - installs Node.js, Claude Code and Codex CLIs (the user logs in to each once, interactively);
  - installs a systemd unit (restart on failure, start on boot) and turns on Tailscale remote mode.
- `docs/SERVER.md`: the user-facing guide (Contabo order → SSH → setup script → logins → pair phone → connect PC).

## Success criteria

- PC off: the phone lists every chat, opens any of them, continues a PC chat on the server, starts a new server chat,
  approves gates on server chats.
- PC on: a message sent from the phone to a PC chat runs on the PC and streams to the phone, with working gates and
  STOP; the desktop shows server chats and their new messages within a few seconds.
- Turning the PC off and on mid-day loses and duplicates nothing.
- `nmap` of the server's public IP shows no open OXIDE ports.

## Left to the builder

- Exact wire format of the peer link and manifest; batching; how the persistent change log is stored (the existing
  in-memory event log is not enough for catch-up after downtime).
- Exact `OXIDE_HOME` and work-folder paths on the server.
- Whether the Linux binary is built on the server (simplest, chosen for v1) or by CI later.
- Test strategy (two daemons in one test process, as the existing remote tests do).
