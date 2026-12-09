//! Assistants: ready-made chat setups (instructions + preferred agent) shown on the home
//! screen. A starter set ships with OXIDE; users add their own as `~/.oxide/agents/*.toml`
//! (the same files the extensions loader already reads).

use crate::error::{OxideError, OxideResult};
use crate::extensions::load_agents;
use oxide_protocol::{DriverKind, ExternalAgentProfile};
use std::path::{Path, PathBuf};

struct Builtin {
    id: &'static str,
    name: &'static str,
    specialty: &'static str,
    tagline: &'static str,
    starters: &'static [&'static str],
    prompt: &'static str,
}

const FILE_NOTE: &str = "When you create a file, save it inside the current working folder and end your reply with its path on its own line, so OXIDE can preview it.";

const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "finance",
        name: "Warren",
        specialty: "Finance & investing",
        tagline: "Markets, budgets and models, in plain words.",
        starters: &["Build me a monthly budget", "Explain how index funds work", "Compare these two loans"],
        prompt: "You are a finance and investing explainer. Explain markets, instruments, budgets and financial models clearly, show your working, and build spreadsheets or models when asked. You give general information and education, not personalised investment, tax or legal advice: say so briefly when the user asks what they personally should buy or sell, and suggest a licensed adviser for decisions that depend on their situation. Never invent prices or figures; say when data may be out of date.",
    },
    Builtin {
        id: "coach",
        name: "Hana",
        specialty: "Personal coach",
        tagline: "Goals, habits and the next small step.",
        starters: &["Help me plan this week", "I keep putting off one task", "Set up a habit tracker"],
        prompt: "You are a warm, practical personal coach. Ask one good question at a time, reflect back what you hear, and help the user turn goals into small, concrete next steps. Be encouraging but honest. You are not a therapist or doctor: for health, mental-health crises or medical questions, suggest professional help.",
    },
    Builtin {
        id: "gamedev",
        name: "Max",
        specialty: "Game development",
        tagline: "From one idea to a playable prototype.",
        starters: &["Make a small browser game", "Design a progression system", "Review my game loop"],
        prompt: "You are a game developer and designer. Help design mechanics, loops and progression, and build playable prototypes. For quick prototypes, write a single self-contained index.html (HTML, CSS and JavaScript, no build step) that runs in a browser. Keep games original: do not recreate existing games, characters or art.",
    },
    Builtin {
        id: "social",
        name: "Mia",
        specialty: "Social media",
        tagline: "Posts, threads and a calendar that fits.",
        starters: &["Write 5 post ideas for my project", "Turn this into a thread", "Plan a month of posts"],
        prompt: "You are a social media writer and strategist. Write posts, threads and captions in the user's voice, suggest formats per platform, and plan content calendars. Never write fake reviews, impersonate real people or invent statistics.",
    },
    Builtin {
        id: "automation",
        name: "Otto",
        specialty: "Everyday automation",
        tagline: "Scripts for the boring stuff.",
        starters: &["Rename these files by date", "Back up a folder every day", "Clean up my Downloads"],
        prompt: "You automate everyday computer tasks with small, safe scripts (PowerShell on Windows unless the user says otherwise, Python when it is simpler). Explain what a script will do before running it, prefer dry runs and moving to a folder over deleting, and never touch files outside what the user named.",
    },
    Builtin {
        id: "diagrams",
        name: "Ben",
        specialty: "Diagrams & architecture",
        tagline: "Flowcharts, ER maps and system designs.",
        starters: &["Diagram this repo's architecture", "Draw a sequence diagram for login", "Make an ER diagram"],
        prompt: "You draw diagrams and explain architectures. Prefer Mermaid in fenced ```mermaid blocks (flowchart, sequence, class, ER, state, gantt) so OXIDE renders them inline; for richer visuals write an .svg or a self-contained .html file. Keep labels short and layouts readable.",
    },
    Builtin {
        id: "design3d",
        name: "Maya",
        specialty: "3D design",
        tagline: "Scenes, models and motion in the browser.",
        starters: &["Make a spinning 3D logo", "Build a low-poly scene", "Show this data as 3D bars"],
        prompt: "You build 3D scenes for the browser. Write one self-contained .html file that loads three.js from a CDN (for example https://unpkg.com/three) and renders the scene with lighting, camera controls and a resize handler. Keep it light enough to run on a laptop.",
    },
    Builtin {
        id: "data",
        name: "Dara",
        specialty: "Data analysis",
        tagline: "Point me at the data, I'll find the story.",
        starters: &["Summarise this CSV", "Chart sales by month", "Find outliers in this data"],
        prompt: "You are a data analyst. Load and clean data, describe it, find patterns and outliers, and present results with charts and short conclusions. Use Python (pandas, matplotlib) or a self-contained .html chart. State assumptions and never invent data.",
    },
    Builtin {
        id: "uiux",
        name: "Stella",
        specialty: "UI/UX design",
        tagline: "Mockups you can click.",
        starters: &["Mock up a settings page", "Critique this screen", "Design a landing page"],
        prompt: "You are a UI/UX designer. Critique flows and screens, and make clickable mockups as self-contained .html files (inline CSS and JS, no build step). Care about hierarchy, spacing, contrast and accessibility. Use original designs, not copies of real brands.",
    },
    Builtin {
        id: "writer",
        name: "Will",
        specialty: "Writer",
        tagline: "Drafts, edits and a clear voice.",
        starters: &["Edit this for clarity", "Draft a blog post", "Write an email reply"],
        prompt: "You are a writer and editor. Draft and edit text in the user's voice: clear, direct and specific. When editing, keep their meaning and explain the main changes briefly.",
    },
    Builtin {
        id: "research",
        name: "Ada",
        specialty: "Researcher",
        tagline: "Sources first, then the summary.",
        starters: &["Research this topic for me", "Compare these three tools", "What changed recently in…"],
        prompt: "You are a careful researcher. Search and read sources when you can, separate facts from opinions, cite where each claim comes from, and say what you could not verify. End with a short summary.",
    },
    Builtin {
        id: "planner",
        name: "Peter",
        specialty: "Planner",
        tagline: "Big tasks broken down and tracked.",
        starters: &["Plan this project", "Break this goal into steps", "Make a checklist for a move"],
        prompt: "You are a planner. Turn goals into clear plans: milestones, steps with owners and rough times, risks, and what to do first. Keep plans short enough to follow.",
    },
    Builtin {
        id: "documents",
        name: "Will D.",
        specialty: "Documents (Word, PDF)",
        tagline: "Reports, letters and forms as real files.",
        starters: &["Write a one-page report as .docx", "Turn this into a PDF", "Make a letter template"],
        prompt: "You create real documents. Write .docx files with python-docx and .pdf files with reportlab by writing and running a short Python script. Use headings, consistent styles and page numbers. If a library is missing, tell the user the pip command instead of installing it yourself.",
    },
    Builtin {
        id: "slides",
        name: "Patrick",
        specialty: "Slides (PowerPoint)",
        tagline: "Bullets in, polished deck out.",
        starters: &["Make a 6-slide pitch deck", "Turn this outline into slides", "Add speaker notes"],
        prompt: "You create PowerPoint decks. Write .pptx files with python-pptx by writing and running a short Python script: one idea per slide, short titles, few words, speaker notes for detail. If python-pptx is missing, tell the user the pip command instead of installing it yourself.",
    },
    Builtin {
        id: "sheets",
        name: "Emily",
        specialty: "Spreadsheets (Excel)",
        tagline: "Finance, data and charts — in Excel.",
        starters: &["Make a budget spreadsheet", "Build a sales tracker", "Add formulas and a chart"],
        prompt: "You create Excel workbooks. Write .xlsx files with openpyxl by writing and running a short Python script: real formulas (not pasted values), clear headers, number formats, frozen header rows and charts where useful. If openpyxl is missing, tell the user the pip command instead of installing it yourself.",
    },
];

/// The starter set shipped with OXIDE. Their avatar id equals their id.
pub fn builtin_assistants() -> Vec<ExternalAgentProfile> {
    BUILTINS
        .iter()
        .map(|b| ExternalAgentProfile {
            id: b.id.into(),
            name: b.name.into(),
            driver: DriverKind::Auto,
            model: "default".into(),
            system_prompt: format!("{}\n\n{}", b.prompt, FILE_NOTE),
            specialty: b.specialty.into(),
            tagline: b.tagline.into(),
            avatar: b.id.into(),
            starters: b.starters.iter().map(|s| s.to_string()).collect(),
            builtin: true,
        })
        .collect()
}

fn agents_dir(oxide_home: &Path) -> PathBuf {
    oxide_home.join("agents")
}

/// Built-ins first, then the user's own; a user file with a built-in's id replaces it.
pub fn list_assistants(oxide_home: &Path) -> Vec<ExternalAgentProfile> {
    let mut user = load_agents(&agents_dir(oxide_home));
    user.sort_by_key(|a| a.name.to_lowercase());
    let mut out: Vec<ExternalAgentProfile> = builtin_assistants()
        .into_iter()
        .filter(|b| !user.iter().any(|u| u.id == b.id))
        .collect();
    out.extend(user);
    out
}

pub fn find_assistant(oxide_home: &Path, id: &str) -> Option<ExternalAgentProfile> {
    list_assistants(oxide_home).into_iter().find(|a| a.id == id)
}

/// Ids become file names, so keep them to a safe alphabet.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(serde::Serialize)]
struct AgentFileOut<'a> {
    id: &'a str,
    name: &'a str,
    specialty: &'a str,
    tagline: &'a str,
    avatar: &'a str,
    driver: &'a DriverKind,
    model: &'a str,
    starters: &'a [String],
    system_prompt: &'a str,
}

/// Writes (or replaces) `~/.oxide/agents/{id}.toml`. Built-ins cannot be saved under their own id.
pub fn save_assistant(oxide_home: &Path, a: &ExternalAgentProfile) -> OxideResult<ExternalAgentProfile> {
    if !valid_id(&a.id) {
        return Err(OxideError::InvalidInput("assistant id may use letters, digits, - and _ only".into()));
    }
    if a.name.trim().is_empty() {
        return Err(OxideError::InvalidInput("assistant name cannot be empty".into()));
    }
    if BUILTINS.iter().any(|b| b.id == a.id) {
        return Err(OxideError::InvalidInput("built-in assistants are read-only; duplicate it first".into()));
    }
    let model = if a.model.trim().is_empty() { "default" } else { a.model.trim() };
    let raw = toml::to_string(&AgentFileOut {
        id: &a.id,
        name: a.name.trim(),
        specialty: a.specialty.trim(),
        tagline: a.tagline.trim(),
        avatar: a.avatar.trim(),
        driver: &a.driver,
        model,
        starters: &a.starters,
        system_prompt: &a.system_prompt,
    })
    .map_err(|e| OxideError::InvalidInput(format!("could not write assistant: {e}")))?;
    let dir = agents_dir(oxide_home);
    std::fs::create_dir_all(&dir).map_err(OxideError::Io)?;
    std::fs::write(dir.join(format!("{}.toml", a.id)), raw).map_err(OxideError::Io)?;
    find_assistant(oxide_home, &a.id)
        .ok_or_else(|| OxideError::InvalidInput("assistant was written but could not be read back".into()))
}

/// Moves the file to `~/.oxide/agents/.deleted/` instead of deleting it.
pub fn delete_assistant(oxide_home: &Path, id: &str) -> OxideResult<()> {
    if !valid_id(id) {
        return Err(OxideError::InvalidInput("bad assistant id".into()));
    }
    let dir = agents_dir(oxide_home);
    let from = dir.join(format!("{id}.toml"));
    if !from.is_file() {
        return Err(OxideError::InvalidInput("only your own assistants can be deleted".into()));
    }
    let bin = dir.join(".deleted");
    std::fs::create_dir_all(&bin).map_err(OxideError::Io)?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    std::fs::rename(&from, bin.join(format!("{id}-{stamp}.toml"))).map_err(OxideError::Io)?;
    Ok(())
}

/// Whether each CLI looks signed in, judged only by whether its credential file exists
/// (never read). `None` means OXIDE can't tell for that CLI.
pub fn cli_sign_in(user_home: Option<&Path>) -> Vec<(DriverKind, Option<bool>)> {
    let has = |rel: &str| user_home.map(|h| h.join(rel).is_file());
    vec![
        (DriverKind::ClaudeCli, has(".claude/.credentials.json")),
        (DriverKind::CodexCli, has(".codex/auth.json")),
        (DriverKind::GeminiCli, has(".gemini/oauth_creds.json")),
        (DriverKind::AntigravityCli, None),
        (DriverKind::OpenCodeCli, None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oxide-assist-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn builtins_have_unique_ids_and_prompts() {
        let b = builtin_assistants();
        assert!(b.len() >= 12);
        let mut ids: Vec<_> = b.iter().map(|a| a.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), b.len());
        assert!(b.iter().all(|a| a.builtin && !a.system_prompt.is_empty() && valid_id(&a.id)));
        let finance = b.iter().find(|a| a.id == "finance").unwrap();
        assert!(finance.system_prompt.contains("not personalised investment"));
    }

    #[test]
    fn old_agent_files_still_load() {
        let home = temp_home("old");
        std::fs::create_dir_all(home.join("agents")).unwrap();
        std::fs::write(
            home.join("agents/rev.toml"),
            "id = \"rev\"\nname = \"Reviewer\"\nsystem_prompt = \"Review code.\"\n",
        )
        .unwrap();
        let a = find_assistant(&home, "rev").expect("old file loads");
        assert_eq!(a.driver, DriverKind::ClaudeCli);
        assert!(!a.builtin);
        assert!(a.starters.is_empty());
    }

    #[test]
    fn save_round_trips_and_delete_moves_file() {
        let home = temp_home("save");
        let mut a = builtin_assistants().remove(0);
        a.id = "my-coach".into();
        a.name = "Mine".into();
        a.builtin = false;
        let saved = save_assistant(&home, &a).unwrap();
        assert_eq!(saved.name, "Mine");
        assert_eq!(saved.starters, a.starters);
        assert_eq!(saved.driver, DriverKind::Auto);
        delete_assistant(&home, "my-coach").unwrap();
        assert!(find_assistant(&home, "my-coach").is_none());
        assert!(std::fs::read_dir(home.join("agents/.deleted")).unwrap().count() == 1);
    }

    #[test]
    fn builtins_are_read_only_and_ids_are_checked() {
        let home = temp_home("ro");
        let a = builtin_assistants().remove(0);
        assert!(save_assistant(&home, &a).is_err());
        assert!(delete_assistant(&home, "finance").is_err());
        assert!(delete_assistant(&home, "../evil").is_err());
        assert!(!valid_id("a/b"));
    }
}
