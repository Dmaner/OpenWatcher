# Ask Codex Input

## Question

You are the SECOND reviewer in a convergence loop. Review the candidate plan below against the original draft and the first Codex analysis. Identify what you AGREE with, what you DISAGREE with, what REQUIRED_CHANGES are needed, and any OPTIONAL_IMPROVEMENTS.

## Original Draft Summary
The draft specifies Watcher MVP v0.1: a Rust CLI that:
- Initializes projects with `watcher init <project-name>`, creating watcher.toml, sources/, reports/
- Configures GitHub tokens and LLM providers via `watcher config set`
- Adds GitHub sources via `watcher source add <github-url>`
- Runs collection with `watcher run [project-path]` — bootstrap (first run: today's window) or incremental (from last_successful_run_at cursor)
- Supports backfill with `watcher run --since <YYYY-MM-DD>`
- Validates setup with `watcher doctor [project-path]`
- Saves raw JSON, delta Markdown logs, and LLM-generated Markdown reports
- Uses Rust with clap, serde, toml, reqwest, tokio, anyhow/thiserror, directories
- First run bootstrap: project timezone today 00:00 to run_started_at
- Cursor written only after BOTH GitHub delta and report succeed
- Without LLM configured: save delta logs, skip report, prompt user
- Token in plaintext ~/.watcher/config.toml for MVP
- Default topics: project_updates, architecture_changes, community_signals

## First Codex Analysis Key Findings
CORE_RISKS: GitHub update semantics underspecified, cursor correctness fragility, conflict between cursor rule and no-LLM skip rule, empty first-run reports, rate limits, plaintext token safety, LLM failure causing repeated fetches, local state inconsistency
MISSING_REQUIREMENTS: source definition/URL formats, source list/remove/status, config get/unset, report format/naming, retention policy, deduplication rules, timezone configuration, no-activity behavior, CLI exit codes, private repo behavior, privacy expectations
TECHNICAL_GAPS: data model missing, state machine missing, GitHub API strategy unspecified, pagination/retry/backoff not addressed, atomic writes/file locking missing, date/time crate choice missing, LLM abstraction underspecified, prompting/token budgeting missing, doctor checks underspecified
QUESTIONS_FOR_USER: 10 questions about private repos, source definition, cursor advancement, no-LLM behavior, initial window, report reproducibility, token storage, report format, LLM data sharing, GitHub Enterprise

## Candidate Plan v1 (Claude's Synthesis)

### Goal Description
Implement Watcher MVP v0.1: a local-first Rust CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered Markdown daily reports. The tool maintains a cursor-based incremental collection model with bootstrap-on-first-run behavior.

### Acceptance Criteria (with TDD positive/negative tests)

AC-1: Project Initialization
- Positive: `watcher init myproject` creates dir with watcher.toml (valid TOML with name, schema version, timezone), sources/ (empty), reports/ (empty)
- Positive: init fails gracefully if directory already exists with clear error
- Negative: init with empty name, path traversal names (../escape), names with shell metacharacters are rejected
- Negative: init without write permissions fails with clear error

AC-2: Global Configuration
- Positive: `watcher config set github-token <token>` writes valid TOML to ~/.watcher/config.toml with correct permissions (600)
- Positive: `watcher config set llm --provider openai --base-url <url> --api-key <key> --model <model>` writes complete LLM config section
- Negative: config set without required flags fails with usage error
- Negative: config writes to a path where ~/.watcher/ is not writable fails with clear error message
- AC-2.1: Config values are never printed in logs, errors, or doctor output (token/key redaction)
  - Positive: doctor shows `github_token: [set]` not the actual token
  - Negative: error messages from API calls do not include auth headers or tokens

AC-3: Source Management
- Positive: `watcher source add https://github.com/owner/repo` creates sources/<source-id>/config.toml with name, type=github, url, and a stable source-id derived from owner/repo
- Positive: adding same URL twice is rejected as duplicate
- Negative: invalid URLs (not github.com, non-repo paths, malformed) are rejected with specific error
- AC-3.1: Source listing
  - Positive: `watcher source list` shows all sources with their IDs, URLs, and run status
  - Positive: `watcher source remove <id>` removes source directory and config

AC-4: Bootstrap Collection (First Run)
- Positive: First `watcher run` with no state.toml fetches PRs/Issues updated between project timezone today 00:00 and run_started_at
- Positive: Fetched data saved as raw/YYYY-MM-DD.json, delta appended to logs/YYYY-MM-DD.md
- Negative: GitHub API auth failure produces clear error, no partial state written
- Negative: Empty activity window produces a "no updates" log entry, not an error

AC-5: Incremental Collection (Subsequent Runs)
- Positive: Second run fetches from last_successful_run_at to run_started_at
- Positive: Overlapping windows do not produce duplicate entries in delta logs (deduplication by PR/Issue ID)
- Negative: Corrupted state.toml is detected and reported, not silently used

AC-6: Cursor State Management
- Positive: last_successful_run_at is written ONLY after both GitHub collection AND report generation succeed
- Positive: When LLM is not configured, cursor advances after successful GitHub collection (delta saved, report skipped)
- Negative: Interrupted run (simulated) does not advance cursor — next run covers the gap
- AC-6.1: Atomic state writes
  - Positive: state.toml is written atomically (write to temp file, rename)
  - Negative: Partial/corrupt state.toml from crash is detected on next run

AC-7: LLM Report Generation
- Positive: With LLM configured, watcher generates reports/YYYY-MM-DD.md containing structured summary organized by configured topics
- Positive: Without LLM configured, delta logs are saved, report is skipped, user is prompted to configure LLM
- Negative: LLM API failure (auth, network, rate limit) produces clear error, delta logs preserved, cursor NOT advanced
- AC-7.1: Report content uses only metadata + summaries, not full issue/PR bodies (privacy-conscious default)

AC-8: Backfill Mode
- Positive: `watcher run --since 2026-05-01` fetches from that date in project timezone regardless of state.toml
- Negative: --since with future date is rejected
- Negative: --since with malformed date is rejected with clear error

AC-9: Doctor Validation
- Positive: `watcher doctor` checks: global config exists and parses, project config parses, GitHub token is set, LLM config is complete, sources are accessible, output directories are writable
- Negative: doctor reports specific failures with actionable messages, not generic errors

AC-10: CLI Robustness
- Positive: All commands return distinct exit codes (0=success, 1=usage, 2=config error, 3=auth error, 4=network error, 5=partial success)
- Negative: Panics are caught at CLI boundary and converted to error messages
- Negative: Concurrent `watcher run` invocations on same project are prevented (file lock)

### Path Boundaries

Upper Bound: Full implementation of all 7 commands, atomic file writes, file locking, GitHub REST API with pagination/ETags/rate-limit handling, OpenAI-compatible LLM integration with configurable topics, comprehensive error handling with distinct exit codes, unit + mock API + integration tests, README with install/usage instructions.

Lower Bound: Core loop working: init → source add → run (bootstrap + incremental) → Markdown report. File locking can be advisory. Rate limiting can be basic retry. Token redaction is required even at minimum. Unit tests for time window calculation, URL parsing, TOML I/O. Integration test for the happy path.

Allowed Choices:
- Can use: GitHub REST API (Issues + Pulls endpoints), chrono or time crate for timezone handling, reqwest with native-tls, TOML for all config/state, atomically writing files via temp+rename pattern, fs2 or similar for file locking, env vars as config overrides
- Cannot use: GitHub GraphQL (adds complexity without clear MVP benefit), databases (SQLite, etc. — flat files only for MVP), async runtimes beyond tokio, TUI frameworks, any cloud service dependency
- Fixed per draft: Rust + clap + serde + toml + reqwest + tokio + anyhow/thiserror + directories, OpenAI-compatible API only, plaintext token storage (with explicit README warning), cargo install --path . for distribution

### Feasibility Hints

Conceptual Approach:
1. Define data model: SourceConfig, SourceState, RunManifest, NormalizedEvent structs
2. Implement config layer: global ~/.watcher/config.toml + project watcher.toml + per-source config/state
3. Implement GitHub collector: REST API client with pagination, ETags, rate-limit awareness
4. Implement time window calculator: project timezone resolution, bootstrap window, incremental window, --since override
5. Implement delta normalizer: convert GitHub API responses to NormalizedEvent, deduplicate by ID
6. Implement report generator: build LLM prompt from delta, call OpenAI-compatible API, write Markdown
7. Implement CLI: clap derive-based commands with subcommands
8. Implement doctor: validation checks for each component
9. Tests: unit → mock API → CLI integration

Dependencies: Config layer first (everything depends on it), then GitHub collector (report generator depends on it), then CLI integration.

Relevant References:
- (greenfield — no existing code references)

### Milestones

1. Core Data Model and Config: Define all structs, implement config read/write with validation
   - Phase A: SourceConfig, SourceState, GlobalConfig, ProjectConfig structs with serde
   - Phase B: Config file read/write with atomic writes and error handling
2. GitHub Collection: Implement REST API client with bootstrap/incremental modes
   - Phase A: GitHub REST client with auth, pagination, rate limiting
   - Phase B: Time window calculation, raw JSON storage, delta normalization
3. LLM Integration: Implement report generation
   - Phase A: OpenAI-compatible API client
   - Phase B: Prompt construction from topics + delta, Markdown report writing
4. CLI and Integration: Wire commands to implementation
   - Phase A: All 7 clap commands wired to handlers
   - Phase B: Integration tests and README

### Task Breakdown

| Task ID | Description | Target AC | Tag | Depends On |
|---------|-------------|-----------|-----|------------|
| T1 | Define data model structs (SourceConfig, SourceState, GlobalConfig, ProjectConfig, RunManifest, NormalizedEvent) | AC-1, AC-6 | coding | - |
| T2 | Implement global and project config read/write with atomic writes | AC-2 | coding | T1 |
| T3 | Implement timezone resolution and time window calculation | AC-4, AC-5, AC-8 | coding | T1 |
| T4 | Implement GitHub REST API client with pagination, auth, rate limiting | AC-4, AC-5 | coding | T1, T2 |
| T5 | Implement delta collection (raw JSON save, normalized delta log append, dedup) | AC-4, AC-5 | coding | T3, T4 |
| T6 | Implement cursor state management with atomic writes | AC-6 | coding | T1, T5 |
| T7 | Implement source add/list/remove commands | AC-3 | coding | T1, T2 |
| T8 | Implement LLM client (OpenAI-compatible API) | AC-7 | coding | T1, T2 |
| T9 | Implement report generation (prompt construction, topic-based summary, Markdown output) | AC-7 | coding | T5, T8 |
| T10 | Implement doctor validation command | AC-9 | coding | T2, T4, T8 |
| T11 | Implement CLI layer (all 7 clap commands wired, exit codes, error boundaries) | AC-10 | coding | T6, T7, T9, T10 |
| T12 | Implement file locking for concurrent run prevention | AC-10 | coding | T1 |
| T13 | Write unit tests (URL parsing, TOML I/O, time window calc, source ID gen, cursor rules) | AC-1 through AC-10 | coding | T1-T12 |
| T14 | Write mock API tests (GitHub responses, LLM responses, error modes) | AC-4, AC-5, AC-7 | coding | T4, T5, T8, T9 |
| T15 | Write CLI integration tests (init→config→source add→run in temp dirs) | AC-1 through AC-10 | coding | T11 |
| T16 | Write README with install/usage/security notes | AC-1 | coding | T11 |
| T17 | Review error handling completeness and exit code consistency | AC-10 | analyze | T11 |
| T18 | Review token/secret redaction across all output paths | AC-2.1 | analyze | T11 |
| T19 | Manual acceptance test plan review against real repos | AC-4, AC-5 | analyze | T15 |

### Claude-Codex Deliberation

Agreements: (to be populated after convergence)
Resolved Disagreements: (to be populated)
Convergence Status: in_progress

### Pending User Decisions
- DEC-1: Should `watcher run` advance cursor when GitHub collection succeeds but LLM report fails?
- DEC-2: What is a "GitHub source" for MVP — repo URL only, or broader?
- DEC-3: MVP scope for private repos — in or out?
- DEC-4: Initial bootstrap window: today only, last 24h, or last 7 days?
- DEC-5: Should reports be reproducible from local deltas without re-hitting GitHub?
- DEC-6: Plaintext token acceptable with env var override support?
- DEC-7: Report format: Markdown only or with JSON metadata?
- DEC-8: Full issue/PR bodies sent to LLM or metadata+summaries only?
- DEC-9: GitHub Enterprise in scope for MVP?

## Instructions for Reviewer
Review this candidate plan. Output using these exact headers:
- AGREE: points accepted as reasonable
- DISAGREE: points considered unreasonable and why
- REQUIRED_CHANGES: must-fix items before convergence
- OPTIONAL_IMPROVEMENTS: non-blocking improvements
- UNRESOLVED: opposite opinions needing user decisions

## Configuration

- Model: gpt-5.5
- Effort: high
- Timeout: 3600s
- Timestamp: 2026-05-30_22-09-49
- Tool: codex
