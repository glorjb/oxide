use oxide_protocol::{
    DriverKind, ExtensionsCatalog, ExternalAgentProfile, ExternalColorScheme, ExternalSkill,
    ExternalTheme,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tracing::warn;

#[derive(Deserialize)]
struct RawThemeFile {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "default_backdrop")]
    backdrop: String,
    #[serde(default)]
    schemes: Vec<ExternalColorScheme>,
}

fn default_backdrop() -> String {
    "auto".into()
}

#[derive(Deserialize)]
struct RawAgentFile {
    id: String,
    name: String,
    #[serde(default = "default_driver")]
    driver: DriverKind,
    #[serde(default = "default_model")]
    model: String,
    #[serde(default)]
    system_prompt: String,
}

fn default_driver() -> DriverKind {
    DriverKind::ClaudeCli
}

fn default_model() -> String {
    "default".into()
}

/// Resolves the default `~/.oxide` directory across Windows, macOS, and Linux.
pub fn default_oxide_home() -> PathBuf {
    if let Ok(custom) = std::env::var("OXIDE_HOME") {
        return PathBuf::from(custom);
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".oxide");
    }
    PathBuf::from(".oxide")
}

/// Fault-tolerant scanner for `~/.oxide/{themes,skills,agents}`.
/// Malformed user files are logged and skipped so a broken external theme never crashes OXIDE.
pub fn load_extensions(root: &Path) -> ExtensionsCatalog {
    let themes = load_themes(&root.join("themes"));
    let skills = load_skills(&root.join("skills"));
    let agents = load_agents(&root.join("agents"));

    ExtensionsCatalog {
        root_dir: root.display().to_string(),
        themes,
        skills,
        agents,
    }
}

fn load_themes(dir: &Path) -> Vec<ExternalTheme> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        match std::fs::read_to_string(&path).and_then(|raw| {
            toml::from_str::<RawThemeFile>(&raw)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok(t) => out.push(ExternalTheme {
                id: t.id,
                name: t.name,
                description: t.description,
                backdrop: t.backdrop,
                schemes: t.schemes,
            }),
            Err(e) => warn!("skipping invalid external theme {}: {e}", path.display()),
        }
    }
    out
}

fn load_skills(dir: &Path) -> Vec<ExternalSkill> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let skill_md = entry.path().join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().to_string();
        let content = std::fs::read_to_string(&skill_md).unwrap_or_default();
        let desc = content
            .lines()
            .find(|l| l.starts_with("description:"))
            .map(|l| l.trim_start_matches("description:").trim().to_string())
            .unwrap_or_else(|| "Custom OXIDE skill".into());
        out.push(ExternalSkill {
            id: id.clone(),
            name: id,
            description: desc,
            path: skill_md.display().to_string(),
        });
    }
    out
}

fn load_agents(dir: &Path) -> Vec<ExternalAgentProfile> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        match std::fs::read_to_string(&path).and_then(|raw| {
            toml::from_str::<RawAgentFile>(&raw)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok(a) => out.push(ExternalAgentProfile {
                id: a.id,
                name: a.name,
                driver: a.driver,
                model: a.model,
                system_prompt: a.system_prompt,
            }),
            Err(e) => warn!("skipping invalid external agent {}: {e}", path.display()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gracefully_handles_missing_extensions_dir() {
        let missing = std::env::temp_dir().join("oxide_nonexistent_test_dir_999");
        let catalog = load_extensions(&missing);
        assert!(catalog.themes.is_empty());
        assert!(catalog.skills.is_empty());
        assert!(catalog.agents.is_empty());
    }
}
