use std::path::Path;
use tokio::process::Command;

use crate::error::{OxideError, OxideResult};

/// Returns true if `dir` is inside a git work tree.
pub async fn is_git_repo(dir: &Path) -> bool {
    Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Captures the current HEAD commit hash (short) if `dir` is a git repo.
pub async fn current_head_short(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(dir)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Stages all modified/untracked changes and creates a git commit in `dir`.
pub async fn commit_all(dir: &Path, message: &str) -> OxideResult<String> {
    if message.trim().is_empty() {
        return Err(OxideError::InvalidInput(
            "commit message cannot be empty".into(),
        ));
    }
    if !is_git_repo(dir).await {
        return Err(OxideError::InvalidInput(format!(
            "not a git repository: {}",
            dir.display()
        )));
    }

    let add = Command::new("git")
        .args(["add", "-A"])
        .current_dir(dir)
        .output()
        .await?;
    if !add.status.success() {
        return Err(OxideError::InvalidInput(
            String::from_utf8_lossy(&add.stderr).trim().to_string(),
        ));
    }

    let commit = Command::new("git")
        .args(["commit", "-m", message.trim()])
        .current_dir(dir)
        .output()
        .await?;

    let stdout = String::from_utf8_lossy(&commit.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&commit.stderr).trim().to_string();
    if !commit.status.success() {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(OxideError::InvalidInput(detail));
    }

    Ok(if stdout.is_empty() {
        "Committed changes".into()
    } else {
        stdout
    })
}

/// Merges `branch` into the current branch via `--ff-only` if it exists as a local branch.
pub async fn merge_branch_ff(dir: &Path, branch: &str) -> OxideResult<String> {
    if !is_git_repo(dir).await {
        return Err(OxideError::InvalidInput(format!(
            "not a git repository: {}",
            dir.display()
        )));
    }
    let check = Command::new("git")
        .args(["rev-parse", "--verify", branch])
        .current_dir(dir)
        .output()
        .await?;
    if !check.status.success() {
        return Ok(format!(
            "Session marked merged (branch `{branch}` has no separate local commits to fast-forward)."
        ));
    }

    let merge = Command::new("git")
        .args(["merge", "--ff-only", branch])
        .current_dir(dir)
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&merge.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&merge.stderr).trim().to_string();
    if !merge.status.success() {
        return Err(OxideError::InvalidInput(if stderr.is_empty() {
            stdout
        } else {
            stderr
        }));
    }
    Ok(if stdout.is_empty() {
        format!("Merged `{branch}` cleanly.")
    } else {
        stdout
    })
}
