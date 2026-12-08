//! Real terminals: each one is a shell in a pseudo-terminal (ConPTY on Windows), streamed
//! to the UI over a WebSocket.
//!
//! Output is kept in a bounded scrollback so a client that reconnects (a reload, a second
//! window, later the phone) sees recent output before the live stream.

use axum::extract::ws::{Message, WebSocket};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use uuid::Uuid;

/// Scrollback kept per terminal for clients that attach later.
const SCROLLBACK_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct TermInfo {
    pub id: Uuid,
    pub title: String,
    pub cwd: String,
    pub shell: String,
    pub alive: bool,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Deserialize)]
pub struct CreateTermRequest {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
}

/// What a client sends over the terminal socket (text frames). Binary frames are raw input.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

struct Term {
    info: Mutex<TermInfo>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    scrollback: Mutex<VecDeque<u8>>,
    /// Bytes of output ever produced (the scrollback keeps only the tail).
    written: AtomicU64,
    output: broadcast::Sender<Arc<[u8]>>,
}

#[derive(Default)]
pub struct TermManager {
    terms: Mutex<HashMap<Uuid, Arc<Term>>>,
    /// The terminal each chat's agent uses (via OXIDE's MCP `terminal_*` tools).
    chat_terms: Mutex<HashMap<Uuid, Uuid>>,
}

impl TermManager {
    pub fn list(&self) -> Vec<TermInfo> {
        let mut out: Vec<TermInfo> = self
            .lock()
            .values()
            .map(|t| t.info.lock().unwrap_or_else(|e| e.into_inner()).clone())
            .collect();
        out.sort_by(|a, b| a.title.cmp(&b.title));
        out
    }

    pub fn create(&self, req: CreateTermRequest) -> anyhow::Result<TermInfo> {
        let cols = req.cols.unwrap_or(100).clamp(20, 500);
        let rows = req.rows.unwrap_or(30).clamp(5, 200);
        let cwd = req
            .cwd
            .filter(|c| !c.trim().is_empty() && std::path::Path::new(c).is_dir())
            .or_else(|| std::env::current_dir().ok().map(|p| p.display().to_string()))
            .unwrap_or_else(|| ".".into());

        let pair = native_pty_system().openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let (shell, args) = default_shell();
        let mut cmd = CommandBuilder::new(&shell);
        cmd.args(&args);
        cmd.cwd(&cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("OXIDE_TERMINAL", "1");
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let id = Uuid::new_v4();
        let n = self.lock().len() + 1;
        let info = TermInfo {
            id,
            title: format!("{} {n}", shell_name(&shell)),
            cwd,
            shell: shell.clone(),
            alive: true,
            cols,
            rows,
        };
        let (tx, _) = broadcast::channel(512);
        let term = Arc::new(Term {
            info: Mutex::new(info.clone()),
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            scrollback: Mutex::new(VecDeque::new()),
            written: AtomicU64::new(0),
            output: tx,
        });

        // The PTY reader blocks, so it gets its own thread.
        let t = Arc::clone(&term);
        std::thread::Builder::new()
            .name(format!("pty-{id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunk: Arc<[u8]> = Arc::from(&buf[..n]);
                            let asks_cursor = chunk.windows(4).any(|w| w == CURSOR_QUERY);
                            {
                                let mut sb = t.scrollback.lock().unwrap_or_else(|e| e.into_inner());
                                // The cursor query is answered once, live; replaying it to a
                                // client that attaches later would type a stray reply.
                                let added = if asks_cursor {
                                    let kept = strip(&chunk, CURSOR_QUERY);
                                    sb.extend(kept.iter());
                                    kept.len()
                                } else {
                                    sb.extend(chunk.iter());
                                    n
                                };
                                let excess = sb.len().saturating_sub(SCROLLBACK_BYTES);
                                sb.drain(..excess);
                                t.written.fetch_add(added as u64, Ordering::SeqCst);
                            }
                            // ConPTY asks for the cursor position at startup and waits for
                            // the answer; a terminal UI replies, so reply when none is attached.
                            if asks_cursor && t.output.receiver_count() == 0 {
                                let mut w = t.writer.lock().unwrap_or_else(|e| e.into_inner());
                                let _ = w.write_all(b"\x1b[1;1R").and_then(|_| w.flush());
                            }
                            let _ = t.output.send(chunk);
                        }
                    }
                }
                t.info.lock().unwrap_or_else(|e| e.into_inner()).alive = false;
                let _ = t.output.send(Arc::from(&b"\r\n\x1b[2m[process exited]\x1b[0m\r\n"[..]));
            })?;

        self.lock().insert(id, term);
        Ok(info)
    }

    pub fn kill(&self, id: Uuid) -> bool {
        let Some(term) = self.lock().remove(&id) else {
            return false;
        };
        let _ = term.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        true
    }

    /// Writes input as if typed. Used by the socket and by `POST /api/term/{id}/input`.
    pub fn write(&self, id: Uuid, data: &[u8]) -> bool {
        let Some(term) = self.get(id) else { return false };
        let mut w = term.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(data).and_then(|_| w.flush()).is_ok()
    }

    pub fn resize(&self, id: Uuid, cols: u16, rows: u16) {
        let Some(term) = self.get(id) else { return };
        let (cols, rows) = (cols.clamp(20, 500), rows.clamp(5, 200));
        let _ = term.master.lock().unwrap_or_else(|e| e.into_inner()).resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        let mut info = term.info.lock().unwrap_or_else(|e| e.into_inner());
        info.cols = cols;
        info.rows = rows;
    }

    /// Recent output as text (ANSI codes included), for agents and tests.
    pub fn snapshot(&self, id: Uuid) -> Option<String> {
        let term = self.get(id)?;
        let sb = term.scrollback.lock().unwrap_or_else(|e| e.into_inner());
        Some(String::from_utf8_lossy(&sb.iter().copied().collect::<Vec<u8>>()).into_owned())
    }

    /// The chat's agent terminal, started in `cwd` the first time (or again if it exited).
    pub fn terminal_for_chat(&self, chat: Uuid, cwd: &str) -> anyhow::Result<Uuid> {
        let existing = self.chat_terms.lock().unwrap_or_else(|e| e.into_inner()).get(&chat).copied();
        if let Some(id) = existing
            && let Some(t) = self.get(id)
            && t.info.lock().unwrap_or_else(|e| e.into_inner()).alive
        {
            return Ok(id);
        }
        let info = self.create(CreateTermRequest { cwd: Some(cwd.to_string()), cols: Some(120), rows: Some(32) })?;
        if let Some(t) = self.get(info.id) {
            t.info.lock().unwrap_or_else(|e| e.into_inner()).title = format!("agent {}", &chat.to_string()[..6]);
        }
        self.chat_terms.lock().unwrap_or_else(|e| e.into_inner()).insert(chat, info.id);
        Ok(info.id)
    }

    /// The chat's agent terminal, if it has one.
    pub fn chat_terminal(&self, chat: Uuid) -> Option<Uuid> {
        self.chat_terms.lock().unwrap_or_else(|e| e.into_inner()).get(&chat).copied()
    }

    /// Total output bytes so far; pass to [`Self::output_since`] later.
    pub fn output_mark(&self, id: Uuid) -> u64 {
        self.get(id).map(|t| t.written.load(Ordering::SeqCst)).unwrap_or(0)
    }

    /// Output produced after `mark`, as text (what the scrollback still holds of it).
    pub fn output_since(&self, id: Uuid, mark: u64) -> String {
        let Some(t) = self.get(id) else { return String::new() };
        let new = t.written.load(Ordering::SeqCst).saturating_sub(mark) as usize;
        let sb = t.scrollback.lock().unwrap_or_else(|e| e.into_inner());
        let take = new.min(sb.len());
        let bytes: Vec<u8> = sb.iter().skip(sb.len() - take).copied().collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn exists(&self, id: Uuid) -> bool {
        self.get(id).is_some()
    }

    /// Serves one client: scrollback first, then live output; input and resizes back.
    pub async fn attach(self: Arc<Self>, id: Uuid, mut socket: WebSocket) {
        let Some(term) = self.get(id) else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };
        // Subscribe before copying the scrollback so nothing falls in between.
        let mut rx = term.output.subscribe();
        let backlog: Vec<u8> = term
            .scrollback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect();
        if !backlog.is_empty() && socket.send(Message::Binary(backlog.into())).await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                out = rx.recv() => match out {
                    Ok(chunk) => {
                        if socket.send(Message::Binary(chunk.to_vec().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Text(t))) => match serde_json::from_str::<ClientMsg>(&t) {
                        Ok(ClientMsg::Input { data }) => { self.write(id, data.as_bytes()); }
                        Ok(ClientMsg::Resize { cols, rows }) => self.resize(id, cols, rows),
                        Err(_) => {}
                    },
                    Some(Ok(Message::Binary(b))) => { self.write(id, &b); }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                },
            }
        }
    }

    fn get(&self, id: Uuid) -> Option<Arc<Term>> {
        self.lock().get(&id).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Arc<Term>>> {
        self.terms.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for TermManager {
    fn drop(&mut self) {
        for term in self.lock().values() {
            let _ = term.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
}

/// "Report cursor position" (DSR 6), sent by ConPTY when a shell starts.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";

fn strip(data: &[u8], seq: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i..].starts_with(seq) {
            i += seq.len();
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// PowerShell 7 if installed, else Windows PowerShell; `$SHELL` (or bash) elsewhere.
fn default_shell() -> (String, Vec<String>) {
    if cfg!(windows) {
        let shell = oxide_core::drivers::resolve_cli_binary("pwsh")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "powershell.exe".into());
        (shell, vec!["-NoLogo".into()])
    } else {
        (std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into()), vec!["-l".into()])
    }
}

fn shell_name(shell: &str) -> String {
    std::path::Path::new(shell)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "shell".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_runs_in_a_pty_and_keeps_scrollback() {
        let terms = TermManager::default();
        let info = terms
            .create(CreateTermRequest { cwd: None, cols: Some(80), rows: Some(24) })
            .expect("terminal starts");
        assert!(info.alive);
        assert!(terms.write(info.id, b"echo oxide-pty-ok\r"));
        // The typed command is echoed, then the shell prints its output: two occurrences.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut seen = String::new();
        while std::time::Instant::now() < deadline {
            seen = terms.snapshot(info.id).unwrap_or_default();
            if seen.matches("oxide-pty-").count() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert!(
            seen.matches("oxide-pty-").count() >= 2,
            "expected the typed command and its output, got: {seen:?}"
        );
        terms.resize(info.id, 120, 40);
        assert_eq!(terms.list()[0].cols, 120);
        assert!(terms.kill(info.id));
        assert!(terms.list().is_empty());
    }
}
