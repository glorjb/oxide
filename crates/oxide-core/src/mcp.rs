//! OXIDE as an MCP server for the CLI drivers.
//!
//! Claude Code and Codex run as subprocesses, so they can't call OXIDE's tools directly the
//! way the API drivers' tool loop does. Instead each CLI turn gets OXIDE's MCP endpoint for
//! its chat (`/mcp/<chat id>` on the daemon) and a token derived from the daemon's secret
//! and the chat id. The token is checked by recomputing it, so nothing is stored, and the
//! endpoint refuses calls unless that chat has a turn running right now.

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The bearer token for one chat's MCP endpoint.
pub fn session_token(secret: &str, session_id: Uuid) -> String {
    let digest = Sha256::digest(format!("oxide-mcp:{secret}:{session_id}").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("oxm_{hex}")
}

/// A tool result in MCP form.
#[derive(Debug, Clone)]
pub struct McpToolResult {
    pub text: String,
    pub ok: bool,
    /// Base64 JPEG (from `pc_screenshot`).
    pub image_jpeg_b64: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_differ_per_chat_and_secret() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(session_token("s", a), session_token("s", a));
        assert_ne!(session_token("s", a), session_token("s", b));
        assert_ne!(session_token("s", a), session_token("t", a));
        assert!(session_token("s", a).starts_with("oxm_"));
    }
}
