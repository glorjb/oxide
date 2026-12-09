//! Merging two copies of one chat: the PC's and the always-on server's.
//!
//! Rules (design: `docs/superpowers/specs/2026-12-08-server-chat-sync-design.md`):
//! - Timeline: union of entries by key (`id`, or `request.gate_id` for gates), ordered by
//!   `created_at`. A newer [`HistoryEpoch`] (rewind, compaction, re-import) replaces the older
//!   side's timeline; the older side's entries created after the rewrite are kept.
//! - The same entry on both sides: an answered gate beats an unanswered one, otherwise the
//!   copy from the machine the chat runs on ("home") wins.
//! - Metadata: newer `updated_at` wins, ties go to the home copy. Usage, tasks, thinking text
//!   and status always come from the home copy.

use oxide_protocol::{Session, TimelineEntry};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::cmp::Ordering;
use uuid::Uuid;

/// Result of [`merge_sessions`].
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub session: Session,
    /// The result differs from the local copy.
    pub changed: bool,
    /// The result holds timeline entries the local copy did not have.
    pub foreign_entries: bool,
}

/// The identity of a timeline entry: its `id`, or the gate id for approval gates.
pub fn entry_key(e: &TimelineEntry) -> Uuid {
    match e {
        TimelineEntry::UserPrompt { id, .. }
        | TimelineEntry::Thinking { id, .. }
        | TimelineEntry::ToolCall { id, .. }
        | TimelineEntry::AssistantMessage { id, .. } => *id,
        TimelineEntry::Gate { request } => request.gate_id,
    }
}

fn created_at(e: &TimelineEntry) -> chrono::DateTime<chrono::Utc> {
    match e {
        TimelineEntry::UserPrompt { created_at, .. }
        | TimelineEntry::Thinking { created_at, .. }
        | TimelineEntry::ToolCall { created_at, .. }
        | TimelineEntry::AssistantMessage { created_at, .. } => *created_at,
        TimelineEntry::Gate { request } => request.created_at,
    }
}

fn entry_json(e: &TimelineEntry) -> String {
    serde_json::to_string(e).unwrap_or_default()
}

/// Picks one of two copies of the same entry.
fn pick_entry<'a>(home: &'a TimelineEntry, other: &'a TimelineEntry) -> &'a TimelineEntry {
    if let (TimelineEntry::Gate { request: h }, TimelineEntry::Gate { request: o }) = (home, other)
        && h.resolved.is_none()
        && o.resolved.is_some()
    {
        return other;
    }
    home
}

/// Union of two timelines by key; on a clash the `home` side's copy wins (see [`pick_entry`]).
fn union(home: &[TimelineEntry], other: &[TimelineEntry]) -> Vec<TimelineEntry> {
    let mut by_key: HashMap<Uuid, TimelineEntry> = HashMap::new();
    for e in other {
        by_key.insert(entry_key(e), e.clone());
    }
    for e in home {
        let k = entry_key(e);
        let chosen = match by_key.get(&k) {
            Some(o) => pick_entry(e, o).clone(),
            None => e.clone(),
        };
        by_key.insert(k, chosen);
    }
    let mut out: Vec<TimelineEntry> = by_key.into_values().collect();
    out.sort_by(|a, b| created_at(a).cmp(&created_at(b)).then_with(|| entry_key(a).cmp(&entry_key(b))));
    out
}

/// Turn numbers follow timeline order: each prompt starts a turn, replies take their prompt's.
fn renumber(timeline: &mut [TimelineEntry]) {
    let mut turn = 0u32;
    for e in timeline.iter_mut() {
        match e {
            TimelineEntry::UserPrompt { turn: t, .. } => {
                turn += 1;
                *t = turn;
            }
            TimelineEntry::AssistantMessage { turn: t, .. } => *t = turn.max(1),
            _ => {}
        }
    }
}

fn epoch_order(a: &Session, b: &Session) -> Ordering {
    match (&a.history_epoch, &b.history_epoch) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(x), Some(y)) => x.at.cmp(&y.at).then_with(|| x.id.cmp(&y.id)),
    }
}

/// Merges the other machine's copy of a chat into the local one. `local_is_home`: this
/// machine is where the chat runs. Deterministic: both machines reach the same result.
pub fn merge_sessions(local: &Session, remote: &Session, local_is_home: bool) -> MergeOutcome {
    let (home, other) = if local_is_home { (local, remote) } else { (remote, local) };

    // Timeline.
    let timeline = match epoch_order(local, remote) {
        Ordering::Equal => union(&home.timeline, &other.timeline),
        ord => {
            let (winner, loser) = if ord == Ordering::Greater { (local, remote) } else { (remote, local) };
            let at = winner.history_epoch.as_ref().map(|e| e.at);
            let known: std::collections::HashSet<Uuid> = winner.timeline.iter().map(entry_key).collect();
            let later: Vec<TimelineEntry> = loser
                .timeline
                .iter()
                .filter(|e| at.is_some_and(|at| created_at(e) > at) && !known.contains(&entry_key(e)))
                .cloned()
                .collect();
            if std::ptr::eq(winner, home) {
                union(&winner.timeline, &later)
            } else {
                union(&later, &winner.timeline)
            }
        }
    };

    // Metadata: newer edit wins, ties go home.
    let meta = match local.updated_at.cmp(&remote.updated_at) {
        Ordering::Greater => local,
        Ordering::Less => remote,
        Ordering::Equal => home,
    };
    let newer_epoch = if epoch_order(local, remote) == Ordering::Less { remote } else { local };

    let mut merged = meta.clone();
    merged.timeline = timeline;
    // Renumber only when the message order changed, so an unchanged chat stays byte-identical
    // and two machines never bounce the same chat back and forth.
    if merged.timeline.iter().map(entry_key).ne(local.timeline.iter().map(entry_key)) {
        renumber(&mut merged.timeline);
    }
    merged.history_epoch = newer_epoch.history_epoch.clone();
    merged.usage = home.usage.clone();
    merged.tasks = home.tasks.clone();
    merged.thinking_text = home.thinking_text.clone();
    merged.status = home.status;
    merged.updated_at = local.updated_at.max(remote.updated_at);

    let local_keys: std::collections::HashSet<Uuid> = local.timeline.iter().map(entry_key).collect();
    let foreign_entries = merged.timeline.iter().any(|e| !local_keys.contains(&entry_key(e)));
    let changed = session_digest(&merged) != session_digest(local)
        || merged.timeline.iter().map(entry_json).ne(local.timeline.iter().map(entry_json));
    MergeOutcome { session: merged, changed, foreign_entries }
}

/// Fingerprint of everything sync compares: timeline keys in order, gate answers, chat
/// metadata, home, history epoch and `updated_at`.
pub fn session_digest(s: &Session) -> [u8; 32] {
    let mut h = Sha256::new();
    for e in &s.timeline {
        h.update(entry_key(e).as_bytes());
        if let TimelineEntry::Gate { request } = e {
            h.update(serde_json::to_vec(&request.resolved).unwrap_or_default());
        }
    }
    let meta = serde_json::json!([
        s.name, s.pinned, s.archived, s.group, s.driver, s.model, s.autonomy, s.home,
        s.history_epoch.as_ref().map(|e| e.id), s.updated_at, s.parked_location, s.repo_path,
    ]);
    h.update(meta.to_string().as_bytes());
    h.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Duration, TimeZone, Utc};
    use oxide_protocol::{
        ApprovalDecision, ApprovalRequest, AutonomyMode, ChatHome, DriverKind, GateKind,
        HistoryEpoch, Session, SessionStatus, SessionUsage, TimelineEntry,
    };
    use uuid::Uuid;

    fn t(sec: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 8, 12, 0, 0).unwrap() + Duration::seconds(sec)
    }

    fn sess(entries: Vec<TimelineEntry>) -> Session {
        Session {
            id: Uuid::from_u128(7),
            name: "chat".into(),
            repo_path: "C:\\repo".into(),
            branch: "main".into(),
            worktree_path: None,
            driver: DriverKind::Mock,
            model: "mock".into(),
            autonomy: AutonomyMode::Ask,
            status: SessionStatus::Idle,
            archived: false,
            pinned: false,
            forked_from: None,
            source: None,
            group: None,
            title_generated: false,
            cli_session_id: None,
            thinking_text: None,
            tasks: vec![],
            timeline: entries,
            usage: SessionUsage::default(),
            created_at: t(0),
            updated_at: t(100),
            home: Some(ChatHome::Pc),
            history_epoch: None,
            parked_location: None,
        }
    }

    fn prompt(id: u128, sec: i64, text: &str) -> TimelineEntry {
        TimelineEntry::UserPrompt {
            id: Uuid::from_u128(id),
            turn: 0,
            text: text.into(),
            attachments: vec![],
            created_at: t(sec),
            origin: None,
        }
    }

    fn reply(id: u128, sec: i64, text: &str) -> TimelineEntry {
        TimelineEntry::AssistantMessage {
            id: Uuid::from_u128(id),
            turn: 0,
            text: text.into(),
            checkpoint_id: None,
            created_at: t(sec),
            driver: None,
            model: None,
            origin: None,
        }
    }

    fn gate(id: u128, sec: i64, resolved: Option<ApprovalDecision>) -> TimelineEntry {
        TimelineEntry::Gate {
            request: ApprovalRequest {
                gate_id: Uuid::from_u128(id),
                session_id: Uuid::from_u128(7),
                kind: GateKind::ShellCommand,
                summary: "run".into(),
                detail: "ls".into(),
                created_at: t(sec),
                resolved,
            },
        }
    }

    fn keys(s: &Session) -> Vec<u128> {
        s.timeline.iter().map(|e| entry_key(e).as_u128()).collect()
    }

    fn text_of(e: &TimelineEntry) -> &str {
        match e {
            TimelineEntry::UserPrompt { text, .. } | TimelineEntry::AssistantMessage { text, .. } => text,
            _ => "",
        }
    }

    #[test]
    fn union_by_key_no_duplicates() {
        let local = sess(vec![prompt(1, 1, "a"), reply(2, 2, "b")]);
        let remote = sess(vec![reply(2, 2, "b"), prompt(3, 3, "c")]);
        let out = merge_sessions(&local, &remote, true);
        assert_eq!(keys(&out.session), vec![1, 2, 3]);
        assert!(out.foreign_entries);
        assert!(out.changed);
    }

    #[test]
    fn merge_is_idempotent() {
        let x = sess(vec![prompt(1, 1, "a"), reply(2, 2, "b"), gate(3, 3, None)]);
        let out = merge_sessions(&x, &x.clone(), true);
        assert!(!out.changed);
        assert!(!out.foreign_entries);
    }

    #[test]
    fn resolved_gate_beats_unresolved() {
        let unresolved = sess(vec![gate(9, 1, None)]);
        let resolved = sess(vec![gate(9, 1, Some(ApprovalDecision::ApproveOnce))]);
        for (local, remote, home) in [(&unresolved, &resolved, true), (&resolved, &unresolved, false)] {
            let out = merge_sessions(local, remote, home);
            match &out.session.timeline[0] {
                TimelineEntry::Gate { request } => assert_eq!(request.resolved, Some(ApprovalDecision::ApproveOnce)),
                other => panic!("expected gate, got {other:?}"),
            }
        }
    }

    #[test]
    fn home_copy_wins_conflicting_entry() {
        let local = sess(vec![reply(5, 1, "home text")]);
        let remote = sess(vec![reply(5, 1, "other text")]);
        assert_eq!(text_of(&merge_sessions(&local, &remote, true).session.timeline[0]), "home text");
        assert_eq!(text_of(&merge_sessions(&local, &remote, false).session.timeline[0]), "other text");
    }

    #[test]
    fn newer_epoch_replaces_timeline() {
        let mut local = sess(vec![prompt(1, 1, "a"), reply(2, 2, "b"), prompt(3, 3, "c")]);
        local.history_epoch = Some(HistoryEpoch { id: Uuid::from_u128(100), at: t(1) });
        let mut remote = sess(vec![prompt(1, 1, "a")]);
        remote.history_epoch = Some(HistoryEpoch { id: Uuid::from_u128(200), at: t(10) });
        let out = merge_sessions(&local, &remote, true);
        assert_eq!(keys(&out.session), vec![1]);
        assert_eq!(out.session.history_epoch.as_ref().map(|e| e.id.as_u128()), Some(200));
    }

    #[test]
    fn entries_after_rewrite_are_kept() {
        let mut local = sess(vec![prompt(1, 1, "a"), reply(2, 2, "b"), prompt(4, 20, "d")]);
        local.history_epoch = Some(HistoryEpoch { id: Uuid::from_u128(100), at: t(1) });
        let mut remote = sess(vec![prompt(1, 1, "a")]);
        remote.history_epoch = Some(HistoryEpoch { id: Uuid::from_u128(200), at: t(10) });
        let out = merge_sessions(&local, &remote, true);
        assert_eq!(keys(&out.session), vec![1, 4]);
    }

    #[test]
    fn turns_renumbered_after_merge() {
        let local = sess(vec![prompt(1, 1, "p1"), reply(2, 2, "r1")]);
        let remote = sess(vec![prompt(3, 3, "p2"), reply(4, 4, "r2")]);
        let out = merge_sessions(&local, &remote, true);
        let turns: Vec<u32> = out
            .session
            .timeline
            .iter()
            .map(|e| match e {
                TimelineEntry::UserPrompt { turn, .. } | TimelineEntry::AssistantMessage { turn, .. } => turn.to_owned(),
                _ => 0,
            })
            .collect();
        assert_eq!(turns, vec![1, 1, 2, 2]);
    }

    #[test]
    fn merge_metadata_tie_prefers_home() {
        let mut local = sess(vec![]);
        local.name = "home name".into();
        let mut remote = sess(vec![]);
        remote.name = "other name".into();
        assert_eq!(merge_sessions(&local, &remote, true).session.name, "home name");
        assert_eq!(merge_sessions(&local, &remote, false).session.name, "other name");
        // A newer edit wins regardless of home.
        remote.updated_at = t(200);
        assert_eq!(merge_sessions(&local, &remote, true).session.name, "other name");
    }

    #[test]
    fn digest_stable_and_sensitive() {
        let x = sess(vec![prompt(1, 1, "a"), gate(2, 2, None)]);
        assert_eq!(session_digest(&x), session_digest(&x.clone()));
        let y = sess(vec![prompt(1, 1, "a"), gate(2, 2, Some(ApprovalDecision::Deny))]);
        assert_ne!(session_digest(&x), session_digest(&y));
    }
}
