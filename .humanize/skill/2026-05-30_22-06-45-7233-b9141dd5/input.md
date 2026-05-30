# Ask Codex Input

## Question

You are reviewing a design draft for an implementation plan. Analyze it critically.

## Repository Context
- Repository: watcher (greenfield Rust CLI project)
- Purpose: A local-first open-source project intelligence tool that tracks GitHub PR/Issue updates and generates LLM-powered daily digest reports
- Current state: No existing code — this is a from-scratch implementation
- Draft specifies: Rust with clap, serde, toml, reqwest, tokio, anyhow/thiserror, directories crates

## Draft Content
The draft describes Watcher MVP v0.1, a CLI tool with these commands:
1. `watcher init <project-name>` — create project directory structure with watcher.toml, sources/, reports/
2. `watcher config set github-token <token>` — write global config to ~/.watcher/config.toml
3. `watcher config set llm --provider --base-url --api-key --model` — configure LLM provider (OpenAI-compatible API only for MVP)
4. `watcher source add <github-url>` — add a GitHub source to the current project
5. `watcher run [project-path]` — bootstrap (first run: fetch today's PR/Issue updates) or incremental (subsequent runs: from last_successful_run_at cursor)
6. `watcher run --since <YYYY-MM-DD>` — backfill from a specific date
7. `watcher doctor [project-path]` — validate global config, project config, GitHub token, LLM config

Key design decisions:
- First run uses bootstrap mode: fetch from "today 00:00" to "run_started_at" in the project timezone (NOT full history)
- last_successful_run_at is only written after BOTH GitHub delta and report succeed
- Without LLM configured, still save delta logs but skip report generation with a hint
- Token stored in plaintext ~/.watcher/config.toml for MVP (keychain later)
- Default topics: project_updates, architecture_changes, community_signals
- Directory structure: ~/.watcher/ for global, <project>/watcher.toml for project, <project>/sources/<id>/ for per-source state/raw/logs
- Test plan: unit tests (URL parsing, TOML I/O, source ID gen, time window calc), mock API tests, CLI integration tests, manual acceptance tests

## Instructions
Critique this draft for:
1. CORE_RISKS: highest-risk assumptions and potential failure modes
2. MISSING_REQUIREMENTS: likely omitted requirements or edge cases
3. TECHNICAL_GAPS: feasibility or architecture gaps  
4. ALTERNATIVE_DIRECTIONS: viable alternatives with tradeoffs
5. QUESTIONS_FOR_USER: questions that need explicit human decisions
6. CANDIDATE_CRITERIA: candidate acceptance criteria suggestions

Output using these exact section headers: CORE_RISKS, MISSING_REQUIREMENTS, TECHNICAL_GAPS, ALTERNATIVE_DIRECTIONS, QUESTIONS_FOR_USER, CANDIDATE_CRITERIA

## Configuration

- Model: gpt-5.5
- Effort: high
- Timeout: 3600s
- Timestamp: 2026-05-30_22-06-45
- Tool: codex
