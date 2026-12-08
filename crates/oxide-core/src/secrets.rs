//! API keys in the OS keychain (Windows Credential Manager, macOS Keychain) instead of the
//! SQLite database. Elsewhere, or if the keychain refuses, keys stay in the database as before.

/// Provider settings fields that hold secrets.
pub const SECRET_FIELDS: [&str; 3] = ["groq_api_key", "openai_api_key", "gemini_api_key"];

/// One keychain namespace per OXIDE home, so a test or second install never reads another's keys.
#[derive(Debug, Clone)]
pub struct Keychain {
    service: String,
}

impl Keychain {
    pub fn for_home(home: &std::path::Path) -> Self {
        Self { service: format!("oxide:{}", home.display()) }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn get(&self, name: &str) -> Option<String> {
        keyring::Entry::new(&self.service, name)
            .ok()?
            .get_password()
            .ok()
            .filter(|s| !s.is_empty())
    }

    /// Stores and reads back; true only if the key is really in the keychain.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn set(&self, name: &str, value: &str) -> bool {
        let Ok(entry) = keyring::Entry::new(&self.service, name) else { return false };
        entry.set_password(value).is_ok() && self.get(name).as_deref() == Some(value)
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn delete(&self, name: &str) {
        if let Ok(entry) = keyring::Entry::new(&self.service, name) {
            let _ = entry.delete_credential();
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn get(&self, _name: &str) -> Option<String> {
        None
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn set(&self, _name: &str, _value: &str) -> bool {
        false
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn delete(&self, _name: &str) {}
}

/// `sk-abcdef123456` → `••••••••3456`. Empty stays empty.
pub fn mask(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    let tail: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••••••{tail}")
}

/// True for a value the UI sent back unchanged from [`mask`].
pub fn is_masked(value: &str) -> bool {
    value.starts_with("••••")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking() {
        assert_eq!(mask(""), "");
        assert_eq!(mask("gsk_1234567890abcd"), "••••••••abcd");
        assert!(is_masked(&mask("abc")));
        assert!(!is_masked("gsk_new"));
    }

    #[test]
    #[ignore = "writes to the real OS keychain"]
    fn keychain_roundtrip() {
        let kc = Keychain::for_home(std::path::Path::new("oxide-keychain-test"));
        assert!(kc.set("test_key", "secret-123"));
        assert_eq!(kc.get("test_key").as_deref(), Some("secret-123"));
        kc.delete("test_key");
        assert_eq!(kc.get("test_key"), None);
    }
}
