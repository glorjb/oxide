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
    #[serde(default)]
    specialty: String,
    #[serde(default)]
    tagline: String,
    #[serde(default)]
    avatar: String,
    #[serde(default)]
    starters: Vec<String>,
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

pub(crate) fn load_agents(dir: &Path) -> Vec<ExternalAgentProfile> {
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
                specialty: a.specialty,
                tagline: a.tagline,
                avatar: a.avatar,
                starters: a.starters,
                builtin: false,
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

// ===== Slash commands: reusable prompts from Markdown files =====
//
// `~/.oxide/prompts/<name>.md` becomes `/<name>`. A project can add its own in
// `<repo>/.oxide/prompts/`, which win over the global ones with the same name. Claude Code's
// `~/.claude/commands/*.md` use the same format and are offered too.
//
// Format: optional front matter with `description:`, then the prompt. `$ARGUMENTS` is
// replaced by whatever follows the command; without it, the arguments are appended.

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct PromptCommand {
    pub name: String,
    pub description: String,
    pub body: String,
    /// "project", "oxide" or "claude".
    pub source: String,
    pub path: String,
}

const EXAMPLE_PROMPT: &str = "---\ndescription: Review the current changes for bugs\n---\nReview the uncommitted changes in this repository (git diff). List real bugs first, with file and line, then risky spots. Skip style nits.\n\nFocus: $ARGUMENTS\n";

pub fn load_prompts(oxide_home: &Path, repo: Option<&Path>, claude_home: Option<&Path>) -> Vec<PromptCommand> {
    let global = oxide_home.join("prompts");
    if !global.exists() && std::fs::create_dir_all(&global).is_ok() {
        // First run: one example so the folder explains itself.
        let _ = std::fs::write(global.join("review.md"), EXAMPLE_PROMPT);
    }
    let mut by_name: std::collections::BTreeMap<String, PromptCommand> = std::collections::BTreeMap::new();
    let mut add = |dir: &Path, source: &str| {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(slug) else { continue };
            if name.is_empty() {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else { continue };
            let (description, body) = split_front_matter(&raw);
            by_name.insert(
                name.clone(),
                PromptCommand {
                    description: description.unwrap_or_else(|| first_line(&body)),
                    name,
                    body: body.trim().to_string(),
                    source: source.into(),
                    path: path.display().to_string(),
                },
            );
        }
    };
    // Later sources override earlier ones.
    if let Some(c) = claude_home {
        add(&c.join("commands"), "claude");
    }
    add(&global, "oxide");
    if let Some(r) = repo {
        add(&r.join(".oxide").join("prompts"), "project");
    }
    by_name.into_values().collect()
}

/// Fills a prompt with the text typed after the command.
pub fn expand_prompt(body: &str, args: &str) -> String {
    let args = args.trim();
    if body.contains("$ARGUMENTS") {
        body.replace("$ARGUMENTS", args)
    } else if args.is_empty() {
        body.to_string()
    } else {
        format!("{body}\n\n{args}")
    }
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn first_line(body: &str) -> String {
    let line = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line = line.trim_start_matches('#').trim();
    line.chars().take(80).collect()
}

fn split_front_matter(raw: &str) -> (Option<String>, String) {
    let raw = raw.trim_start_matches('\u{feff}');
    let Some(rest) = raw.strip_prefix("---") else { return (None, raw.to_string()) };
    let Some(end) = rest.find("\n---") else { return (None, raw.to_string()) };
    let (front, body) = (&rest[..end], &rest[end + 4..]);
    let description = front.lines().find_map(|l| {
        l.trim()
            .strip_prefix("description:")
            .map(|d| d.trim().trim_matches('"').trim_matches('\'').to_string())
    });
    (description, body.trim_start_matches(['\r', '\n']).to_string())
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn prompts_load_override_and_expand() {
        let root = std::env::temp_dir().join(format!("oxide-prompts-{}", uuid::Uuid::new_v4()));
        let (home, repo, claude) = (root.join("home"), root.join("repo"), root.join("claude"));
        std::fs::create_dir_all(repo.join(".oxide/prompts")).unwrap();
        std::fs::create_dir_all(claude.join("commands")).unwrap();
        std::fs::write(claude.join("commands/fix-tests.md"), "# Fix the failing tests\nRun the tests and fix $ARGUMENTS").unwrap();
        std::fs::write(repo.join(".oxide/prompts/review.md"), "---\ndescription: \"Project review\"\n---\nProject-specific review.").unwrap();

        let list = load_prompts(&home, Some(&repo), Some(&claude));
        assert!(home.join("prompts/review.md").exists(), "example created on first run");
        let review = list.iter().find(|p| p.name == "review").unwrap();
        assert_eq!((review.source.as_str(), review.description.as_str()), ("project", "Project review"));
        let fix = list.iter().find(|p| p.name == "fix-tests").unwrap();
        assert_eq!(fix.description, "Fix the failing tests");
        assert_eq!(expand_prompt(&fix.body, "in core"), "# Fix the failing tests\nRun the tests and fix in core");
        assert_eq!(expand_prompt("Do it.", "now"), "Do it.\n\nnow");
        assert_eq!(expand_prompt("Do it.", ""), "Do it.");
        let _ = std::fs::remove_dir_all(root);
    }
}
