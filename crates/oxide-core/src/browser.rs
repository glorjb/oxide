//! The agent browser: a headless Edge/Chrome driven over the Chrome DevTools Protocol.
//!
//! It runs with its own profile under `~/.oxide/browser-profile`, never the person's
//! everyday browser profile, so agents do not see their logins or cookies. It starts on
//! first use and listens for DevTools only on 127.0.0.1.
//!
//! Agents reach it through the `browser_*` tools (gated like shell commands); people see
//! and steer it in the WEB tab through a JPEG screencast.

use crate::quiet::Quiet;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::error::{OxideError, OxideResult};

/// Fixed viewport, so coordinates from the screencast map 1:1 to page CSS pixels.
pub const VIEW_W: u32 = 1280;
pub const VIEW_H: u32 = 800;
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(15);
const READ_MAX_CHARS: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
pub struct BrowserState {
    pub running: bool,
    pub url: String,
    pub title: String,
    pub binary: Option<String>,
}

/// One screencast frame: base64 JPEG of the viewport.
#[derive(Debug, Clone)]
pub struct Frame {
    pub data: Arc<str>,
    pub width: u32,
    pub height: u32,
}

struct Cdp {
    out: mpsc::UnboundedSender<Message>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next_id: AtomicU64,
    events: broadcast::Sender<(String, Value)>,
    alive: AtomicBool,
    child: Mutex<Option<tokio::process::Child>>,
}

impl Cdp {
    async fn call(&self, method: &str, params: Value) -> OxideResult<Value> {
        if !self.alive.load(Ordering::SeqCst) {
            return Err(err("browser is not running"));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.out.send(Message::Text(msg.into())).is_err() {
            lock(&self.pending).remove(&id);
            return Err(err("browser connection closed"));
        }
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(err(&format!("{method}: {e}"))),
            Ok(Err(_)) => Err(err("browser connection closed")),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(err(&format!("{method} timed out")))
            }
        }
    }

    async fn eval(&self, expr: &str) -> OxideResult<Value> {
        let res = self
            .call(
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if let Some(ex) = res.get("exceptionDetails") {
            let text = ex
                .pointer("/exception/description")
                .or_else(|| ex.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("script error");
            return Err(err(text));
        }
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }
}

pub struct AgentBrowser {
    profile_dir: PathBuf,
    cdp: tokio::sync::Mutex<Option<Arc<Cdp>>>,
    frames: broadcast::Sender<Frame>,
    viewers: AtomicUsize,
    binary: Option<PathBuf>,
}

impl AgentBrowser {
    pub fn new(oxide_home: &Path) -> Self {
        let (frames, _) = broadcast::channel(4);
        Self {
            profile_dir: oxide_home.join("browser-profile"),
            cdp: tokio::sync::Mutex::new(None),
            frames,
            viewers: AtomicUsize::new(0),
            binary: find_browser(),
        }
    }

    pub fn binary(&self) -> Option<&Path> {
        self.binary.as_deref()
    }

    pub async fn state(&self) -> BrowserState {
        let binary = self.binary.as_ref().map(|b| b.display().to_string());
        let running = self.running().await;
        if !running {
            return BrowserState { running, url: String::new(), title: String::new(), binary };
        }
        let (url, title) = self.location().await.unwrap_or_default();
        BrowserState { running, url, title, binary }
    }

    pub async fn running(&self) -> bool {
        self.cdp.lock().await.as_ref().is_some_and(|c| c.alive.load(Ordering::SeqCst))
    }

    /// Opens a page and waits for it to load (up to 15 s). Returns (url, title).
    pub async fn navigate(&self, url: &str) -> OxideResult<(String, String)> {
        let url = normalize_url(url)?;
        let cdp = self.session().await?;
        let mut events = cdp.events.subscribe();
        let res = cdp.call("Page.navigate", json!({ "url": url })).await?;
        if let Some(e) = res.get("errorText").and_then(Value::as_str) {
            return Err(err(&format!("could not open {url}: {e}")));
        }
        let _ = tokio::time::timeout(LOAD_TIMEOUT, async {
            while let Ok((method, _)) = events.recv().await {
                if method == "Page.loadEventFired" {
                    break;
                }
            }
        })
        .await;
        self.location().await
    }

    /// The page's visible text, headed by its title and URL.
    pub async fn read_text(&self) -> OxideResult<String> {
        let cdp = self.session().await?;
        let v = cdp
            .eval("document.title + '\\n' + location.href + '\\n\\n' + (document.body ? document.body.innerText : '')")
            .await?;
        let text = v.as_str().unwrap_or_default();
        Ok(crate::import::truncate_chars(text, READ_MAX_CHARS))
    }

    /// Clicks an element found by CSS selector or, failing that, by its visible text.
    pub async fn click(&self, target: &str) -> OxideResult<String> {
        let cdp = self.session().await?;
        let found = cdp.eval(&find_element_js(target)).await?;
        let (Some(x), Some(y)) = (found.get("x").and_then(Value::as_f64), found.get("y").and_then(Value::as_f64)) else {
            return Err(err(&format!("no element matches {target:?}")));
        };
        mouse_click(&cdp, x, y).await?;
        let what = found.get("desc").and_then(Value::as_str).unwrap_or("element");
        Ok(format!("clicked {what}"))
    }

    /// Clicks viewport coordinates (CSS pixels in the 1280×800 view).
    pub async fn click_at(&self, x: f64, y: f64) -> OxideResult<()> {
        let cdp = self.session().await?;
        mouse_click(&cdp, x, y).await
    }

    /// Types into the focused element, or into `target` after clicking it.
    pub async fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> OxideResult<String> {
        if let Some(t) = target.filter(|t| !t.trim().is_empty()) {
            self.click(t).await?;
        }
        let cdp = self.session().await?;
        cdp.call("Input.insertText", json!({ "text": text })).await?;
        if submit {
            press_key(&cdp, "Enter").await?;
        }
        Ok(format!("typed {} characters{}", text.chars().count(), if submit { " and pressed Enter" } else { "" }))
    }

    pub async fn key(&self, key: &str) -> OxideResult<()> {
        let cdp = self.session().await?;
        press_key(&cdp, key).await
    }

    pub async fn scroll(&self, dy: f64) -> OxideResult<()> {
        let cdp = self.session().await?;
        cdp.call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseWheel", "x": VIEW_W / 2, "y": VIEW_H / 2, "deltaX": 0, "deltaY": dy }),
        )
        .await?;
        Ok(())
    }

    pub async fn history(&self, delta: i32) -> OxideResult<()> {
        let cdp = self.session().await?;
        let js = match delta {
            0 => "location.reload()".to_string(),
            d => format!("history.go({d})"),
        };
        cdp.eval(&js).await?;
        Ok(())
    }

    /// Stops the browser process. The next use starts a fresh one (same profile).
    pub async fn close(&self) {
        if let Some(cdp) = self.cdp.lock().await.take() {
            cdp.alive.store(false, Ordering::SeqCst);
            let child = lock(&cdp.child).take();
            if let Some(mut c) = child {
                let _ = c.kill().await;
            }
        }
    }

    /// A viewer joined: start streaming frames (the first viewer starts the screencast).
    pub async fn add_viewer(&self) -> OxideResult<broadcast::Receiver<Frame>> {
        let rx = self.frames.subscribe();
        if self.viewers.fetch_add(1, Ordering::SeqCst) == 0
            && let Some(cdp) = self.cdp.lock().await.clone()
        {
            start_screencast(&cdp).await?;
        }
        Ok(rx)
    }

    pub async fn remove_viewer(&self) {
        if self.viewers.fetch_sub(1, Ordering::SeqCst) == 1
            && let Some(cdp) = self.cdp.lock().await.clone()
        {
            let _ = cdp.call("Page.stopScreencast", json!({})).await;
        }
    }

    /// Starts the browser if needed (also when viewing, so the view is not blank).
    pub async fn ensure_started(&self) -> OxideResult<()> {
        self.session().await.map(|_| ())
    }

    async fn location(&self) -> OxideResult<(String, String)> {
        let cdp = self.session().await?;
        let v = cdp.eval("JSON.stringify([location.href, document.title])").await?;
        let pair: (String, String) =
            serde_json::from_str(v.as_str().unwrap_or("[\"\",\"\"]")).unwrap_or_default();
        Ok(pair)
    }

    async fn session(&self) -> OxideResult<Arc<Cdp>> {
        let mut guard = self.cdp.lock().await;
        if let Some(c) = guard.as_ref()
            && c.alive.load(Ordering::SeqCst)
        {
            return Ok(Arc::clone(c));
        }
        let cdp = self.launch().await?;
        if self.viewers.load(Ordering::SeqCst) > 0 {
            start_screencast(&cdp).await?;
        }
        *guard = Some(Arc::clone(&cdp));
        Ok(cdp)
    }

    async fn launch(&self) -> OxideResult<Arc<Cdp>> {
        let bin = self
            .binary
            .clone()
            .ok_or_else(|| err("no Edge or Chrome found (set OXIDE_BROWSER to a Chromium-based browser)"))?;
        std::fs::create_dir_all(&self.profile_dir)?;
        let port_file = self.profile_dir.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);

        let child = tokio::process::Command::new(&bin).quiet()
            .args([
                "--headless=new".to_string(),
                "--remote-debugging-port=0".to_string(),
                "--remote-debugging-address=127.0.0.1".to_string(),
                format!("--user-data-dir={}", self.profile_dir.display()),
                format!("--window-size={VIEW_W},{VIEW_H}"),
                "--no-first-run".to_string(),
                "--no-default-browser-check".to_string(),
                "--disable-extensions".to_string(),
                "--disable-sync".to_string(),
                "about:blank".to_string(),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| err(&format!("could not start {}: {e}", bin.display())))?;

        // The browser writes the port it picked to DevToolsActivePort.
        let mut port = None;
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&port_file)
                && let Some(p) = text.lines().next().and_then(|l| l.trim().parse::<u16>().ok())
            {
                port = Some(p);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let port = port.ok_or_else(|| err("browser started but did not open its DevTools port"))?;

        let http = reqwest::Client::new();
        let targets: Vec<Value> = http
            .get(format!("http://127.0.0.1:{port}/json/list"))
            .send()
            .await
            .map_err(|e| err(&e.to_string()))?
            .json()
            .await
            .map_err(|e| err(&e.to_string()))?;
        let ws_url = targets
            .iter()
            .find(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            .and_then(|t| t.get("webSocketDebuggerUrl").and_then(Value::as_str))
            .map(str::to_string)
            .ok_or_else(|| err("browser has no page to drive"))?;

        let (ws, _) = tokio_tungstenite::connect_async(ws_url.as_str())
            .await
            .map_err(|e| err(&format!("DevTools connection failed: {e}")))?;
        let (mut sink, mut stream) = ws.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
        let (events, _) = broadcast::channel(256);
        let cdp = Arc::new(Cdp {
            out: out_tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            events,
            alive: AtomicBool::new(true),
            child: Mutex::new(Some(child)),
        });

        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if sink.send(msg).await.is_err() {
                    break;
                }
            }
        });
        let reader = Arc::clone(&cdp);
        let frames = self.frames.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = lock(&reader.pending).remove(&id) {
                        let res = match v.get("error") {
                            Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("error").to_string()),
                            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        let _ = tx.send(res);
                    }
                } else if let Some(method) = v.get("method").and_then(Value::as_str) {
                    let params = v.get("params").cloned().unwrap_or(Value::Null);
                    if method == "Page.screencastFrame" {
                        // Acknowledge, or the browser stops sending frames.
                        if let Some(sid) = params.get("sessionId") {
                            let ack = json!({ "id": 0, "method": "Page.screencastFrameAck", "params": { "sessionId": sid } });
                            let _ = reader.out.send(Message::Text(ack.to_string().into()));
                        }
                        if let Some(data) = params.get("data").and_then(Value::as_str) {
                            let w = params.pointer("/metadata/deviceWidth").and_then(Value::as_f64).unwrap_or(VIEW_W as f64);
                            let h = params.pointer("/metadata/deviceHeight").and_then(Value::as_f64).unwrap_or(VIEW_H as f64);
                            let _ = frames.send(Frame { data: Arc::from(data), width: w as u32, height: h as u32 });
                        }
                    }
                    let _ = reader.events.send((method.to_string(), params));
                }
            }
            reader.alive.store(false, Ordering::SeqCst);
            for (_, tx) in lock(&reader.pending).drain() {
                let _ = tx.send(Err("browser connection closed".into()));
            }
        });

        cdp.call("Page.enable", json!({})).await?;
        cdp.call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": VIEW_W, "height": VIEW_H, "deviceScaleFactor": 1, "mobile": false }),
        )
        .await?;
        Ok(cdp)
    }
}

async fn start_screencast(cdp: &Cdp) -> OxideResult<()> {
    cdp.call(
        "Page.startScreencast",
        json!({ "format": "jpeg", "quality": 60, "maxWidth": VIEW_W, "maxHeight": VIEW_H, "everyNthFrame": 1 }),
    )
    .await
    .map(|_| ())
}

async fn mouse_click(cdp: &Cdp, x: f64, y: f64) -> OxideResult<()> {
    for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
        cdp.call(
            "Input.dispatchMouseEvent",
            json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }),
        )
        .await?;
    }
    Ok(())
}

async fn press_key(cdp: &Cdp, key: &str) -> OxideResult<()> {
    let (code, vk) = match key {
        "Enter" => ("Enter", 13),
        "Tab" => ("Tab", 9),
        "Backspace" => ("Backspace", 8),
        "Escape" => ("Escape", 27),
        "ArrowUp" => ("ArrowUp", 38),
        "ArrowDown" => ("ArrowDown", 40),
        "ArrowLeft" => ("ArrowLeft", 37),
        "ArrowRight" => ("ArrowRight", 39),
        "PageUp" => ("PageUp", 33),
        "PageDown" => ("PageDown", 34),
        "Delete" => ("Delete", 46),
        _ => return Err(err(&format!("unsupported key {key:?}"))),
    };
    let text = if key == "Enter" { "\r" } else { "" };
    cdp.call(
        "Input.dispatchKeyEvent",
        json!({ "type": "keyDown", "key": key, "code": code, "windowsVirtualKeyCode": vk, "text": text }),
    )
    .await?;
    cdp.call(
        "Input.dispatchKeyEvent",
        json!({ "type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk }),
    )
    .await?;
    Ok(())
}

/// JS that finds `target` (CSS selector, else visible text of a clickable element),
/// scrolls it into view and returns its centre in viewport coordinates.
fn find_element_js(target: &str) -> String {
    let t = serde_json::to_string(target).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const t = {t};
  let el = null;
  try {{ el = document.querySelector(t); }} catch (e) {{}}
  if (!el) {{
    const want = t.trim().toLowerCase();
    const cands = [...document.querySelectorAll('a,button,[role=button],input[type=submit],input[type=button],summary,label,[onclick]')];
    el = cands.find(e => (e.innerText || e.value || e.getAttribute('aria-label') || '').trim().toLowerCase() === want)
      || cands.find(e => (e.innerText || e.value || e.getAttribute('aria-label') || '').trim().toLowerCase().includes(want));
  }}
  if (!el) return null;
  el.scrollIntoView({{ block: 'center', inline: 'center' }});
  const r = el.getBoundingClientRect();
  const label = (el.innerText || el.value || el.getAttribute('aria-label') || el.tagName).trim().slice(0, 60);
  return {{ x: r.left + r.width / 2, y: r.top + r.height / 2, desc: el.tagName.toLowerCase() + ' "' + label + '"' }};
}})()"#
    )
}

/// Accepts http(s) and about:blank; adds https:// to bare hosts. Other schemes (file:,
/// javascript:, chrome:) are refused so a page cannot be used to read local files.
pub fn normalize_url(input: &str) -> OxideResult<String> {
    let s = input.trim();
    if s.is_empty() {
        return Err(err("empty URL"));
    }
    if s == "about:blank" {
        return Ok(s.into());
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(s.into());
    }
    if lower.contains("://") || lower.starts_with("javascript:") || lower.starts_with("file:") || lower.starts_with("data:") {
        return Err(err("only http and https pages can be opened"));
    }
    let local = lower.starts_with("localhost") || lower.starts_with("127.0.0.1") || lower.starts_with("[::1]");
    Ok(format!("{}{s}", if local { "http://" } else { "https://" }))
}

/// `OXIDE_BROWSER`, else Edge, else Chrome/Chromium in their usual places.
fn find_browser() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OXIDE_BROWSER")
        && Path::new(&p).exists()
    {
        return Some(PathBuf::from(p));
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Ok(b) = std::env::var(base) {
                let b = PathBuf::from(b);
                cands.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
                cands.push(b.join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        cands.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
        cands.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        cands.push("/Applications/Chromium.app/Contents/MacOS/Chromium".into());
    }
    if let Some(p) = cands.into_iter().find(|p| p.exists()) {
        return Some(p);
    }
    ["microsoft-edge", "google-chrome", "chromium", "chromium-browser", "chrome"]
        .into_iter()
        .find_map(crate::drivers::resolve_cli_binary)
}

fn err(msg: &str) -> OxideError {
    OxideError::InvalidInput(format!("browser: {msg}"))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_normalized_and_unsafe_schemes_refused() {
        assert_eq!(normalize_url("example.com").unwrap(), "https://example.com");
        assert_eq!(normalize_url("localhost:3000").unwrap(), "http://localhost:3000");
        assert_eq!(normalize_url("http://x.test/a").unwrap(), "http://x.test/a");
        assert_eq!(normalize_url("about:blank").unwrap(), "about:blank");
        assert!(normalize_url("file:///C:/Windows/win.ini").is_err());
        assert!(normalize_url("javascript:alert(1)").is_err());
        assert!(normalize_url("chrome://settings").is_err());
        assert!(normalize_url("  ").is_err());
    }

    /// Drives a real headless browser against a page served from memory.
    /// `cargo test -p oxide-core browser_live -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn browser_live() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /done") {
                        "<title>Done</title><p>clicked through</p>"
                    } else {
                        "<title>Start</title><h1>Hello OXIDE</h1><input id=q><a href=/done>Next page</a>"
                    };
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let dir = std::env::temp_dir().join(format!("oxide-browser-test-{}", std::process::id()));
        let b = AgentBrowser::new(&dir);
        let (url, title) = b.navigate(&format!("http://{addr}/")).await.expect("navigate");
        assert_eq!(title, "Start");
        assert!(url.starts_with("http://127.0.0.1"));
        assert!(b.read_text().await.unwrap().contains("Hello OXIDE"));
        b.type_text(Some("#q"), "abc", false).await.unwrap();
        let cdp = b.session().await.unwrap();
        assert_eq!(cdp.eval("document.querySelector('#q').value").await.unwrap(), "abc");
        b.click("Next page").await.unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(b.state().await.title, "Done");
        b.close().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
