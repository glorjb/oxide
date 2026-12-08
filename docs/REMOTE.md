# OXIDE remote protocol, v1

This is what a phone app or a web client talks to. Neither client exists yet; the daemon
side is complete and tested. Every type comes from `oxide-protocol`, so a client can reuse
them directly (Rust/Kotlin via JSON).

## 1. Reaching the PC

Settings → **07 / DEVICES & REMOTE** picks one mode:

| Mode | Binds | Who can connect |
|---|---|---|
| OFF (default) | nothing | only this PC (`127.0.0.1:4096`, the local UI) |
| TAILSCALE | the PC's Tailscale `100.x` address | the user's devices on their tailnet, from anywhere |
| LAN | all interfaces | devices on the same network |

The remote listener (default port **4100**) is separate from the local UI's port and:

- speaks **HTTPS only**, with a self-signed certificate created once in
  `~/.oxide/remote/cert.der`. Clients **pin its SHA-256 fingerprint** (from the QR code)
  instead of trusting a certificate authority;
- serves `/api/*` and `/ws` only. It never serves the UI page, which carries the owner token;
- accepts **device tokens only**. The owner token (local UI, `ox` CLI) is refused there.

## 2. Pairing

1. The owner clicks **+ CHAT ONLY** or **+ FULL ACCESS**. The PC shows a QR code containing:

   ```json
   {
     "v": 1,
     "app": "oxide",
     "urls": ["https://my-pc.tailnet.ts.net:4100", "https://100.101.102.103:4100"],
     "fp": "<sha-256 of the certificate, 64 hex chars>",
     "code": "NX69E5D9UG",
     "scope": "chat",
     "expires_at": 1796706480000
   }
   ```

   The code is 10 characters from `23456789ABCDEFGHJKMNPQRSTUVWXYZ` (shown as `NX69E-5D9UG`
   for typing), works **once**, and expires after **5 minutes**. Ten wrong codes in a minute
   lock pairing for that minute.

2. The device connects to the first URL that answers, checks that the certificate's
   fingerprint equals `fp`, and redeems the code. No token is needed for this call:

   ```http
   POST /api/pair
   { "code": "NX69E5D9UG", "device_name": "Pixel 9", "platform": "android" }
   ```

   ```json
   { "device": { "id": "…", "name": "Pixel 9", "platform": "android", "scope": "chat",
                 "created_at": 1796706200000, "last_seen": null },
     "token": "oxd_…",
     "boot_id": "…" }
   ```

3. The device stores the token (Android Keystore) and sends it on every request as
   `Authorization: Bearer oxd_…`, or `?token=oxd_…` on WebSockets. The PC keeps only its
   SHA-256 hash in `~/.oxide/devices.json`. Removing the device in Settings revokes it at once.

### Scopes

| | `chat` | `full` |
|---|---|---|
| Chats: list, open, create, prompt, stop, fork, retry, rewind | ✓ | ✓ |
| Approve / deny gates | ✓ | ✓ |
| Sync log, outbox, events socket | ✓ | ✓ |
| Usage, models, workspaces | ✓ | ✓ |
| HALT PC control | ✓ | ✓ |
| Terminals, files, shell, agent browser, PC input, import | | ✓ |
| Devices, remote settings, API keys | owner only | owner only |

## 3. Staying in sync

Every engine event gets a sequence number. A device remembers the last `seq` it handled and
asks for what it missed:

```http
GET /api/sync/events?since=1234&limit=500
```

```json
{ "boot_id": "…", "latest_seq": 1240, "reset": false,
  "events": [ { "seq": 1235, "ts": 1796706300000, "event": { "event": "timeline_appended", … } } ] }
```

- `reset: true`: `since` is older than the log (2000 events). Reload `GET /api/sessions`,
  then continue from `latest_seq`.
- A different `boot_id`: the daemon restarted and numbering started over. Same as a reset.
- Streaming text (`thinking_delta`, `assistant_delta`) is not logged; the finished turn
  arrives as `timeline_appended`. Session events carry the session without its timeline
  (`timeline_lazy: true`); fetch `GET /api/sessions/{id}` when the user opens it.
- While connected, `/ws` delivers the same events live (including streaming text).

## 4. Outbox: sending while offline

The device queues prompts while it can't reach the PC and sends them on reconnect:

```http
POST /api/outbox
{ "client_msg_id": "a1b2-…", "session_id": "…", "text": "run the tests", "attachments": [] }
```

`client_msg_id` is chosen by the device (a UUID). The PC delivers each id **once**; a retry
after a lost response answers `{ "status": "duplicate" }` instead of running it twice.
The last 1000 ids are remembered across restarts.

## 5. Notifications

Before an app exists: Settings → ntfy topic. The PC posts to `https://ntfy.sh/<topic>` (or
a self-hosted server) when a chat **needs approval**, **finishes**, **errors**, or when **PC
control is halted**. Only chat titles and gate kinds are sent, never prompts, commands or
code. Use a long random topic: ntfy topics are public to anyone who knows the name.

The future app can register its own push channel (FCM relay) the same way.

## 6. With the PC off

See "How the APK can work while the PC is off" in `ROADMAP.md`. In short: direct when the PC
is reachable; Wake-on-LAN through an always-on box; standalone chats on API keys stored on the
phone; and the outbox for anything that needs the PC (delivered on next contact). An optional
always-on Linux box running `oxide-daemon` can host the subscription CLIs.

## Endpoint summary

| Method | Path | Who |
|---|---|---|
| POST | `/api/pair` | anyone with a valid code |
| GET | `/api/devices` | owner |
| POST | `/api/devices/pair` `{scope}` | owner |
| DELETE | `/api/devices/{id}` | owner |
| GET / PUT | `/api/remote` | owner |
| GET | `/api/sync/events?since=&limit=` | owner, devices |
| POST | `/api/outbox` | owner, devices |
| GET | `/ws?token=` | owner, devices |
