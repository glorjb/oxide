#!/usr/bin/env bash
# Sets up OXIDE on a fresh Ubuntu 24.04 server (run as root). Safe to run again:
# it updates the code, rebuilds and restarts. Nothing is opened to the internet:
# OXIDE is reachable only over Tailscale. Guide: docs/SERVER.md.
#
#   OXIDE_BRANCH=main   git branch to build (default: main)
#   OXIDE_YES=1         do not ask before turning on the firewall
set -euo pipefail

REPO=https://github.com/glorjb/oxide
BRANCH=${OXIDE_BRANCH:-main}
APP_USER=oxide
APP_HOME=/home/$APP_USER
SRC=$APP_HOME/oxide
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

say() { printf '\n\033[1;33m== %s\033[0m\n' "$*"; }
as_app() { sudo -u "$APP_USER" -H bash -lc "$1"; }

[ "$(id -u)" -eq 0 ] || { echo "Run this as root (sudo bash setup.sh)." >&2; exit 1; }
. /etc/os-release
[ "${ID:-}" = ubuntu ] || echo "Warning: written for Ubuntu 24.04; this is ${PRETTY_NAME:-unknown}."

say "System updates"
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get upgrade -y
apt-get install -y build-essential pkg-config git curl ca-certificates ufw sudo

say "Tailscale"
if ! command -v tailscale >/dev/null; then
  curl -fsSL https://tailscale.com/install.sh | sh
fi
# Lets OXIDE (running as $APP_USER) fetch its HTTPS certificate with `tailscale cert`, and
# nothing else (an operator could reconfigure Tailscale). tailscaled reads this at start, so it
# restarts only when the line is new, which is before `tailscale up` on a first run.
if ! grep -qx "TS_PERMIT_CERT_UID=$APP_USER" /etc/default/tailscaled 2>/dev/null; then
  sed -i '/^TS_PERMIT_CERT_UID=/d' /etc/default/tailscaled 2>/dev/null || true
  echo "TS_PERMIT_CERT_UID=$APP_USER" >> /etc/default/tailscaled
  systemctl restart tailscaled
  sleep 2
fi
if ! tailscale status >/dev/null 2>&1; then
  echo "Log in to Tailscale with the link below (same account as your PC and phone)."
  tailscale up --ssh --hostname oxide-server
fi
tailscale status >/dev/null 2>&1 || { echo "Tailscale is not connected; stopping before the firewall." >&2; exit 1; }

say "Firewall: only Tailscale gets in"
if ! ufw status | grep -q "Status: active"; then
  echo "After this, the server is reachable ONLY through Tailscale (ssh root@oxide-server)."
  echo "If you are connected through the public IP, check first from your PC that"
  echo "'ssh root@oxide-server' works. The Contabo VNC console always works as a way back in."
  if [ "${OXIDE_YES:-}" != 1 ]; then
    read -r -p "Turn on the firewall now? [y/N] " ok
    [ "$ok" = y ] || [ "$ok" = Y ] || { echo "Stopped. Re-run when ready."; exit 1; }
  fi
fi
ufw default deny incoming
ufw default allow outgoing
ufw allow in on tailscale0
ufw --force enable

say "User $APP_USER"
id "$APP_USER" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$APP_USER"

say "Rust"
as_app 'command -v cargo >/dev/null || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal'

say "OXIDE source ($BRANCH)"
if [ -d "$SRC/.git" ]; then
  as_app "cd '$SRC' && git fetch --quiet origin && git checkout --quiet '$BRANCH' && git pull --ff-only --quiet origin '$BRANCH'"
else
  as_app "git clone --quiet --branch '$BRANCH' '$REPO' '$SRC'"
fi

say "Build (a few minutes the first time)"
as_app "cd '$SRC' && cargo build --release -p oxide-daemon -p oxide-cli --no-default-features"
ln -sf "$SRC/target/release/ox" /usr/local/bin/ox

say "Node.js 22 and the agent CLIs"
if ! node --version 2>/dev/null | grep -q '^v22\.'; then
  curl -fsSL https://deb.nodesource.com/setup_22.x | bash -
  apt-get install -y nodejs
fi
npm install -g --silent @anthropic-ai/claude-code @openai/codex

say "Service"
install -m 0644 "$HERE/oxide.service" /etc/systemd/system/oxide.service 2>/dev/null \
  || install -m 0644 "$SRC/deploy/server/oxide.service" /etc/systemd/system/oxide.service
systemctl daemon-reload
systemctl enable oxide >/dev/null
systemctl restart oxide
# Any HTTP answer means it is up (the API itself wants a token, so a 401 counts).
up() { [ "$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:4096/api/health)" != 000 ]; }
for _ in $(seq 1 30); do
  up && break
  sleep 1
done
up || { echo "OXIDE did not start: journalctl -u oxide -n 50" >&2; exit 1; }

say "Remote access over Tailscale"
as_app "ox remote tailscale"

cat <<NEXT

OXIDE is running on this server.

Next steps:
  1. Log in to the agents as $APP_USER (each opens a link to sign in):
       sudo -iu $APP_USER claude
       sudo -iu $APP_USER codex
  2. Pair your phone:   sudo -iu $APP_USER ox pair --scope chat   (scan the QR code)
  3. Connect your PC:   sudo -iu $APP_USER ox pair --scope peer
     then on the PC: OXIDE → Settings → Phone and server → Always-on server,
     address https://oxide-server.<your-tailnet>.ts.net:4100 and the code.

Update later: run this script again (OXIDE_BRANCH=<branch> to pick a branch).
NEXT
