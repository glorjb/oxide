//! Sandboxed file preview for the desktop UI.
//!
//! An `<iframe src>` cannot send the owner token, and that token must never appear in a URL.
//! So the UI asks (with normal auth) for a short-lived *preview token* bound to one chat's
//! folder; `/preview/f/{token}/{relative/path}` then serves files from that folder only.
//! Path-style URLs let an HTML mockup load the scripts and textures next to it. These routes
//! live outside `/api`, so the auth guard serves them on loopback only (the remote listener
//! refuses every non-phone path). HTML and SVG are served with a CSP `sandbox` and no network
//! access back to OXIDE; the UI page itself refuses to be framed, so a preview can't reach the
//! token by navigating its own frame.

use oxide_core::quiet::Quiet;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::AppState;

const IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone)]
struct Grant {
    root: PathBuf,
    cache: PathBuf,
    last_used: Instant,
}

fn grants() -> &'static Mutex<HashMap<String, Grant>> {
    static G: OnceLock<Mutex<HashMap<String, Grant>>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Looks up a live grant and refreshes its idle timer; expired grants are dropped.
fn take_grant(token: &str) -> Option<Grant> {
    let mut g = grants().lock().ok()?;
    let now = Instant::now();
    g.retain(|_, v| now.duration_since(v.last_used) < IDLE_TTL);
    let grant = g.get_mut(token)?;
    grant.last_used = now;
    Some(grant.clone())
}

fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn json_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

/// The folder a chat works in: its worktree when it has one, else its repo.
async fn chat_root(st: &AppState, session: Uuid) -> Result<PathBuf, Box<Response>> {
    let s = st
        .engine
        .get_session(session)
        .await
        .map_err(|e| Box::new(json_err(StatusCode::NOT_FOUND, e.to_string())))?;
    if !st.engine.is_local_home(&s) {
        return Err(Box::new(json_err(StatusCode::BAD_REQUEST, "Preview works for chats that run on this PC")));
    }
    let dir = s
        .worktree_path
        .as_deref()
        .filter(|p| FsPath::new(p).is_dir())
        .unwrap_or(&s.repo_path);
    std::fs::canonicalize(dir).map_err(|_| Box::new(json_err(StatusCode::BAD_REQUEST, "This chat's folder does not exist")))
}

#[derive(Deserialize)]
pub struct TokenBody {
    session: Uuid,
}

/// `POST /api/preview/token` → `{ token, base, root }`.
pub async fn mint(State(st): State<AppState>, Json(b): Json<TokenBody>) -> Response {
    let root = match chat_root(&st, b.session).await {
        Ok(r) => r,
        Err(e) => return *e,
    };
    let cache = oxide_core::extensions::default_oxide_home().join("preview-cache");
    let token = new_token();
    if let Ok(mut g) = grants().lock() {
        g.insert(token.clone(), Grant { root: root.clone(), cache, last_used: Instant::now() });
    }
    Json(serde_json::json!({
        "token": token,
        "base": format!("/preview/f/{token}/"),
        "root": root.display().to_string(),
    }))
    .into_response()
}

/// Resolves `rel` inside `root`, refusing anything that escapes it (`..`, absolute paths,
/// symlinks or junctions pointing outside).
pub fn contained(root: &FsPath, rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    if rel.split('/').any(|seg| seg == "..") || rel.starts_with('/') || rel.contains(':') {
        return None;
    }
    let full = std::fs::canonicalize(root.join(&rel)).ok()?;
    let root = std::fs::canonicalize(root).ok()?;
    full.starts_with(&root).then_some(full)
}

fn content_type(path: &FsPath) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("pdf") => "application/pdf",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        Some("glb") => "model/gltf-binary",
        Some("gltf") => "model/gltf+json",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("csv" | "md" | "txt" | "log" | "toml" | "yaml" | "yml" | "rs" | "py" | "ts") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Headers every preview response carries. Documents run in an opaque, sandboxed origin with
/// no way to call back into OXIDE; PDFs are left unsandboxed because Chromium's PDF viewer
/// refuses to run in a sandbox (a PDF can't script the page either way).
fn preview_response(bytes: Vec<u8>, ctype: &'static str) -> Response {
    let mut res = Response::new(Body::from(bytes));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if ctype != "application/pdf" {
        // Sandboxed pages have the opaque origin "null"; this lets their own module scripts load.
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("null"));
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "sandbox allow-scripts; default-src 'self' data: blob: https:; script-src 'self' 'unsafe-inline' 'unsafe-eval' https: blob:; style-src 'self' 'unsafe-inline' https:; connect-src 'none'; frame-ancestors 'self'; form-action 'none'",
            ),
        );
    }
    res
}

async fn serve(path: PathBuf) -> Response {
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) if m.is_file() => m,
        _ => return json_err(StatusCode::NOT_FOUND, "file not found"),
    };
    if meta.len() > MAX_BYTES {
        return json_err(StatusCode::PAYLOAD_TOO_LARGE, "file is too large to preview (over 50 MB)");
    }
    match tokio::fs::read(&path).await {
        Ok(bytes) => preview_response(bytes, content_type(&path)),
        Err(_) => json_err(StatusCode::NOT_FOUND, "file not found"),
    }
}

/// `GET /preview/f/{token}/{*path}`: a file inside the chat's folder.
pub async fn file(Path((token, rel)): Path<(String, String)>) -> Response {
    let Some(grant) = take_grant(&token) else {
        return json_err(StatusCode::FORBIDDEN, "preview link expired; reopen the preview");
    };
    match contained(&grant.root, &rel) {
        Some(p) => serve(p).await,
        None => json_err(StatusCode::FORBIDDEN, "outside this chat's folder"),
    }
}

/// `GET /preview/c/{token}/{name}`: a converted PDF from the preview cache.
pub async fn cached(Path((token, name)): Path<(String, String)>) -> Response {
    let Some(grant) = take_grant(&token) else {
        return json_err(StatusCode::FORBIDDEN, "preview link expired; reopen the preview");
    };
    if !name.ends_with(".pdf") || name.contains(['/', '\\']) || name.contains("..") {
        return json_err(StatusCode::FORBIDDEN, "bad name");
    }
    serve(grant.cache.join(name)).await
}

/* ---------- Office → PDF through LibreOffice (optional) ---------- */

pub fn find_soffice() -> Option<PathBuf> {
    if let Some(p) = oxide_core::drivers::resolve_cli_binary("soffice") {
        return Some(p);
    }
    let candidates = [
        r"C:\Program Files\LibreOffice\program\soffice.exe",
        r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
        "/usr/bin/soffice",
        "/usr/bin/libreoffice",
        "/Applications/LibreOffice.app/Contents/MacOS/soffice",
    ];
    candidates.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn convert_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Cache key: path + modified time + size, so an edited file converts again.
pub fn cache_name(path: &FsPath, meta: &std::fs::Metadata) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).hash(&mut h);
    format!("{:016x}.pdf", h.finish())
}

#[derive(Deserialize)]
pub struct ConvertBody {
    token: String,
    path: String,
}

/// `POST /api/preview/convert {token, path}` → `{ url }` of a PDF rendering.
pub async fn convert(Json(b): Json<ConvertBody>) -> Response {
    let Some(grant) = take_grant(&b.token) else {
        return json_err(StatusCode::FORBIDDEN, "preview link expired; reopen the preview");
    };
    let Some(src) = contained(&grant.root, &b.path) else {
        return json_err(StatusCode::FORBIDDEN, "outside this chat's folder");
    };
    let Ok(meta) = std::fs::metadata(&src) else {
        return json_err(StatusCode::NOT_FOUND, "file not found");
    };
    let name = cache_name(&src, &meta);
    let url = format!("/preview/c/{}/{}", b.token, name);
    if grant.cache.join(&name).is_file() {
        return Json(serde_json::json!({ "url": url })).into_response();
    }
    let Some(soffice) = find_soffice() else {
        return json_err(StatusCode::NOT_IMPLEMENTED, "Install LibreOffice to preview Office files");
    };
    let _one_at_a_time = convert_lock().lock().await;
    let work = grant.cache.join(format!("work-{}", Uuid::new_v4().simple()));
    if std::fs::create_dir_all(&work).is_err() {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "could not create the preview cache");
    }
    // A private LibreOffice profile, so a running LibreOffice window doesn't block conversion.
    let profile = grant.cache.join("lo-profile");
    let profile_url = format!("file:///{}", profile.display().to_string().replace('\\', "/").trim_start_matches('/'));
    let run = tokio::process::Command::new(&soffice).quiet()
        .arg(format!("-env:UserInstallation={profile_url}"))
        .args(["--headless", "--norestore", "--convert-to", "pdf", "--outdir"])
        .arg(&work)
        .arg(&src)
        .kill_on_drop(true)
        .output();
    let result = tokio::time::timeout(Duration::from_secs(60), run).await;
    let produced = std::fs::read_dir(&work)
        .ok()
        .and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "pdf")));
    let out = match (result, produced) {
        (Ok(Ok(_)), Some(pdf)) => std::fs::rename(&pdf, grant.cache.join(&name))
            .map(|_| Json(serde_json::json!({ "url": url })).into_response())
            .unwrap_or_else(|_| json_err(StatusCode::INTERNAL_SERVER_ERROR, "could not store the converted file")),
        (Err(_), _) => json_err(StatusCode::GATEWAY_TIMEOUT, "LibreOffice took longer than 60 s"),
        _ => json_err(StatusCode::UNPROCESSABLE_ENTITY, "LibreOffice could not convert this file"),
    };
    let _ = std::fs::remove_dir_all(&work);
    out
}

/* ---------- Open with the default app ---------- */

/// Only documents, images and media: never anything Windows would run as a program.
pub fn openable(path: &FsPath) -> bool {
    const OK: &[&str] = &[
        "pdf", "docx", "doc", "pptx", "ppt", "xlsx", "xls", "csv", "odt", "odp", "ods", "rtf", "txt", "md",
        "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "mp3", "wav", "mp4", "webm", "glb", "gltf",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OK.contains(&e.to_ascii_lowercase().as_str()))
}

#[derive(Deserialize)]
pub struct OpenBody {
    token: String,
    path: String,
}

/// `POST /api/preview/open {token, path}`: opens a file of the chat's folder in its default app.
pub async fn open_default(Json(b): Json<OpenBody>) -> Response {
    let Some(grant) = take_grant(&b.token) else {
        return json_err(StatusCode::FORBIDDEN, "preview link expired; reopen the preview");
    };
    let Some(file) = contained(&grant.root, &b.path).filter(|p| p.is_file()) else {
        return json_err(StatusCode::FORBIDDEN, "outside this chat's folder");
    };
    if !openable(&file) {
        return json_err(StatusCode::BAD_REQUEST, "OXIDE only opens documents, images and media this way");
    }
    let spawned = if cfg!(windows) {
        std::process::Command::new("explorer.exe").arg(&file).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(&file).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(&file).spawn()
    };
    match spawned {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/* ---------- Mermaid diagrams ---------- */

/// `GET /preview/mermaid`: a sandboxed page that draws one Mermaid diagram sent to it with
/// `postMessage`. Mermaid runs only inside this sandbox, never in the page that holds the
/// owner token.
///
/// The library is written into the page rather than linked, so the frame needs no request of
/// its own: some browsers refuse those from a sandboxed page.
pub async fn mermaid_host(State(st): State<AppState>) -> Response {
    let lib = crate::ui::find(st.ui_dir.as_deref(), "vendor/mermaid/mermaid.min.js").unwrap_or_default();
    // Only a closing tag could end the inline script early.
    let lib = String::from_utf8_lossy(&lib).replace("</script", "<\\/script");
    let page = MERMAID_HOST.replacen("/*library*/", &lib, 1);
    preview_response(page.into_bytes(), "text/html; charset=utf-8")
}

const MERMAID_HOST: &str = r#"<!DOCTYPE html><html><head><meta charset="utf-8"></head><body>
<script>/*library*/</script>
<script>
const post = (m) => parent.postMessage(Object.assign({ oxideMermaid: true }, m), '*');
const mermaid = window.mermaid;
let n = 0;
window.addEventListener('message', async (ev) => {
  const m = ev.data || {};
  if (!mermaid || !m.code || !m.id) return;
  const t = m.theme || {};
  const vars = { primaryColor: t.card, primaryTextColor: t.fg, primaryBorderColor: t.primary, lineColor: t.muted,
      secondaryColor: t.bg, tertiaryColor: t.card, background: 'transparent', mainBkg: t.card, nodeBorder: t.primary,
      clusterBkg: t.bg, clusterBorder: t.border, textColor: t.fg, titleColor: t.fg, edgeLabelBackground: t.bg,
      actorBkg: t.card, actorBorder: t.primary, actorTextColor: t.fg, signalColor: t.fg, signalTextColor: t.fg,
      noteBkgColor: t.bg, noteTextColor: t.fg, noteBorderColor: t.border, labelTextColor: t.fg };
  // Mermaid's colour maths never finishes on an empty colour: leave those to its defaults.
  for (const k of Object.keys(vars)) if (!vars[k]) delete vars[k];
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: 'base', fontFamily: t.font || 'sans-serif',
    flowchart: { htmlLabels: false }, class: { htmlLabels: false }, themeVariables: vars });
  try {
    const { svg } = await mermaid.render('m' + (++n), m.code);
    post({ id: m.id, svg });
  } catch (err) {
    post({ id: m.id, error: String(err && err.message || err).slice(0, 400) });
  }
});
post(mermaid ? { ready: true } : { ready: false, error: 'The diagram renderer did not load' });
</script></body></html>"#;

/* ---------- What this PC can preview and generate ---------- */

/// `GET /api/preview/capabilities`: LibreOffice, Python and the document libraries.
pub async fn capabilities() -> Response {
    let libreoffice = find_soffice().is_some();
    let python = ["python", "python3", "py"].iter().find_map(|b| oxide_core::drivers::resolve_cli_binary(b));
    let mut version = None;
    let mut libs = serde_json::Map::new();
    if let Some(py) = &python {
        let script = "import importlib.util as u, sys\nprint(sys.version.split()[0])\nfor m in ['docx','pptx','openpyxl','reportlab']: print(m, u.find_spec(m) is not None)";
        let run = tokio::process::Command::new(py).quiet().args(["-c", script]).kill_on_drop(true).output();
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), run).await {
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let mut lines = text.lines();
            version = lines.next().map(str::to_string);
            for l in lines {
                if let Some((m, ok)) = l.split_once(' ') {
                    libs.insert(m.to_string(), serde_json::json!(ok.trim() == "True"));
                }
            }
        }
    }
    Json(serde_json::json!({
        "libreoffice": libreoffice,
        "python": version.is_some(),
        "python_version": version,
        "python_libs": libs,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containment_refuses_escapes() {
        let root = std::env::temp_dir().join(format!("oxide-prev-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub")).expect("test setup");
        std::fs::write(root.join("sub/a.html"), "<p>hi</p>").expect("test setup");
        assert!(contained(&root, "sub/a.html").is_some());
        assert!(contained(&root, "sub\\a.html").is_some());
        assert!(contained(&root, "../secret.txt").is_none());
        assert!(contained(&root, "sub/../../x").is_none());
        assert!(contained(&root, "/etc/passwd").is_none());
        assert!(contained(&root, "C:/Windows/win.ini").is_none());
        assert!(contained(&root, "missing.html").is_none());
    }

    #[test]
    fn html_is_sandboxed_and_pdf_is_not() {
        let html = preview_response(b"x".to_vec(), content_type(FsPath::new("a.HTML")));
        let csp = html.headers().get(header::CONTENT_SECURITY_POLICY).expect("test setup").to_str().expect("test setup");
        assert!(csp.starts_with("sandbox allow-scripts"));
        assert!(csp.contains("connect-src 'none'"));
        assert!(!csp.contains("allow-same-origin"));
        let pdf = preview_response(b"x".to_vec(), content_type(FsPath::new("a.pdf")));
        assert!(pdf.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
        assert_eq!(pdf.headers().get(header::X_CONTENT_TYPE_OPTIONS).expect("test setup"), "nosniff");
    }

    #[test]
    fn only_documents_open_in_the_default_app() {
        assert!(openable(FsPath::new("report.DOCX")));
        assert!(openable(FsPath::new("chart.png")));
        for bad in ["run.exe", "x.bat", "x.cmd", "x.ps1", "x.js", "x.lnk", "x.html", "noext"] {
            assert!(!openable(FsPath::new(bad)), "{bad}");
        }
    }

    #[test]
    fn cache_name_changes_with_the_file() {
        let p = std::env::temp_dir().join(format!("oxide-prev-cache-{}.docx", std::process::id()));
        std::fs::write(&p, "one").expect("test setup");
        let a = cache_name(&p, &std::fs::metadata(&p).expect("test setup"));
        std::fs::write(&p, "two two").expect("test setup");
        let b = cache_name(&p, &std::fs::metadata(&p).expect("test setup"));
        assert_ne!(a, b);
        assert!(a.ends_with(".pdf"));
    }

    #[test]
    fn grants_expire_and_unknown_tokens_fail() {
        assert!(take_grant("nope").is_none());
        let t = new_token();
        grants().lock().expect("test setup").insert(
            t.clone(),
            Grant { root: std::env::temp_dir(), cache: std::env::temp_dir(), last_used: Instant::now() - IDLE_TTL - Duration::from_secs(1) },
        );
        assert!(take_grant(&t).is_none());
    }
}
