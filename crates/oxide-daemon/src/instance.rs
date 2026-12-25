//! One Oxide per data folder. A second start finds the first through `daemon.url` and
//! `daemon.token` and brings it to the front, so two engines never share a database.

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

static HAS_WINDOW: AtomicBool = AtomicBool::new(false);

/// Called by the desktop app once its window exists.
pub fn claim_window() {
    HAS_WINDOW.store(true, Ordering::Relaxed);
}
pub(crate) fn has_window() -> bool {
    HAS_WINDOW.load(Ordering::Relaxed)
}

/// An Oxide that already runs on this data folder.
#[derive(Debug)]
pub struct Running {
    pub url: String,
    /// False for a headless daemon, which a new window can attach to.
    pub has_window: bool,
    token: String,
}

fn client() -> Option<reqwest::Client> {
    // The daemon is on loopback; a system proxy must not see the request.
    // Windows keeps knocking on a closed port for two seconds, and `daemon.url` outlives the
    // engine it names, so without the short limit every start would wait that long.
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_millis(250))
        .timeout(Duration::from_secs(3))
        .build()
        .ok()
}

/// Looks for a running Oxide on `home`. Leftover files of one that crashed find nothing.
pub async fn find_running(home: &Path) -> Option<Running> {
    let read = |name: &str| std::fs::read_to_string(home.join(name)).ok().map(|s| s.trim().to_string());
    let (url, token) = (read("daemon.url")?, read("daemon.token")?);
    // The token goes nowhere but this machine, whatever the file says.
    if !url.starts_with("http://127.0.0.1:") {
        return None;
    }
    let res = client()?.get(format!("{url}/api/health")).bearer_auth(&token).send().await.ok()?;
    let health: serde_json::Value = res.error_for_status().ok()?.json().await.ok()?;
    (health["name"] == "oxide-daemon").then(|| Running { has_window: health["has_window"] == true, url, token })
}

impl Running {
    /// Asks the running app to show its window.
    pub async fn show(&self) -> bool {
        let Some(client) = client() else { return false };
        let sent = client.post(format!("{}/api/window/show", self.url)).bearer_auth(&self.token).send().await;
        sent.is_ok_and(|r| r.status().is_success())
    }
}
