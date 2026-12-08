# OXIDE — Rust Multi-Agent Control Center Architecture

## Overview

**OXIDE** is a Rust-first, local-first multi-agent control center designed to unify subscription CLI agents (Claude Code, Codex CLI, Gemini CLI, OpenCode), direct cloud APIs (Groq, OpenRouter, OpenAI, Anthropic, Google), and local GPU servers (vLLM, Ollama, llama.cpp) under one sleek, keyboard-driven interface.

## Workspace Layout

```text
oxide/
├── Cargo.toml                   # Workspace root with strict lints (unsafe_code = forbid)
├── crates/
│   ├── oxide-protocol/          # Strongly-typed shared contracts (Session, Events, Tasks, Voice, MCP, Quota)
│   ├── oxide-core/              # Core async engine:
│   │   ├── drivers/             # AgentDriver trait (CLI subprocess drivers + OpenAI-compatible HTTP/local driver)
│   │   ├── voice/               # SttProvider & TtsProvider traits (Local + Cloud/API)
│   │   ├── storage/             # Bundled SQLite store (sessions, events, cross-driver project memory, spend ledger)
│   │   ├── worktree/            # Git worktree isolation & per-turn checkpoint/rewind manager
│   │   ├── mcp/                 # MCP server registry (stdio & HTTP)
│   │   ├── extensions/          # ~/.oxide/ hot-loadable external themes, skills, and custom agents
│   │   ├── ports/               # Local dev-server auto-port detector
│   │   ├── report/              # 1-click Markdown Session / PR report generator
│   │   └── engine.rs            # Central coordinator, broadcast event bus, execution gates, cancellation tokens
│   ├── oxide-daemon/            # Axum HTTP + WebSocket server (serves Desktop UI, `ox` CLI, and future Android Remote)
│   └── oxide-cli/               # Companion `ox` CLI (`ox status`, `ox run`, `ox export`, etc.)
└── ui/                          # Bespoke OXIDE frontend (7 visual engines × 3 schemes + reactive backdrops)
```

## Core Design Principles (Bug-Proofing)

1. **Zero `unsafe` across the entire workspace** (`unsafe_code = "forbid"`).
2. **Typed Error Boundaries:** Every subsystem uses `thiserror` with structured `OxideError` variants—no silent `unwrap()` panics in runtime paths.
3. **Cancellation-First Execution:** Every running agent turn owns a `tokio_util::sync::CancellationToken` so pressing **Stop (`Esc`)** cleanly aborts both HTTP streams and child CLI processes without orphan zombies.
4. **Execution Gates & Checkpoints:** Destructive shell/PC actions pause on a `oneshot::Sender<ApprovalDecision>` channel until explicitly approved or denied, and every turn records a checkpoint ID for 1-click rewind.
5. **Daemon-First Protocol:** Desktop (Tauri/Browser), CLI (`ox`), and the future Android companion app all speak the exact same versioned JSON/WebSocket protocol exposed by `oxide-daemon`.
