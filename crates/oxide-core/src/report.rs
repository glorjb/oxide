use oxide_protocol::{Session, TaskStatus, TimelineEntry};

/// Generates a clean, PR-ready Markdown report for any OXIDE session.
pub fn export_session_markdown(session: &Session) -> String {
    let mut md = String::new();
    md.push_str(&format!("# OXIDE Session Report: `{}`\n\n", session.name));
    md.push_str(&format!(
        "- **Driver:** {} (`{}`)\n- **Branch / Worktree:** `{}`\n- **Repo:** `{}`\n- **Tokens:** {} in / {} out\n- **Estimated Spend:** ${:.4}\n\n",
        session.driver.display_name(),
        session.model,
        session.branch,
        session.repo_path,
        session.usage.input_tokens,
        session.usage.output_tokens,
        session.usage.estimated_usd,
    ));

    if !session.tasks.is_empty() {
        md.push_str("## Execution Plan\n\n");
        for step in &session.tasks {
            let box_mark = match step.status {
                TaskStatus::Done => "[x]",
                TaskStatus::InProgress => "[>]",
                TaskStatus::Failed => "[!]",
                TaskStatus::Skipped => "[-]",
                TaskStatus::Pending => "[ ]",
            };
            md.push_str(&format!("- {box_mark} {}\n", step.title));
        }
        md.push('\n');
    }

    md.push_str("## Activity Log\n\n");
    for entry in &session.timeline {
        match entry {
            TimelineEntry::UserPrompt { turn, text, .. } => {
                md.push_str(&format!("### Turn #{turn} — Prompt\n\n{text}\n\n"));
            }
            TimelineEntry::ToolCall {
                tool_name,
                detail,
                ok,
                duration_ms,
                ..
            } => {
                let status = if *ok { "OK" } else { "ERR" };
                md.push_str(&format!(
                    "- **Tool `{tool_name}`** [{status}, {duration_ms}ms]: {detail}\n"
                ));
            }
            TimelineEntry::AssistantMessage {
                text,
                checkpoint_id,
                ..
            } => {
                if let Some(cp) = checkpoint_id {
                    md.push_str(&format!("\n> Checkpoint `{cp}`\n\n"));
                }
                md.push_str(&format!("{text}\n\n"));
            }
            TimelineEntry::Thinking { duration_ms, .. } => {
                md.push_str(&format!("- *Reasoning trace ({duration_ms}ms)*\n"));
            }
            TimelineEntry::Gate { request } => {
                md.push_str(&format!(
                    "- **Execution Gate** (`{}`): {:?}\n",
                    request.summary, request.resolved
                ));
            }
        }
    }

    md
}
