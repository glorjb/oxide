//! The web UI. It is compiled into the program; `OXIDE_UI_DIR` serves it from a folder
//! instead, so a change shows up on reload while developing.

use crate::AppState;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

include!(concat!(env!("OUT_DIR"), "/ui_files.rs"));

/// What the desktop page may load and run: only its own files. Inline styles are allowed
/// because the terminal sets them; inline scripts never are.
const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' blob:; connect-src 'self'; \
    frame-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";

/// Finds a UI file by its path. Only plain names are accepted, so a request can never
/// climb out of the UI folder.
pub(crate) fn find(dir: Option<&Path>, name: &str) -> Option<Cow<'static, [u8]>> {
    let plain = !name.is_empty()
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
    if !plain {
        return None;
    }
    match dir {
        Some(dir) => std::fs::read(dir.join(name)).ok().map(Cow::Owned),
        None => FILES.iter().find(|(n, _)| *n == name).map(|(_, bytes)| Cow::Borrowed(*bytes)),
    }
}

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("json" | "webmanifest") => "application/json",
        _ => "text/plain; charset=utf-8",
    }
}

/// `GET /…`: any UI file.
pub async fn asset(State(st): State<AppState>, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // The phone app is a folder of its own: `/phone/` is its start page.
    let name = match path {
        "phone" => return Redirect::permanent("/phone/").into_response(),
        "phone/" => "phone/index.html",
        // Reachable only through `index`, which adds the token and the page policy.
        "index.html" => return StatusCode::NOT_FOUND.into_response(),
        other => other,
    };
    match find(st.ui_dir.as_deref(), name) {
        Some(bytes) => (
            [(header::CONTENT_TYPE, mime(name)), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")],
            bytes.into_owned(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `GET /`: the page with the per-launch API token injected as a `<meta>` tag.
/// Only same-origin loopback pages can read it: the auth guard refuses foreign
/// `Host`/`Origin` headers and no CORS headers are ever sent.
pub async fn index(State(st): State<AppState>, headers: HeaderMap) -> Response {
    // The remote listener must never hand out this page: it carries the owner token.
    if st.auth.is_remote() {
        return Redirect::temporary("/phone/").into_response();
    }
    // Nor may a frame load it (a sandboxed preview navigating itself here would read the token).
    if headers.get("sec-fetch-dest").is_some_and(|v| v != "document") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(page) = find(st.ui_dir.as_deref(), "index.html") else {
        return (StatusCode::NOT_FOUND, "index.html is missing from OXIDE_UI_DIR").into_response();
    };
    let meta = format!("<head>\n  <meta name=\"oxide-token\" content=\"{}\">", st.auth.token());
    (
        [
            (header::CONTENT_TYPE, mime("index.html")),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, PAGE_CSP),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        String::from_utf8_lossy(&page).replacen("<head>", &meta, 1),
    )
        .into_response()
}

/// `OXIDE_UI_DIR`, when set.
pub fn dir_from_env() -> Option<PathBuf> {
    std::env::var_os("OXIDE_UI_DIR").filter(|d| !d.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn everything_the_page_needs_is_built_in() {
        let page = String::from_utf8(find(None, "index.html").unwrap().into_owned()).unwrap();
        let mut todo = vec!["phone/index.html".to_string(), "vendor/mermaid/mermaid.min.js".into(), "vendor/xterm/xterm.js".into()];
        todo.extend(page.split('"').filter_map(|s| s.strip_prefix('/')).filter(|s| s.contains('.')).map(String::from));
        // Follow every module import from there.
        let mut seen = std::collections::HashSet::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let bytes = find(None, &name).unwrap_or_else(|| panic!("{name} is not built in"));
            if name.starts_with("js/") {
                let text = String::from_utf8(bytes.into_owned()).unwrap();
                todo.extend(text.split('\'').filter_map(|s| s.strip_prefix("./")).filter(|s| s.ends_with(".js")).map(|s| format!("js/{s}")));
            }
        }
        assert!(seen.len() > 20, "the walk found only {} files", seen.len());
        assert!(find(None, "package.json").is_none(), "development files stay out");
    }

    #[test]
    fn a_request_cannot_leave_the_ui_folder() {
        let ui = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui");
        for bad in ["../Cargo.toml", "js/../../Cargo.toml", "/etc/passwd", "C:/Windows/win.ini", "js\\main.js", "%2e%2e/Cargo.toml", "js//main.js", ""] {
            assert!(find(Some(&ui), bad).is_none(), "{bad} was served");
            assert!(find(None, bad).is_none(), "{bad} was served");
        }
        assert!(find(Some(&ui), "js/main.js").is_some());
    }
}
