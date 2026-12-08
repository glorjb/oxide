use chrono::Utc;
use oxide_protocol::{
    ApprovalDecision, ApprovalRequest, AutonomyMode, CreateSessionRequest, DetectedPort,
    DriverKind, ExtensionsCatalog, GateKind, McpServerConfig, MemoryEntry, OxideEvent,
    ProviderSettings, QuotaSnapshot, SendPromptRequest, Session, SessionStatus, SessionUsage,
    TaskStatus, TaskStep, TimelineEntry, VoiceConfig, Workspace,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::drivers::{
    AgentDriver, CliAgentDriver, DriverRequest, DriverStreamEvent, GateChecker, HistoryMessage,
    MockAgentDriver, OpenAiCompatDriver, discover_codex_models, generate_session_title,
    probe_driver_quotas,
};
use crate::error::{OxideError, OxideResult};
use crate::extensions::{default_oxide_home, load_extensions};
use crate::ports::scan_local_dev_ports;
use crate::report::export_session_markdown;
use crate::storage::OxideStore;
use crate::voice::validate_voice_config;
use crate::worktree::{commit_all, merge_branch_ff};

/// Central Rust orchestrator for OXIDE.
/// Powers Desktop UI, `ox` CLI, and future Android Remote clients over one unified event bus.
pub struct OxideEngine {
    store: Arc<OxideStore>,
    oxide_home: PathBuf,
    sessions: RwLock<HashMap<Uuid, Session>>,
    cancellations: RwLock<HashMap<Uuid, CancellationToken>>,
    pending_gates: RwLock<HashMap<Uuid, oneshot::Sender<ApprovalDecision>>>,
    events_tx: broadcast::Sender<OxideEvent>,
    pc_control_armed: RwLock<bool>,
}

impl OxideEngine {
    pub fn new(store: OxideStore, oxide_home: Option<PathBuf>) -> OxideResult<Arc<Self>> {
        let loaded = store.load_sessions()?;
        let mut map = HashMap::new();
        for s in loaded {
            map.insert(s.id, s);
        }
        let (events_tx, _) = broadcast::channel(512);
        Ok(Arc::new(Self {
            store: Arc::new(store),
            oxide_home: oxide_home.unwrap_or_else(default_oxide_home),
            sessions: RwLock::new(map),
            cancellations: RwLock::new(HashMap::new()),
            pending_gates: RwLock::new(HashMap::new()),
            events_tx,
            pc_control_armed: RwLock::new(false),
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OxideEvent> {
        self.events_tx.subscribe()
    }

    fn emit(&self, event: OxideEvent) {
        let _ = self.events_tx.send(event);
    }

    pub async fn list_sessions(&self) -> Vec<Session> {
        let mut items: Vec<Session> = self.sessions.read().await.values().cloned().collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        items
    }

    pub async fn get_session(&self, id: Uuid) -> OxideResult<Session> {
        self.sessions
            .read()
            .await
            .get(&id)
            .cloned()
            .ok_or(OxideError::SessionNotFound(id))
    }

    pub async fn delete_session(&self, id: Uuid) -> OxideResult<()> {
        if let Some(token) = self.cancellations.write().await.remove(&id) {
            token.cancel();
        }
        let removed = self.sessions.write().await.remove(&id);
        if removed.is_none() {
            return Err(OxideError::SessionNotFound(id));
        }
        self.store.delete_session(id)?;
        Ok(())
    }

    pub async fn toggle_archive(&self, id: Uuid) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&id)
            .ok_or(OxideError::SessionNotFound(id))?;
        sess.archived = !sess.archived;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub fn list_workspaces(&self) -> OxideResult<Vec<Workspace>> {
        self.store.list_workspaces()
    }

    pub fn add_workspace(&self, path: &str, name: Option<&str>) -> OxideResult<Workspace> {
        if !std::path::Path::new(path).is_dir() {
            return Err(OxideError::InvalidInput(format!(
                "workspace folder does not exist: {path}"
            )));
        }
        self.store.add_workspace(path, name)
    }

    pub fn delete_workspace(&self, id: Uuid) -> OxideResult<()> {
        self.store.delete_workspace(id)
    }

    pub async fn create_session(&self, req: CreateSessionRequest) -> OxideResult<Session> {
        if req.repo_path.trim().is_empty() {
            return Err(OxideError::InvalidInput("repo_path cannot be empty".into()));
        }
        let id = Uuid::new_v4();
        let short = &id.to_string()[..6];
        let has_custom_name = req.name.as_deref().is_some_and(|s| !s.trim().is_empty());
        let name = req
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("New Chat ({short})"));
        let branch = if req.isolate_worktree.unwrap_or(true) {
            format!("wt/{}", sanitize_branch(&name))
        } else {
            "main".into()
        };
        let model = req
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| default_model_for(&req.driver));
        let now = Utc::now();

        let session = Session {
            id,
            name,
            repo_path: req.repo_path,
            branch,
            driver: req.driver,
            model,
            autonomy: req.autonomy.unwrap_or(AutonomyMode::Ask),
            status: SessionStatus::Idle,
            archived: false,
            title_generated: has_custom_name,
            cli_session_id: None,
            thinking_text: None,
            tasks: Vec::new(),
            timeline: Vec::new(),
            usage: SessionUsage::default(),
            created_at: now,
            updated_at: now,
        };

        self.store.save_session(&session)?;
        self.sessions.write().await.insert(id, session.clone());
        self.emit(OxideEvent::SessionCreated {
            session: session.clone(),
        });
        Ok(session)
    }

    pub async fn switch_driver(
        &self,
        session_id: Uuid,
        driver: DriverKind,
        model: Option<String>,
    ) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.driver = driver.clone();
        sess.model = model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| default_model_for(&driver));
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub async fn set_autonomy(
        &self,
        session_id: Uuid,
        autonomy: AutonomyMode,
    ) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.autonomy = autonomy;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    pub async fn set_repo_path(
        &self,
        session_id: Uuid,
        repo_path: String,
    ) -> OxideResult<Session> {
        let path = std::path::Path::new(&repo_path);
        if !path.is_dir() {
            return Err(OxideError::InvalidInput(format!(
                "directory does not exist: {repo_path}"
            )));
        }
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.repo_path = repo_path;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Cancels an actively thinking/running session cleanly without leaving orphan processes.
    pub async fn stop_session(&self, session_id: Uuid) -> OxideResult<Session> {
        if let Some(token) = self.cancellations.write().await.remove(&session_id) {
            token.cancel();
        }
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.status = SessionStatus::Idle;
        sess.thinking_text = None;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Rewinds a session timeline back to a specific checkpoint ID (1-click undo).
    pub async fn rewind_checkpoint(
        &self,
        session_id: Uuid,
        checkpoint_id: &str,
    ) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        let pos = sess
            .timeline
            .iter()
            .position(|entry| match entry {
                TimelineEntry::AssistantMessage {
                    checkpoint_id: Some(cp),
                    ..
                } => cp == checkpoint_id,
                _ => false,
            })
            .ok_or_else(|| OxideError::CheckpointNotFound(checkpoint_id.to_string()))?;

        sess.timeline.truncate(pos + 1);
        sess.status = SessionStatus::ReadyToReview;
        sess.thinking_text = None;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Sends a user prompt to a session, streaming live Thinking, Tasklist, and Assistant updates.
    pub async fn send_prompt(
        self: &Arc<Self>,
        session_id: Uuid,
        req: SendPromptRequest,
    ) -> OxideResult<Session> {
        if req.text.trim().is_empty() {
            return Err(OxideError::InvalidInput("prompt text cannot be empty".into()));
        }
        if req.text.trim().eq_ignore_ascii_case("/compact") {
            return self.compact_session(session_id).await;
        }

        // Cancel any previous in-flight run on the same session
        if let Some(old) = self.cancellations.write().await.remove(&session_id) {
            old.cancel();
        }
        let cancel = CancellationToken::new();
        self.cancellations
            .write()
            .await
            .insert(session_id, cancel.clone());

        let (turn, repo_path, driver_kind, model, history, cli_session_id, autonomy, needs_title) = {
            let mut sessions = self.sessions.write().await;
            let sess = sessions
                .get_mut(&session_id)
                .ok_or(OxideError::SessionNotFound(session_id))?;

            let prior_history: Vec<HistoryMessage> = sess
                .timeline
                .iter()
                .filter_map(|e| match e {
                    TimelineEntry::UserPrompt { text, .. } => Some(HistoryMessage {
                        role: "user".into(),
                        content: text.clone(),
                    }),
                    TimelineEntry::AssistantMessage { text, .. } => Some(HistoryMessage {
                        role: "assistant".into(),
                        content: text.clone(),
                    }),
                    _ => None,
                })
                .collect();

            let next_turn = sess
                .timeline
                .iter()
                .filter(|e| matches!(e, TimelineEntry::UserPrompt { .. }))
                .count() as u32
                + 1;

            let user_entry = TimelineEntry::UserPrompt {
                id: Uuid::new_v4(),
                turn: next_turn,
                text: req.text.clone(),
                attachments: req.attachments.clone(),
                created_at: Utc::now(),
            };
            sess.timeline.push(user_entry.clone());
            sess.status = SessionStatus::Thinking;
            sess.thinking_text = Some("Analyzing prompt, repo context, and project memory...".into());
            sess.tasks = vec![
                TaskStep {
                    id: "step-1".into(),
                    title: "Load cross-driver project memory & repo context".into(),
                    status: TaskStatus::Done,
                },
                TaskStep {
                    id: "step-2".into(),
                    title: format!("Run {} driver", sess.driver.display_name()),
                    status: TaskStatus::InProgress,
                },
                TaskStep {
                    id: "step-3".into(),
                    title: "Save checkpoint & prepare review".into(),
                    status: TaskStatus::Pending,
                },
            ];
            sess.updated_at = Utc::now();

            self.store.save_session(sess)?;
            self.emit(OxideEvent::TimelineAppended {
                session_id,
                entry: user_entry,
            });
            self.emit(OxideEvent::TasksUpdated {
                session_id,
                tasks: sess.tasks.clone(),
            });
            self.emit(OxideEvent::ThinkingDelta {
                session_id,
                text: sess.thinking_text.clone().unwrap_or_default(),
            });
            self.emit(OxideEvent::SessionUpdated {
                session: sess.clone(),
            });

            (
                next_turn,
                sess.repo_path.clone(),
                sess.driver.clone(),
                sess.model.clone(),
                prior_history,
                sess.cli_session_id.clone(),
                sess.autonomy,
                !sess.title_generated,
            )
        };

        // Gather cross-driver project memory for this repo
        let memories = self.store.list_memory(Some(&repo_path)).unwrap_or_default();
        let memory_context = if memories.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = memories
                .iter()
                .map(|m| format!("- {}: {}", m.key, m.value))
                .collect();
            format!("Project Memory:\n{}", lines.join("\n"))
        };

        // Inject attached file contents so every driver (CLI, Groq, Local) can read attached files
        let mut full_prompt = req.text.clone();
        if !req.attachments.is_empty() {
            full_prompt.push_str("\n\nAttached files:\n");
            for path_str in &req.attachments {
                let p = std::path::Path::new(path_str);
                if let Ok(bytes) = std::fs::read(p) {
                    let slice = if bytes.len() > 32_768 {
                        &bytes[..32_768]
                    } else {
                        &bytes[..]
                    };
                    let body = String::from_utf8_lossy(slice);
                    full_prompt.push_str(&format!("\n--- FILE: {path_str} ---\n{body}\n"));
                } else {
                    full_prompt.push_str(&format!("\n--- FILE: {path_str} (path reference) ---\n"));
                }
            }
        }

        let provider_cfg = self.get_provider_settings();
        let explicit_model = (!model.trim().is_empty() && model != "default").then(|| model.clone());
        let effective_model = match driver_kind {
            DriverKind::GroqApi => explicit_model
                .or_else(|| (!provider_cfg.groq_model.trim().is_empty()).then(|| provider_cfg.groq_model.clone()))
                .unwrap_or_else(|| "llama-3.3-70b-versatile".into()),
            DriverKind::OpenAiCompatible => explicit_model
                .or_else(|| (!provider_cfg.openai_model.trim().is_empty()).then(|| provider_cfg.openai_model.clone()))
                .unwrap_or_else(|| "gpt-4.1".into()),
            DriverKind::LocalServer => explicit_model
                .or_else(|| (!provider_cfg.local_model.trim().is_empty()).then(|| provider_cfg.local_model.clone()))
                .unwrap_or_else(|| "qwen2.5-coder-32b".into()),
            _ => explicit_model.unwrap_or_else(|| model.clone()),
        };

        // Live stream forwarder for Thinking, AssistantDelta, and native ToolCall events
        let (stream_tx, mut stream_rx) = mpsc::unbounded_channel::<DriverStreamEvent>();
        let engine_ref = Arc::clone(self);
        let stream_task = tokio::spawn(async move {
            let mut recorded_tools = Vec::new();
            while let Some(ev) = stream_rx.recv().await {
                match ev {
                    DriverStreamEvent::Thinking(text) => {
                        engine_ref.emit(OxideEvent::ThinkingDelta { session_id, text });
                    }
                    DriverStreamEvent::AssistantDelta(chunk) => {
                        engine_ref.emit(OxideEvent::AssistantDelta { session_id, chunk });
                    }
                    DriverStreamEvent::ToolCall {
                        tool_name,
                        detail,
                        output,
                        duration_ms,
                        ok,
                    } => {
                        let entry = TimelineEntry::ToolCall {
                            id: Uuid::new_v4(),
                            tool_name,
                            detail,
                            output,
                            duration_ms,
                            ok,
                            created_at: Utc::now(),
                        };
                        engine_ref.emit(OxideEvent::TimelineAppended {
                            session_id,
                            entry: entry.clone(),
                        });
                        recorded_tools.push(entry);
                    }
                }
            }
            recorded_tools
        });

        let gate_engine = Arc::clone(self);
        let gate_checker: GateChecker = Arc::new(move |kind, summary, detail| {
            let eng = Arc::clone(&gate_engine);
            Box::pin(async move {
                let rx = eng.request_approval(session_id, kind, summary, detail).await?;
                rx.await.map_err(|_| OxideError::Cancelled)
            })
        });

        let driver = build_driver(&driver_kind, &provider_cfg, Some(&effective_model));
        let started = std::time::Instant::now();
        let exec_res = driver
            .execute(
                DriverRequest {
                    prompt: full_prompt,
                    history,
                    model: effective_model,
                    repo_path,
                    memory_context,
                    system_rules: None,
                    cli_session_id,
                    autonomy,
                    gate_checker: Some(gate_checker),
                },
                Some(stream_tx),
                cancel,
            )
            .await;

        let streamed_tools = stream_task.await.unwrap_or_default();
        self.cancellations.write().await.remove(&session_id);

        match exec_res {
            Ok(resp) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let cp_id = format!("cp-{}", &Uuid::new_v4().to_string()[..6]);
                let generated_title = if needs_title {
                    Some(generate_session_title(&req.text, &resp.reply_text, &provider_cfg).await)
                } else {
                    None
                };

                let mut sessions = self.sessions.write().await;
                let sess = sessions
                    .get_mut(&session_id)
                    .ok_or(OxideError::SessionNotFound(session_id))?;

                if let Some(title) = generated_title {
                    sess.name = title.clone();
                    sess.title_generated = true;
                    if sess.branch.starts_with("wt/") {
                        sess.branch = format!("wt/{}", sanitize_branch(&title));
                    }
                }

                for tool_entry in streamed_tools {
                    sess.timeline.push(tool_entry);
                }

                if let Some(reason) = resp.reasoning_summary {
                    let think_entry = TimelineEntry::Thinking {
                        id: Uuid::new_v4(),
                        duration_ms: elapsed_ms,
                        summary: reason,
                        created_at: Utc::now(),
                    };
                    sess.timeline.push(think_entry.clone());
                    self.emit(OxideEvent::TimelineAppended {
                        session_id,
                        entry: think_entry,
                    });
                }

                let reply_entry = TimelineEntry::AssistantMessage {
                    id: Uuid::new_v4(),
                    turn,
                    text: resp.reply_text,
                    checkpoint_id: Some(cp_id),
                    created_at: Utc::now(),
                };
                sess.timeline.push(reply_entry.clone());
                sess.thinking_text = None;
                sess.status = SessionStatus::ReadyToReview;
                if let Some(cid) = resp.cli_session_id {
                    sess.cli_session_id = Some(cid);
                }
                for step in &mut sess.tasks {
                    step.status = TaskStatus::Done;
                }
                sess.usage.input_tokens += resp.input_tokens;
                sess.usage.output_tokens += resp.output_tokens;
                sess.usage.estimated_usd += resp.estimated_usd;
                sess.updated_at = Utc::now();

                let updated = sess.clone();
                drop(sessions);

                self.store.save_session(&updated)?;
                self.emit(OxideEvent::TimelineAppended {
                    session_id,
                    entry: reply_entry,
                });
                self.emit(OxideEvent::TasksUpdated {
                    session_id,
                    tasks: updated.tasks.clone(),
                });
                self.emit(OxideEvent::SessionUpdated {
                    session: updated.clone(),
                });
                Ok(updated)
            }
            Err(OxideError::Cancelled) => self.get_session(session_id).await,
            Err(err) => {
                let mut sessions = self.sessions.write().await;
                if let Some(sess) = sessions.get_mut(&session_id) {
                    sess.status = SessionStatus::Error;
                    sess.thinking_text = None;
                    if let Some(step) = sess
                        .tasks
                        .iter_mut()
                        .find(|t| t.status == TaskStatus::InProgress)
                    {
                        step.status = TaskStatus::Failed;
                    }
                    sess.timeline.push(TimelineEntry::ToolCall {
                        id: Uuid::new_v4(),
                        tool_name: "driver_error".into(),
                        detail: err.to_string(),
                        output: String::new(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        ok: false,
                        created_at: Utc::now(),
                    });
                    sess.updated_at = Utc::now();
                    let _ = self.store.save_session(sess);
                    self.emit(OxideEvent::SessionUpdated {
                        session: sess.clone(),
                    });
                }
                Err(err)
            }
        }
    }

    /// Creates an execution gate (for shell commands, PC control, etc.) and waits for approval.
    pub async fn request_approval(
        &self,
        session_id: Uuid,
        kind: GateKind,
        summary: String,
        detail: String,
    ) -> OxideResult<oneshot::Receiver<ApprovalDecision>> {
        let gate_id = Uuid::new_v4();
        let req = ApprovalRequest {
            gate_id,
            session_id,
            kind,
            summary,
            detail,
            created_at: Utc::now(),
            resolved: None,
        };
        let (tx, rx) = oneshot::channel();
        self.pending_gates.write().await.insert(gate_id, tx);

        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        sess.status = SessionStatus::NeedsApproval;
        sess.timeline.push(TimelineEntry::Gate {
            request: req.clone(),
        });
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::ApprovalRequested { request: req });
        self.emit(OxideEvent::SessionUpdated { session: updated });
        Ok(rx)
    }

    pub async fn resolve_approval(
        &self,
        gate_id: Uuid,
        decision: ApprovalDecision,
    ) -> OxideResult<()> {
        let tx = self
            .pending_gates
            .write()
            .await
            .remove(&gate_id)
            .ok_or(OxideError::GateNotFound(gate_id))?;

        let _ = tx.send(decision);

        let mut sessions = self.sessions.write().await;
        for sess in sessions.values_mut() {
            let mut touched = false;
            for entry in &mut sess.timeline {
                if let TimelineEntry::Gate { request } = entry
                    && request.gate_id == gate_id
                {
                    request.resolved = Some(decision);
                    touched = true;
                }
            }
            if touched {
                sess.status = SessionStatus::ReadyToReview;
                sess.updated_at = Utc::now();
                let updated = sess.clone();
                let _ = self.store.save_session(&updated);
                self.emit(OxideEvent::ApprovalResolved {
                    gate_id,
                    session_id: updated.id,
                    decision,
                });
                self.emit(OxideEvent::SessionUpdated { session: updated });
                break;
            }
        }
        Ok(())
    }

    pub async fn export_report(&self, session_id: Uuid) -> OxideResult<String> {
        let sess = self.get_session(session_id).await?;
        Ok(export_session_markdown(&sess))
    }

    /// Condenses a long session timeline into a concise summary entry to free context tokens.
    pub async fn compact_session(&self, session_id: Uuid) -> OxideResult<Session> {
        let mut sessions = self.sessions.write().await;
        let sess = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;

        let prev_count = sess.timeline.len();
        let mut bullets = Vec::new();
        for entry in &sess.timeline {
            match entry {
                TimelineEntry::UserPrompt { turn, text, .. } => {
                    let clip: String = text.chars().take(120).collect();
                    bullets.push(format!("- Turn #{turn} user: {clip}"));
                }
                TimelineEntry::AssistantMessage { turn, text, .. } => {
                    let clip: String = text.chars().take(140).collect();
                    bullets.push(format!("- Turn #{turn} assistant: {clip}"));
                }
                _ => {}
            }
        }
        let summary_text = if bullets.is_empty() {
            "Context compacted (session had no prior turns).".to_string()
        } else {
            format!(
                "**Context Compacted** ({prev_count} entries → 1 summary):\n\n{}",
                bullets.into_iter().rev().take(8).rev().collect::<Vec<_>>().join("\n")
            )
        };

        let cp_id = format!("cp-{}", &Uuid::new_v4().to_string()[..6]);
        sess.timeline = vec![TimelineEntry::AssistantMessage {
            id: Uuid::new_v4(),
            turn: 1,
            text: summary_text,
            checkpoint_id: Some(cp_id),
            created_at: Utc::now(),
        }];
        sess.status = SessionStatus::Idle;
        sess.thinking_text = None;
        sess.updated_at = Utc::now();
        let updated = sess.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok(updated)
    }

    /// Stages and commits all changes in the session's repository.
    pub async fn commit_session(&self, session_id: Uuid, message: &str) -> OxideResult<String> {
        let sess = self.get_session(session_id).await?;
        let dir = std::path::Path::new(&sess.repo_path);
        commit_all(dir, message).await
    }

    /// Merges the session's worktree branch (if present) and marks the session as Merged.
    pub async fn merge_session(&self, session_id: Uuid) -> OxideResult<(Session, String)> {
        let sess = self.get_session(session_id).await?;
        let dir = std::path::Path::new(&sess.repo_path);
        let msg = merge_branch_ff(dir, &sess.branch).await?;

        let mut sessions = self.sessions.write().await;
        let target = sessions
            .get_mut(&session_id)
            .ok_or(OxideError::SessionNotFound(session_id))?;
        target.status = SessionStatus::Merged;
        for step in &mut target.tasks {
            step.status = TaskStatus::Done;
        }
        target.updated_at = Utc::now();
        let updated = target.clone();
        drop(sessions);

        self.store.save_session(&updated)?;
        self.emit(OxideEvent::SessionUpdated {
            session: updated.clone(),
        });
        Ok((updated, msg))
    }

    pub fn list_memory(&self, repo_path: Option<&str>) -> OxideResult<Vec<MemoryEntry>> {
        self.store.list_memory(repo_path)
    }

    pub fn upsert_memory(
        &self,
        repo_path: &str,
        key: &str,
        value: &str,
        source_driver: DriverKind,
    ) -> OxideResult<MemoryEntry> {
        self.store.upsert_memory(repo_path, key, value, source_driver)
    }

    pub fn list_mcps(&self) -> OxideResult<Vec<McpServerConfig>> {
        self.store.load_mcps()
    }

    pub fn toggle_mcp(&self, id: &str) -> OxideResult<Vec<McpServerConfig>> {
        let mut all = self.store.load_mcps()?;
        let mut found = false;
        for m in &mut all {
            if m.id == id {
                m.enabled = !m.enabled;
                self.store.save_mcp(m)?;
                found = true;
            }
        }
        if !found {
            return Err(OxideError::InvalidInput(format!("unknown MCP server: {id}")));
        }
        Ok(all)
    }

    pub fn get_voice_config(&self) -> OxideResult<VoiceConfig> {
        self.store.load_voice_config()
    }

    pub fn update_voice_config(&self, cfg: VoiceConfig) -> OxideResult<VoiceConfig> {
        validate_voice_config(&cfg)?;
        self.store.save_voice_config(&cfg)?;
        Ok(cfg)
    }

    pub async fn get_quotas(&self) -> Vec<QuotaSnapshot> {
        let today_usd: f64 = self
            .sessions
            .read()
            .await
            .values()
            .map(|s| s.usage.estimated_usd)
            .sum();
        let mut snapshots = probe_driver_quotas(today_usd);
        if let Ok(Some(saved)) = self.store.load_kv_json("provider_limits")
            && let Some(arr) = saved.as_array()
        {
            for item in arr {
                let Some(prov) = item.get("provider").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(target) = snapshots.iter_mut().find(|s| s.provider == prov) {
                    if let Some(fh) = item.get("five_hour_percent_remaining").and_then(|v| v.as_f64()) {
                        target.five_hour_percent_remaining = Some(fh as f32);
                    }
                    if let Some(wk) = item.get("weekly_percent_remaining").and_then(|v| v.as_f64()) {
                        target.weekly_percent_remaining = Some(wk as f32);
                    }
                    if let Some(b) = item.get("usd_monthly_budget").and_then(|v| v.as_f64()) {
                        target.usd_monthly_budget = Some(b);
                    }
                }
            }
        }
        snapshots
    }

    pub fn save_provider_limits(&self, limits: serde_json::Value) -> OxideResult<()> {
        self.store.save_kv_json("provider_limits", &limits)
    }

    pub fn get_provider_settings(&self) -> ProviderSettings {
        self.store
            .load_kv_json("provider_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    pub fn save_provider_settings(&self, cfg: &ProviderSettings) -> OxideResult<()> {
        let val = serde_json::to_value(cfg)?;
        self.store.save_kv_json("provider_settings", &val)
    }

    pub async fn detect_ports(&self) -> Vec<DetectedPort> {
        let ports = scan_local_dev_ports().await;
        self.emit(OxideEvent::PortsDetected {
            ports: ports.clone(),
        });
        ports
    }

    pub fn list_extensions(&self) -> ExtensionsCatalog {
        load_extensions(&self.oxide_home)
    }

    /// Global emergency kill-switch for PC Control skill.
    pub async fn halt_pc_control(&self, reason: impl Into<String>) {
        *self.pc_control_armed.write().await = false;
        self.emit(OxideEvent::PcControlHalted {
            reason: reason.into(),
        });
    }

    pub async fn set_pc_control_armed(&self, armed: bool) -> bool {
        *self.pc_control_armed.write().await = armed;
        armed
    }

    pub async fn is_pc_control_armed(&self) -> bool {
        *self.pc_control_armed.read().await
    }
}

fn build_driver(
    kind: &DriverKind,
    cfg: &ProviderSettings,
    session_model: Option<&str>,
) -> Box<dyn AgentDriver> {
    let pick_cli_model = |fallback: &str| -> Option<String> {
        let m = session_model
            .filter(|s| !s.trim().is_empty() && *s != "default")
            .unwrap_or(fallback)
            .trim();
        (!m.is_empty() && m != "default").then(|| m.to_string())
    };
    match kind {
        DriverKind::ClaudeCli => Box::new(CliAgentDriver::new(
            DriverKind::ClaudeCli,
            pick_cli_model(&cfg.claude_model),
            vec![],
        )),
        DriverKind::CodexCli => Box::new(CliAgentDriver::new(
            DriverKind::CodexCli,
            pick_cli_model(&cfg.codex_model),
            vec![],
        )),
        DriverKind::GeminiCli => {
            let mut env = Vec::new();
            if !cfg.gemini_api_key.trim().is_empty() {
                env.push(("GEMINI_API_KEY".into(), cfg.gemini_api_key.clone()));
            }
            Box::new(CliAgentDriver::new(
                DriverKind::GeminiCli,
                pick_cli_model(&cfg.gemini_model),
                env,
            ))
        }
        DriverKind::OpenCodeCli => Box::new(CliAgentDriver::new(
            DriverKind::OpenCodeCli,
            None,
            vec![],
        )),
        DriverKind::GroqApi => Box::new(OpenAiCompatDriver::groq(Some(cfg.groq_api_key.clone()))),
        DriverKind::LocalServer => {
            let url = if !cfg.local_base_url.trim().is_empty() {
                cfg.local_base_url.clone()
            } else {
                std::env::var("OXIDE_LOCAL_URL")
                    .unwrap_or_else(|_| "http://127.0.0.1:8000/v1".into())
            };
            Box::new(OpenAiCompatDriver::local_server(url))
        }
        DriverKind::OpenAiCompatible => {
            let url = if !cfg.openai_base_url.trim().is_empty() {
                cfg.openai_base_url.clone()
            } else {
                std::env::var("OXIDE_OPENAI_BASE_URL")
                    .unwrap_or_else(|_| "https://api.openai.com/v1".into())
            };
            Box::new(OpenAiCompatDriver::custom(
                url,
                Some(cfg.openai_api_key.clone()),
                Some("OPENAI_API_KEY".into()),
            ))
        }
        DriverKind::Mock => Box::new(MockAgentDriver::default()),
    }
}

fn default_model_for(kind: &DriverKind) -> String {
    match kind {
        DriverKind::ClaudeCli => "sonnet".into(),
        DriverKind::CodexCli => discover_codex_models()
            .into_iter()
            .next()
            .unwrap_or_else(|| "default".into()),
        DriverKind::GeminiCli => "gemini-2.5-pro".into(),
        DriverKind::OpenCodeCli => "opencode-default".into(),
        DriverKind::GroqApi => "llama-3.3-70b-versatile".into(),
        DriverKind::OpenAiCompatible => "gpt-4.1".into(),
        DriverKind::LocalServer => "qwen2.5-coder-32b".into(),
        DriverKind::Mock => "oxide-sim-v1".into(),
    }
}

fn sanitize_branch(name: &str) -> String {
    let cleaned: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "task".into()
    } else {
        trimmed.chars().take(28).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn full_session_lifecycle_prompt_checkpoint_rewind_and_report() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, None).expect("engine");

        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("auth fix".into()),
                repo_path: ".".into(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: Some(AutonomyMode::Ask),
                isolate_worktree: Some(true),
            })
            .await
            .expect("create session");
        assert_eq!(sess.branch, "wt/auth-fix");

        let after_turn1 = engine
            .send_prompt(
                sess.id,
                SendPromptRequest {
                    text: "Fix JWT refresh race".into(),
                    attachments: vec![],
                },
            )
            .await
            .expect("turn 1");
        assert_eq!(after_turn1.status, SessionStatus::ReadyToReview);
        assert_eq!(after_turn1.tasks.len(), 3);
        assert!(after_turn1.tasks.iter().all(|t| t.status == TaskStatus::Done));

        let cp1 = after_turn1
            .timeline
            .iter()
            .find_map(|e| match e {
                TimelineEntry::AssistantMessage {
                    checkpoint_id: Some(cp),
                    ..
                } => Some(cp.clone()),
                _ => None,
            })
            .expect("checkpoint 1");

        let after_turn2 = engine
            .send_prompt(
                sess.id,
                SendPromptRequest {
                    text: "Add concurrency test".into(),
                    attachments: vec![],
                },
            )
            .await
            .expect("turn 2");
        assert!(after_turn2.timeline.len() > after_turn1.timeline.len());

        let rewound = engine
            .rewind_checkpoint(sess.id, &cp1)
            .await
            .expect("rewind");
        assert_eq!(rewound.timeline.len(), after_turn1.timeline.len());

        let md = engine.export_report(sess.id).await.expect("report");
        assert!(md.contains("OXIDE Session Report"));
        assert!(md.contains("Fix JWT refresh race"));
    }

    #[tokio::test]
    async fn execution_gate_approval_roundtrip() {
        let store = OxideStore::open_in_memory().expect("store");
        let engine = OxideEngine::new(store, None).expect("engine");
        let sess = engine
            .create_session(CreateSessionRequest {
                name: Some("gate-test".into()),
                repo_path: ".".into(),
                driver: DriverKind::Mock,
                model: None,
                autonomy: None,
                isolate_worktree: None,
            })
            .await
            .expect("session");

        let rx = engine
            .request_approval(
                sess.id,
                GateKind::ShellCommand,
                "cargo test".into(),
                "Run test suite".into(),
            )
            .await
            .expect("request gate");

        let current = engine.get_session(sess.id).await.expect("get");
        assert_eq!(current.status, SessionStatus::NeedsApproval);
        let gate_id = current
            .timeline
            .iter()
            .find_map(|e| match e {
                TimelineEntry::Gate { request } => Some(request.gate_id),
                _ => None,
            })
            .expect("gate_id");

        engine
            .resolve_approval(gate_id, ApprovalDecision::ApproveOnce)
            .await
            .expect("resolve");
        assert_eq!(rx.await.expect("decision"), ApprovalDecision::ApproveOnce);
    }
}
