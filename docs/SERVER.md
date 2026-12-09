# OXIDE on an always-on server

Your PC sleeps; a small Linux server doesn't. With OXIDE on a server, your phone always has
somewhere to send a message, and every chat stays the same on the PC, the server and the phone.

- **Server chats** run on the server, any time.
- **PC chats** run on the PC. While the PC is off, the server keeps your messages for them
  (`WAITING FOR PC`) and hands them over when it's back, or you press **Continue on server**.
- Nothing is opened to the internet. The server, PC and phone talk over Tailscale only.

Design notes: [`docs/superpowers/specs/2026-12-08-server-chat-sync-design.md`](superpowers/specs/2026-12-08-server-chat-sync-design.md).

## 1. Get a server

Any small Ubuntu 24.04 VPS works. On Contabo: **Cloud VPS 10**, image **Ubuntu 24.04**, no
add-ons (private networking isn't needed). Note the root password or SSH key you choose; you
keep it, OXIDE never asks for it.

## 2. First login and Tailscale

From the PC (PowerShell):

```powershell
ssh root@<server public IP>
```

Install Tailscale on the PC and the phone first if you haven't (same account on all three).
`setup.sh` installs it on the server and runs `tailscale up --ssh --hostname oxide-server`,
which prints a link to approve the server.

In the Tailscale admin console, turn on **MagicDNS** and **HTTPS certificates** (DNS page).
That gives the server a real `https://oxide-server.<tailnet>.ts.net` address with no
certificate warning.

## 3. Run the setup script

On the server, as root:

```bash
curl -fsSLO https://raw.githubusercontent.com/glorjb/oxide/main/deploy/server/setup.sh
curl -fsSLO https://raw.githubusercontent.com/glorjb/oxide/main/deploy/server/oxide.service
bash setup.sh
```

To build a branch other than `main`: `OXIDE_BRANCH=<branch> bash setup.sh`.

It updates Ubuntu, connects Tailscale, turns on the firewall (only Tailscale gets in; it asks
first), creates an `oxide` user, installs Rust, builds OXIDE without the desktop-only parts,
installs Node.js 22 with Claude Code and Codex, and starts the `oxide` service.

Before saying yes to the firewall, check from the PC that `ssh root@oxide-server` works. If you
ever lock yourself out, Contabo's VNC console still gets you in.

## 4. Log in to the agents

Each command shows a link; open it, sign in, done:

```bash
sudo -iu oxide claude
sudo -iu oxide codex
```

## 5. Pair the phone

```bash
sudo -iu oxide ox pair --scope chat
```

Scan the QR code with the phone camera. The phone app now talks to the server.

## 6. Connect the PC

```bash
sudo -iu oxide ox pair --scope peer
```

On the PC: OXIDE → Settings → **07 / DEVICES** → **SYNC WITH SERVER**. Address
`https://oxide-server.<tailnet>.ts.net:4100`, then the code, then **CONNECT**. Every chat now
shows **SERVER** or **PC**, and **CONTINUE ON SERVER / PC** moves one.

## Scheduled tasks

Scheduled tasks (the phone's menu → **SCHEDULED TASKS**, or Settings → `06 / GENERAL` on the PC)
are the same list on the PC and the server. Each one runs on one machine, shown as SERVER or PC:

- New tasks run on the **server**, so they keep running while the PC is off. Pick **PC** for a
  task that needs the PC's files or screen.
- A PC task that comes due while the PC is off is skipped, not run late. Its next run is the
  next time it comes due with the PC on.
- **RUN NOW** starts the task on its machine; the result opens as a `[SCHED]` chat.
- **Move to PC / server** changes where it runs. Both machines must be online, and the task
  starts in the new machine's default folder until moved back.
- While the PC is offline you can't change or delete its tasks from the phone; you can still
  change server tasks.
- Times such as `daily 09:00` are in the time zone of the device the task was made on (the
  server's own Europe/Berlin clock doesn't matter).

## Alerts

Push alerts ("needs approval", "finished", "error") go through the free ntfy app. Set the same
topic on the server and on the PC (Settings → `07 / DEVICES & REMOTE` → PHONE NOTIFICATIONS). While they are linked only the
server sends alerts, so each one arrives once; when the server can't be reached, the PC sends its
own. On the server:

```bash
ssh -t root@oxide-server sudo -iu oxide nano .oxide/remote.json
```

Set `"ntfy_topic": "<a long random name>"`, save, then restart OXIDE:

```bash
ssh root@oxide-server systemctl restart oxide
```

In the ntfy app on the phone, subscribe to the same topic. Anyone who knows the topic can read
the alert titles, so make it long and random.

## Updating

Run `bash setup.sh` again. It pulls, rebuilds and restarts.

## Check that nothing is public

From the PC, against the server's **public** IP (both should say `TcpTestSucceeded : False`):

```powershell
Test-NetConnection <server public IP> -Port 4096
```

```powershell
Test-NetConnection <server public IP> -Port 4100
```

## What doesn't work on the server

- PC control (screen, mouse, keyboard) and file dialogs: there is no screen. Those chats belong
  on the PC.
- Chats need their folders on the machine that runs them. A chat moved to the server works in
  `~/work/<chat>`; clone the repository there if it needs one.
- Logs: `journalctl -u oxide -f`.
