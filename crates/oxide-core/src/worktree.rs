use crate::quiet::Quiet;
use std::path::{Path, PathBuf};
use tokio::process::Command;

use crate::error::{OxideError, OxideResult};

/// Returns true if `dir` is inside a git work tree.
pub async fn is_git_repo(dir: &Path) -> bool {
    Command::new("git").quiet()
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Captures the current HEAD commit hash (short) if `dir` is a git repo.
pub async fn current_head_short(dir: &Path) -> Option<String> {
    let out = Command::new("git").quiet()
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

    let add = Command::new("git").quiet()
        .args(["add", "-A"])
        .current_dir(dir)
        .output()
        .await?;
    if !add.status.success() {
        return Err(OxideError::InvalidInput(
            String::from_utf8_lossy(&add.stderr).trim().to_string(),
        ));
    }

    let commit = Command::new("git").quiet()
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
    let check = Command::new("git").quiet()
        .args(["rev-parse", "--verify", branch])
        .current_dir(dir)
        .output()
        .await?;
    if !check.status.success() {
        return Ok(format!(
            "Session marked merged (branch `{branch}` has no separate local commits to fast-forward)."
        ));
    }

    let merge = Command::new("git").quiet()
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

/* ===== File snapshots for ↺ REWIND =====
 *
 * After each agent turn the working tree (tracked + untracked, honouring .gitignore) is
 * written as a git tree and kept under `refs/oxide/checkpoints/<session>/<cp>`. This uses a
 * private index file (`.git/oxide-index`), so the user's staging area, HEAD and branches are
 * never touched. Rewinding first snapshots the current state as an undo point.
 */

async fn git_out(dir: &Path, args: &[&str], index: Option<&Path>) -> OxideResult<String> {
    let mut cmd = Command::new("git").quiet();
    cmd.args(args).current_dir(dir);
    if let Some(ix) = index {
        cmd.env("GIT_INDEX_FILE", ix);
    }
    let out = cmd.output().await?;
    if !out.status.success() {
        return Err(OxideError::InvalidInput(format!(
            "git {}: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The private index, inside the repository's git dir.
async fn snapshot_index(dir: &Path) -> OxideResult<std::path::PathBuf> {
    let git_dir = git_out(dir, &["rev-parse", "--absolute-git-dir"], None).await?;
    Ok(std::path::PathBuf::from(git_dir).join("oxide-index"))
}

/// The root of the work tree `dir` belongs to.
async fn toplevel(dir: &Path) -> OxideResult<std::path::PathBuf> {
    Ok(std::path::PathBuf::from(git_out(dir, &["rev-parse", "--show-toplevel"], None).await?))
}

pub fn checkpoint_ref(session: &uuid::Uuid, checkpoint: &str) -> String {
    let safe: String = checkpoint.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("refs/oxide/checkpoints/{session}/{safe}")
}

/// Snapshots the whole work tree into `ref_name`. Returns the snapshot commit.
pub async fn snapshot(dir: &Path, ref_name: &str, message: &str) -> OxideResult<String> {
    if !is_git_repo(dir).await {
        return Err(OxideError::InvalidInput("not a git repository".into()));
    }
    let root = toplevel(dir).await?;
    let index = snapshot_index(&root).await?;
    git_out(&root, &["add", "-A", "--", "."], Some(&index)).await?;
    let tree = git_out(&root, &["write-tree"], Some(&index)).await?;
    // A commit object keeps the tree alive through `git gc` and records when it was taken.
    let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
    let head = git_out(&root, &["rev-parse", "--verify", "-q", "HEAD"], None).await.ok();
    if let Some(h) = head.as_deref().filter(|h| !h.is_empty()) {
        args.extend(["-p", h]);
    }
    let commit = git_out(&root, &args, None).await?;
    git_out(&root, &["update-ref", ref_name, &commit], None).await?;
    Ok(commit)
}

/// What a rewind did to the files.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RestoreReport {
    pub restored: usize,
    pub deleted: usize,
    /// Ref holding the state from just before the rewind.
    pub undo_ref: String,
}

/// Puts the work tree back to the snapshot in `ref_name`: changed files are restored and
/// files created since are deleted. The state before is saved to `undo_ref` first.
pub async fn restore(dir: &Path, ref_name: &str, undo_ref: &str) -> OxideResult<RestoreReport> {
    let root = toplevel(dir).await?;
    let target = git_out(&root, &["rev-parse", "--verify", &format!("{ref_name}^{{tree}}")], None).await?;
    let before = snapshot(&root, undo_ref, "oxide: before rewind").await?;
    let before_tree = format!("{before}^{{tree}}");

    let names = |s: String| s.lines().map(str::to_string).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let added = names(git_out(&root, &["diff", "--name-only", "--no-renames", "--diff-filter=A", &target, &before_tree], None).await?);
    let changed = names(git_out(&root, &["diff", "--name-only", "--no-renames", "--diff-filter=DMT", &target, &before_tree], None).await?);

    for rel in &added {
        let p = root.join(rel);
        if p.starts_with(&root) {
            let _ = tokio::fs::remove_file(&p).await;
        }
    }
    if !changed.is_empty() {
        let index = snapshot_index(&root).await?;
        git_out(&root, &["read-tree", &target], Some(&index)).await?;
        let mut args = vec!["checkout-index", "-f", "--"];
        args.extend(changed.iter().map(String::as_str));
        git_out(&root, &args, Some(&index)).await?;
    }
    Ok(RestoreReport { restored: changed.len(), deleted: added.len(), undo_ref: undo_ref.to_string() })
}

/* ===== Real git worktree isolation (Chunk E) ===== */

/// Creates a real git worktree at `<worktrees_root>/<safe_name>` on a new branch `branch`
/// starting from `HEAD` of `repo_dir`.
pub async fn create_worktree(
    repo_dir: &Path,
    worktrees_root: &Path,
    branch: &str,
) -> OxideResult<PathBuf> {
    if !is_git_repo(repo_dir).await {
        return Err(OxideError::InvalidInput(format!(
            "not a git repository: {}",
            repo_dir.display()
        )));
    }
    let root = toplevel(repo_dir).await?;
    // Ensure HEAD exists (repo has at least one commit).
    git_out(&root, &["rev-parse", "--verify", "-q", "HEAD"], None).await?;

    let safe_dir: String = branch
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let wt_dir = worktrees_root.join(safe_dir);
    if let Some(parent) = wt_dir.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if wt_dir.exists() {
        let _ = remove_worktree(&root, &wt_dir, None).await;
    }

    let wt_str = wt_dir.to_string_lossy().to_string();
    // If branch already exists, attach it; otherwise create `-b <branch> HEAD`.
    let branch_exists = Command::new("git").quiet()
        .args(["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")])
        .current_dir(&root)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if branch_exists {
        git_out(&root, &["worktree", "add", &wt_str, branch], None).await?;
    } else {
        git_out(&root, &["worktree", "add", "-b", branch, &wt_str, "HEAD"], None).await?;
    }
    Ok(wt_dir)
}

/// Removes a previously created worktree and optionally deletes its temporary branch.
pub async fn remove_worktree(
    repo_dir: &Path,
    wt_dir: &Path,
    delete_branch: Option<&str>,
) -> OxideResult<()> {
    if is_git_repo(repo_dir).await {
        let wt_str = wt_dir.to_string_lossy().to_string();
        let _ = Command::new("git").quiet()
            .args(["worktree", "remove", "--force", &wt_str])
            .current_dir(repo_dir)
            .output()
            .await;
        let _ = Command::new("git").quiet()
            .args(["worktree", "prune"])
            .current_dir(repo_dir)
            .output()
            .await;
        if let Some(br) = delete_branch {
            let _ = Command::new("git").quiet()
                .args(["branch", "-D", br])
                .current_dir(repo_dir)
                .output()
                .await;
        }
    }
    if wt_dir.exists() {
        let _ = tokio::fs::remove_dir_all(wt_dir).await;
    }
    Ok(())
}

/// Returns the unified diff of tracked + untracked changes inside a worktree relative to `HEAD`.
pub async fn diff_worktree(wt_dir: &Path) -> OxideResult<String> {
    if !is_git_repo(wt_dir).await {
        return Ok(String::new());
    }
    let status = git_out(wt_dir, &["status", "--porcelain"], None).await.unwrap_or_default();
    if status.trim().is_empty() {
        return Ok(String::new());
    }
    let tracked = git_out(wt_dir, &["diff", "HEAD"], None).await.unwrap_or_default();
    let mut out = tracked;
    let untracked = git_out(wt_dir, &["ls-files", "--others", "--exclude-standard"], None)
        .await
        .unwrap_or_default();
    for rel in untracked.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(content) = tokio::fs::read_to_string(wt_dir.join(rel)).await {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("--- /dev/null\n+++ b/{rel}\n"));
            for line in content.lines().take(200) {
                out.push('+');
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// Commits any dirty changes in `wt_dir` and merges `branch` back into `main_repo`.
/// Returns `(merged_bool, summary_or_diff)`.
pub async fn merge_worktree_branch(
    main_repo: &Path,
    wt_dir: &Path,
    branch: &str,
    commit_msg: &str,
) -> OxideResult<(bool, String)> {
    let status = git_out(wt_dir, &["status", "--porcelain"], None)
        .await
        .unwrap_or_default();
    if !status.trim().is_empty() {
        let _ = commit_all(wt_dir, commit_msg).await?;
    }

    // Check whether `branch` actually has commits ahead of main_repo's HEAD.
    let ahead = git_out(
        main_repo,
        &["rev-list", "--count", &format!("HEAD..{branch}")],
        None,
    )
    .await
    .unwrap_or_else(|_| "0".into());
    if ahead.trim() == "0" {
        return Ok((false, String::new()));
    }

    let diff = git_out(main_repo, &["diff", &format!("HEAD...{branch}")], None)
        .await
        .unwrap_or_default();

    let merge = Command::new("git").quiet()
        .args(["merge", "--no-ff", "-m", commit_msg, branch])
        .current_dir(main_repo)
        .output()
        .await?;
    if !merge.status.success() {
        let _ = Command::new("git").quiet()
            .args(["merge", "--abort"])
            .current_dir(main_repo)
            .output()
            .await;
        let stderr = String::from_utf8_lossy(&merge.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&merge.stdout).trim().to_string();
        return Err(OxideError::InvalidInput(format!(
            "merge conflict on `{branch}`: {}",
            if stderr.is_empty() { stdout } else { stderr }
        )));
    }
    Ok((true, diff))
}

/* ===== Per-hunk accept/reject for DIFF tab (Chunk F) ===== */

/// Splits a unified `git diff` string into standalone per-hunk patches that can each be
/// accepted (staged via `git apply --cached`) or rejected (reverted via `git apply -R`).
pub fn parse_diff_hunks(diff: &str) -> Vec<oxide_protocol::DiffHunk> {
    let mut hunks = Vec::new();
    let mut file_header = Vec::<String>::new();
    let mut current_file = String::new();
    let mut hunk_header = String::new();
    let mut hunk_lines = Vec::<String>::new();
    let mut seq = 0usize;

    let flush = |hunks: &mut Vec<oxide_protocol::DiffHunk>,
                 seq: &mut usize,
                 file: &str,
                 fhead: &[String],
                 hhead: &str,
                 hlines: &mut Vec<String>| {
        if hhead.is_empty() || hlines.is_empty() || fhead.is_empty() {
            hlines.clear();
            return;
        }
        *seq += 1;
        let mut patch = String::new();
        for l in fhead {
            patch.push_str(l);
            patch.push('\n');
        }
        patch.push_str(hhead);
        patch.push('\n');
        for l in hlines.iter() {
            patch.push_str(l);
            patch.push('\n');
        }
        let preview = hlines.join("\n");
        hunks.push(oxide_protocol::DiffHunk {
            id: format!("hunk-{seq}"),
            file: file.to_string(),
            header: hhead.to_string(),
            patch,
            preview,
        });
        hlines.clear();
    };

    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            flush(&mut hunks, &mut seq, &current_file, &file_header, &hunk_header, &mut hunk_lines);
            file_header.clear();
            hunk_header.clear();
            file_header.push(line.to_string());
            current_file = line
                .split(" b/")
                .nth(1)
                .unwrap_or(line)
                .to_string();
        } else if line.starts_with("@@ ") {
            flush(&mut hunks, &mut seq, &current_file, &file_header, &hunk_header, &mut hunk_lines);
            hunk_header = line.to_string();
        } else if hunk_header.is_empty() {
            if !file_header.is_empty() {
                file_header.push(line.to_string());
            }
        } else {
            hunk_lines.push(line.to_string());
        }
    }
    flush(&mut hunks, &mut seq, &current_file, &file_header, &hunk_header, &mut hunk_lines);
    hunks
}

/// Applies a single unified-diff hunk:
/// - `accept == true`: stages the hunk into the git index (`git apply --cached --unidiff-zero -`)
/// - `accept == false`: reverts the hunk from the working tree (`git apply -R --unidiff-zero -`)
pub async fn apply_hunk(dir: &Path, patch: &str, accept: bool) -> OxideResult<()> {
    if !is_git_repo(dir).await {
        return Err(OxideError::InvalidInput("not a git repository".into()));
    }
    if patch.trim().is_empty() {
        return Err(OxideError::InvalidInput("empty hunk patch".into()));
    }
    let mut cmd = Command::new("git").quiet();
    cmd.current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if accept {
        cmd.args(["apply", "--cached", "--unidiff-zero", "-"]);
    } else {
        cmd.args(["apply", "-R", "--unidiff-zero", "-"]);
    }
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(patch.as_bytes()).await?;
        let _ = stdin.shutdown().await;
    }
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        return Err(OxideError::InvalidInput(format!(
            "git apply failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    async fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").quiet().args(args).current_dir(dir).output().await.expect("git").status.success();
        assert!(ok, "git {args:?}");
    }

    #[tokio::test]
    async fn snapshot_and_restore_round_trip_without_touching_the_index() {
        let dir = std::env::temp_dir().join(format!("oxide-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]).await;
        git(&dir, &["config", "user.email", "t@t"]).await;
        git(&dir, &["config", "user.name", "t"]).await;
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        std::fs::write(dir.join(".gitignore"), "ignored.log\n").unwrap();
        git(&dir, &["add", "-A"]).await;
        git(&dir, &["commit", "-qm", "init"]).await;

        // Turn 1 leaves: a.txt modified, new.txt untracked.
        std::fs::write(dir.join("a.txt"), "two").unwrap();
        std::fs::write(dir.join("new.txt"), "fresh").unwrap();
        let cp = checkpoint_ref(&uuid::Uuid::nil(), "cp-abc123");
        snapshot(&dir, &cp, "cp").await.expect("snapshot");

        // Turn 2 changes more, deletes, creates, and writes an ignored file.
        std::fs::write(dir.join("a.txt"), "three").unwrap();
        std::fs::remove_file(dir.join("new.txt")).unwrap();
        std::fs::write(dir.join("later.txt"), "later").unwrap();
        std::fs::write(dir.join("ignored.log"), "keep me").unwrap();

        let rep = restore(&dir, &cp, &format!("{cp}-undo")).await.expect("restore");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "fresh");
        assert!(!dir.join("later.txt").exists());
        assert!(dir.join("ignored.log").exists(), "ignored files are left alone");
        assert_eq!((rep.restored, rep.deleted), (2, 1));

        // The user's own index was not touched: nothing staged.
        let staged = Command::new("git").quiet().args(["diff", "--cached", "--name-only"]).current_dir(&dir).output().await.unwrap();
        assert!(String::from_utf8_lossy(&staged.stdout).trim().is_empty());

        // And the rewind itself can be undone.
        restore(&dir, &format!("{cp}-undo"), &format!("{cp}-undo2")).await.expect("undo");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "three");
        assert!(dir.join("later.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn real_git_worktree_add_diff_merge_and_remove() {
        let base = std::env::temp_dir().join(format!("oxide-wt-{}", uuid::Uuid::new_v4()));
        let repo = base.join("repo");
        let wts = base.join("worktrees");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]).await;
        git(&repo, &["config", "user.email", "t@t"]).await;
        git(&repo, &["config", "user.name", "t"]).await;
        std::fs::write(repo.join("main.txt"), "hello\n").unwrap();
        git(&repo, &["add", "-A"]).await;
        git(&repo, &["commit", "-qm", "init"]).await;

        let branch = "wt/worker-one";
        let wt_dir = create_worktree(&repo, &wts, branch).await.expect("create worktree");
        assert!(wt_dir.join("main.txt").exists());

        // Worker edits a file inside its isolated worktree; main repo is untouched.
        std::fs::write(wt_dir.join("worker.txt"), "from worker\n").unwrap();
        assert!(!repo.join("worker.txt").exists());

        let diff = diff_worktree(&wt_dir).await.expect("diff");
        assert!(diff.contains("worker.txt") && diff.contains("+from worker"));

        let (merged, merged_diff) = merge_worktree_branch(&repo, &wt_dir, branch, "merge worker 1")
            .await
            .expect("merge");
        assert!(merged);
        assert!(merged_diff.contains("worker.txt"));
        assert_eq!(std::fs::read_to_string(repo.join("worker.txt")).unwrap().trim(), "from worker");

        remove_worktree(&repo, &wt_dir, Some(branch)).await.expect("remove");
        assert!(!wt_dir.exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn per_hunk_accept_and_reject_apply_cleanly() {
        let dir = std::env::temp_dir().join(format!("oxide-hunk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]).await;
        git(&dir, &["config", "user.email", "t@t"]).await;
        git(&dir, &["config", "user.name", "t"]).await;
        // 15 lines so top & bottom edits become two distinct hunks.
        let orig = (1..=15).map(|i| format!("line {i}\n")).collect::<String>();
        std::fs::write(dir.join("f.txt"), &orig).unwrap();
        git(&dir, &["add", "-A"]).await;
        git(&dir, &["commit", "-qm", "init"]).await;

        let edited = orig
            .replace("line 1\n", "line 1 CHANGED\n")
            .replace("line 15\n", "line 15 CHANGED\n");
        std::fs::write(dir.join("f.txt"), &edited).unwrap();

        let diff = git_out(&dir, &["diff"], None).await.expect("diff");
        let hunks = parse_diff_hunks(&diff);
        assert_eq!(hunks.len(), 2, "expected 2 hunks");

        // Accept (stage) hunk 0, reject (revert) hunk 1.
        apply_hunk(&dir, &hunks[0].patch, true).await.expect("stage hunk 0");
        apply_hunk(&dir, &hunks[1].patch, false).await.expect("revert hunk 1");

        let final_txt = std::fs::read_to_string(dir.join("f.txt")).unwrap();
        assert!(final_txt.contains("line 1 CHANGED"));
        assert!(!final_txt.contains("line 15 CHANGED"));
        let staged = git_out(&dir, &["diff", "--cached"], None).await.unwrap();
        assert!(staged.contains("line 1 CHANGED"));

        let _ = std::fs::remove_dir_all(dir);
    }
}
