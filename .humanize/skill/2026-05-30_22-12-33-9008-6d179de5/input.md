# Ask Codex Input

## Question

You are the SECOND reviewer in round 2 of a convergence loop. Review the REVISED candidate plan below. Check whether all REQUIRED_CHANGES from round 1 have been addressed and whether any remaining disagreements exist.

## Round 1 Context
Round 1 REQUIRED_CHANGES were:
1. Define cursor advancement rules unambiguously (3 cases)
2. Resolve DEC-1 (LLM failure cursor behavior) in the plan itself
3. Define on-disk layout with per-source scoping
4. Define per-source cursor state granularity
5. Specify GitHub collection semantics (endpoints, update definition, pagination, dedup)
6. Clarify backfill behavior (cursor update, report naming, append/overwrite)
7. Reconcile doctor with optional LLM (warning, not failure)
8. Add config inspection/removal or explicitly defer
9. Tighten upper/lower bound

Round 1 DISAGREE items were: AC-6 contradiction, DEC-1 pending while AC-7 decided, storage layout incoherence, update semantics underspecified, command count inaccuracy, exit codes overdesigned, doctor LLM conflict.

## REVISED Candidate Plan v2

### Goal Description
Implement Watcher MVP v0.1: a local-first Rust CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered Markdown daily reports. The tool maintains per-source cursor-based incremental collection with bootstrap-on-first-run behavior.

### Acceptance Criteria

AC-1: Project Initialization
- Positive: `watcher init <project-name>` creates directory with watcher.toml (valid TOML containing: name, schema_version="0.1", timezone="UTC"), sources/ (empty), reports/ (empty)
- Positive: init fails gracefully if target directory already exists with clear error message
- Negative: init with empty name, path traversal patterns (../escape), or names with shell metacharacters are rejected
- Negative: init without write permissions in parent directory fails with clear error

AC-2: Global Configuration
- Positive: `watcher config set github-token <token>` writes valid TOML to ~/.watcher/config.toml with file permissions 600
- Positive: `watcher config set llm --provider <name> --base-url <url> --api-key <key> --model <model>` writes complete LLM config section to ~/.watcher/config.toml
- Positive: `watcher config get <key>` displays the current value of a config key (tokens/keys shown as `[set]`)
- Negative: config set without required flags fails with clap-generated usage error
- Negative: config writes to a path where ~/.watcher/ is not writable fails with clear error
- AC-2.1: Token/secret redaction
  - Positive: doctor, config get, and all error messages show tokens as `[set]` or `[redacted]`, never as plaintext
  - Negative: HTTP error response bodies that might contain auth headers are not included in CLI error output

AC-3: Source Management
- Positive: `watcher source add https://github.com/owner/repo` creates sources/<source-id>/ with config.toml (name, type="github", url, owner, repo) where source-id is a stable slug derived from owner/repo
- Positive: `watcher source add` normalizes URLs (strips trailing slash, .git suffix) before storing; same canonical URL added twice is rejected as duplicate
- Positive: `watcher source list` shows all sources with source-id, URL, and whether state.toml exists (has been run)
- Positive: `watcher source remove <source-id>` removes the source directory and all its contents after confirmation
- Negative: invalid URLs (not github.com, non-repo paths like /settings, malformed URLs) are rejected with specific error message
- AC-3.1: Source scope for MVP is strictly GitHub repository URLs (owner/repo). Org-level feeds, saved searches, and issue queries are deferred.

AC-4: GitHub Collection — Bootstrap (First Run)
- Positive: First `watcher run` for a source with no state.toml fetches PRs and Issues with updated_at between project timezone today 00:00:00 and run_started_at (inclusive start, exclusive end)
- Positive: Collection uses GET /repos/{owner}/{repo}/issues (with state=all, sort=updated, direction=asc) and GET /repos/{owner}/{repo}/pulls (with state=all, sort=updated, direction=asc). Updated_at filter is applied client-side from the time window.
- Positive: Collection handles pagination (Link header following), rate limits (429 retry with Retry-After), and conditional requests (ETag/If-None-Match)
- Positive: Fetched items saved as sources/<source-id>/raw/YYYY-MM-DD.json (one file per day per source, newline-delimited JSON of API response items)
- Positive: Normalized delta appended to sources/<source-id>/logs/YYYY-MM-DD.md (one file per day per source, Markdown with PR/Issue ID headers)
- Negative: GitHub API auth failure (401) produces clear error, no files written, exit code 3
- Negative: Rate limit exhaustion after retries produces clear error with retry-after hint, partial results not saved
- Negative: Empty activity window writes an empty raw JSON array and a "No activity" log entry, not an error

AC-5: GitHub Collection — Incremental (Subsequent Runs)
- Positive: Subsequent `watcher run` for a source with state.toml fetches from last_successful_run_at (exclusive) to run_started_at (inclusive), using the same endpoints and pagination as bootstrap
- Positive: Overlapping windows do not produce duplicate entries in delta logs — deduplication by GitHub issue/pr node_id (globally unique)
- Negative: Corrupted state.toml (invalid TOML, missing fields) is detected at parse time and reported with specific message; run aborts before any API calls

AC-6: Cursor State Management
- Positive: Per-source state.toml contains last_successful_run_at (ISO 8601 UTC) and last_run_id (UUID). Written atomically via write-to-temp-then-rename.
- Cursor advancement rules (explicit):
  - Case A: GitHub collection succeeds + LLM is configured + report generation succeeds → advance cursor
  - Case B: GitHub collection succeeds + LLM is NOT configured → advance cursor (delta saved, report skipped with hint)
  - Case C: GitHub collection succeeds + LLM configured + report generation fails → do NOT advance cursor; delta preserved on disk; user can re-run (overlapping window is deduplicated)
  - Case D: GitHub collection fails → do NOT advance cursor; no partial state written
- Positive: Case A tested with mock — cursor advances only after report write confirms
- Positive: Case B tested — cursor advances, report/ dir has no new file, stderr includes "LLM not configured" hint
- Positive: Case C tested — cursor unchanged, delta files exist on disk, next run covers the gap
- Negative: Interrupted run (simulated kill mid-write) does not leave corrupt state.toml; on next run, the temp file is ignored and prior state is used

AC-7: LLM Report Generation
- Positive: With LLM configured, watcher constructs a prompt from the delta log content organized by the 3 default topics (project_updates, architecture_changes, community_signals) and calls the OpenAI-compatible chat completions endpoint
- Positive: Report written to reports/YYYY-MM-DD.md (project-level, aggregating all sources for that day)
- Positive: Without LLM configured, delta logs are saved, report is skipped, and stderr prints: "LLM not configured. Run watcher config set llm ... to enable report generation."
- Negative: LLM API returns non-2xx → cursor NOT advanced per AC-6 Case C, delta preserved, exit code 5
- Negative: LLM response is empty or malformed → cursor NOT advanced, error reported
- AC-7.1: Privacy-conscious prompting — only PR/Issue titles, numbers, labels, and state are sent to the LLM. Full bodies and comments are stored locally in raw/ but NOT sent to the LLM provider. This is a hard privacy boundary for MVP.

AC-8: Backfill Mode
- Positive: `watcher run --since 2026-05-01` fetches from that date 00:00:00 in project timezone regardless of state.toml existence
- Positive: Backfill runs follow the same per-source raw+log write pattern and produce a report for the backfill day range
- Positive: Backfill does NOT update last_successful_run_at (it is a supplementary fetch, not the main cursor)
- Negative: --since with a future date is rejected
- Negative: --since with a malformed date string is rejected with clear error
- Negative: --since date after last_successful_run_at is rejected (use normal incremental run instead)

AC-9: Doctor Validation
- Positive: `watcher doctor [project-path]` checks and reports status for: global config file parse, GitHub token presence, LLM config completeness (as WARNING if missing, not ERROR), project config parse, each source's GitHub repo accessibility (HTTP 200 on repo endpoint), writability of sources/ and reports/ directories
- Positive: Missing LLM config is reported as: "LLM: not configured (reports disabled)" with exit code 0
- Positive: Unreachable source repo is reported as: "Source <id>: unreachable (HTTP <status>)" with exit code 0
- Negative: Unparseable config files, missing GitHub token, or unwritable directories produce exit code 2

AC-10: CLI Robustness
- Positive: All commands return distinct, documented exit codes — 0=success, 1=usage/input error, 2=config error, 3=auth error, 4=network/GitHub error, 5=partial success (collected but no report)
- Positive: Top-level error handler converts Result errors to stderr messages + exit codes; the binary never panics into unwinding messages
- Positive: Concurrent `watcher run` on same project acquires an advisory file lock (project/.watcher.lock via fs2) and exits with "Another watcher run is in progress" if lock is held
- Negative: Lock file is cleaned up on normal exit and on SIGINT/SIGTERM (signal handler)

### On-Disk Layout (Explicit)

```
~/.watcher/
  config.toml          # Global: github_token, llm section, optional hf_token placeholder

<project>/
  watcher.toml          # Project: name, schema_version, timezone, topics[], sources[]
  .watcher.lock         # Advisory lock file during run
  sources/
    <source-id>/        # source-id = slug(owner-repo), e.g. "sgl-project-sglang"
      config.toml       # name, type="github", url, owner, repo
      state.toml        # last_successful_run_at, last_run_id (created after first successful run)
      raw/
        YYYY-MM-DD.json # Newline-delimited JSON: one line per API item, filtered to window
      logs/
        YYYY-MM-DD.md   # Normalized Markdown delta: ## <type> #<number> <title> per item
  reports/
    YYYY-MM-DD.md       # LLM-generated daily report aggregating all sources
```

### Path Boundaries

Upper Bound: Full implementation of init, config set/get, source add/list/remove, run (bootstrap + incremental + backfill), doctor. GitHub REST API with pagination, ETags, rate-limit retry. OpenAI-compatible LLM integration with topic-based prompting. Atomic file writes, advisory file locking. Privacy boundary: titles+metadata only to LLM. Exit codes 0-5. Unit + mock API + CLI integration tests. README with install, usage, security (plaintext token warning, LLM data sharing note).

Lower Bound: Core loop: init → config set → source add → run (bootstrap + incremental) → Markdown report generated and saved. Token redaction in output. Unit tests for time window calculation, URL parsing, TOML I/O. Integration test for happy path. README with cargo install instructions. Config get, source list/remove, file locking, backfill, ETags can be deferred to post-MVP if needed — but are included in the upper bound and recommended for completeness.

Allowed Choices:
- Can use: GitHub REST API (Issues + Pulls endpoints, not search), chrono crate for timezone/date handling, reqwest with native-tls, TOML for all config/state, atomic writes via temp+rename, fs2 for file locking, env vars (WATCHER_GITHUB_TOKEN, WATCHER_LLM_API_KEY) as overrides to config file values
- Cannot use: GitHub GraphQL API, any database (SQLite, etc.), async runtimes beyond tokio, TUI frameworks, cloud services
- Fixed per draft: Rust, clap (derive), serde, toml, reqwest, tokio, anyhow (CLI boundary) / thiserror (library), directories, cargo install --path . for distribution, OpenAI-compatible API only for MVP
- Explicitly deferred: config unset (use config set to overwrite), GitHub Enterprise support (URL parsing can accept GHE URLs but no testing commitment), Hugging Face integration, Homebrew distribution, keychain token storage

### Milestones

1. Core Data Model and Config
   - Phase A: Define all structs in a library crate: GlobalConfig, ProjectConfig, SourceConfig, SourceState, RunManifest, NormalizedEvent
   - Phase B: Implement config read/write with atomic writes (temp+rename) and TOML serialization
   - Phase C: Implement timezone resolution from project config and time window calculation (bootstrap, incremental, backfill)

2. GitHub Collection
   - Phase A: GitHub REST API client module with auth header, pagination (Link header), rate-limit handling (429 + Retry-After), ETag support
   - Phase B: Delta collector — fetch Issues + Pulls within computed window, filter by updated_at client-side, save raw JSON, normalize to Markdown delta log with node_id dedup
   - Phase C: Cursor state management — per-source atomic state.toml writes following the 4-case cursor advancement rules

3. LLM Integration
   - Phase A: OpenAI-compatible chat completions client (configurable base_url, api_key, model)
   - Phase B: Prompt constructor — assemble delta content organized by topics, enforce privacy boundary (titles+metadata only)
   - Phase C: Report writer — generate and atomically write reports/YYYY-MM-DD.md

4. CLI and Integration
   - Phase A: Implement all clap commands wired to library functions: init, config (set, get), source (add, list, remove), run, doctor
   - Phase B: File locking, signal handling, error-to-exit-code mapping
   - Phase C: Integration tests in temp directories, README

### Task Breakdown

| Task ID | Description | Target AC | Tag | Depends On |
|---------|-------------|-----------|-----|------------|
| T1 | Define data model structs in library crate | AC-1, AC-6 | coding | - |
| T2 | Implement global config read/write (~/.watcher/config.toml) with atomic writes | AC-2 | coding | T1 |
| T3 | Implement project config read/write (watcher.toml) with validation | AC-1, AC-3 | coding | T1 |
| T4 | Implement timezone resolution and time window calculation (bootstrap, incremental, backfill) | AC-4, AC-5, AC-8 | coding | T1 |
| T5 | Implement GitHub REST client (auth, pagination, rate-limit, ETag) | AC-4, AC-5 | coding | T1, T2 |
| T6 | Implement delta collection (raw JSON save, normalize to Markdown, node_id dedup) | AC-4, AC-5 | coding | T4, T5 |
| T7 | Implement per-source cursor state management (4-case rules, atomic writes) | AC-6 | coding | T1, T6 |
| T8 | Implement source add/list/remove commands + URL normalization | AC-3 | coding | T1, T3 |
| T9 | Implement LLM client (OpenAI-compatible chat completions) | AC-7 | coding | T1, T2 |
| T10 | Implement report generation (prompt construction with topics, privacy boundary, Markdown output) | AC-7 | coding | T6, T9 |
| T11 | Implement doctor command (multi-check validation, warning vs error distinction) | AC-9 | coding | T2, T3, T5, T9 |
| T12 | Implement CLI layer (all commands, exit code mapping, error boundaries) | AC-10 | coding | T7, T8, T10, T11 |
| T13 | Implement file locking and signal handling | AC-10 | coding | T3 |
| T14 | Write unit tests (URL parsing/normalization, TOML round-trip, time window calc, source-id gen, cursor rules, dedup) | AC-1 through AC-10 | coding | T1-T13 |
| T15 | Write mock API tests (GitHub responses: normal, paginated, rate-limited, empty, auth error; LLM responses: normal, error, malformed) | AC-4, AC-5, AC-7 | coding | T5, T6, T9, T10 |
| T16 | Write CLI integration tests (init→config→source→run in temp dirs, verify file layout and exit codes) | AC-1 through AC-10 | coding | T12, T13 |
| T17 | Write README (install, usage examples, config reference, plaintext token warning, LLM privacy note) | AC-1 | coding | T12 |
| T18 | Review error handling and exit code consistency across all code paths | AC-10 | analyze | T12 |
| T19 | Review token/secret redaction in all output paths (stdout, stderr, logs, errors) | AC-2.1 | analyze | T12 |
| T20 | Manual acceptance test plan: run against real repos, verify bootstrap + incremental behavior | AC-4, AC-5 | analyze | T16 |

### Claude-Codex Deliberation

Agreements:
- Draft covers sufficient scope for MVP v0.1 with clear boundaries
- Per-source cursor state is the correct granularity (Claude + both Codex passes agree)
- Privacy boundary (titles+metadata only to LLM) is a necessary MVP guardrail
- Flat-file storage with atomic writes is appropriate for MVP
- Rust stack selection (clap, serde, toml, reqwest, tokio, anyhow/thiserror, directories, chrono) is well-suited
- Cursor advancement needs explicit case-by-case rules — resolved in v2 with 4 cases

Resolved Disagreements:
- AC-6 contradiction (Round 1): Resolved by splitting into 4 explicit cursor advancement cases (A/B/C/D)
- Storage layout scoping (Round 1): Resolved by adding explicit on-disk layout section with per-source raw/ and logs/ directories
- GitHub update semantics (Round 1): Resolved by specifying exact REST endpoints, client-side updated_at filtering, node_id dedup key
- Doctor LLM behavior (Round 1): Resolved — missing LLM is now WARNING not ERROR, exit code 0
- DEC-1 (cursor on LLM failure): Resolved in plan — Case C explicitly does NOT advance cursor
- Backfill behavior: Resolved — backfill does NOT update cursor, uses separate report naming
- Config inspection: Resolved — `config get` added to AC-2, `config unset` explicitly deferred
- Command count: Resolved — exact CLI surface now listed (init, config set/get, source add/list/remove, run, doctor = 5 top-level commands with subcommands)
- Exit codes: Softened — now 5 documented codes, panic-catching rephrased as "top-level error handler"
- Upper/lower bound: Tightened — lower bound explicitly allows deferring non-core features

Convergence Status: in_progress (Round 2 under review)

### Pending User Decisions
- DEC-1: What initial bootstrap window gives the expected UX? Draft specifies "today 00:00 to run_started_at in project timezone." Claude position: follow the draft exactly. Codex position: consider last 24h or last 7d for richer initial reports. Decision Status: PENDING
- DEC-2: MVP scope for private repos — in or out? Claude position: public repos only for MVP, document private repo support as post-MVP. Codex position: same, but acknowledge that GHE URL parsing should not be actively broken. Decision Status: PENDING
- DEC-3: Should reports be reproducible from local raw/delta files without re-hitting GitHub? Claude position: nice-to-have but not MVP — raw JSON and delta Markdown are preserved so manual/script regeneration is possible. Codex position: prefer explicit regeneration command. Decision Status: PENDING
- DEC-4: Plaintext token storage — acceptable if documented + env var override supported? Claude position: yes for MVP, with prominent README warning and env var override. Codex position: agree but must be loud about risks. Decision Status: PENDING
- DEC-5: GitHub Enterprise in scope for MVP? Claude position: out of scope. Parse GHE URLs without crashing, but no testing or docs commitment. Codex position: agree. Decision Status: PENDING

## Instructions
Review this revised plan (v2). Check that all REQUIRED_CHANGES from round 1 are addressed. Output:
- AGREE: points now accepted as reasonable
- DISAGREE: any remaining unreasonable points and why
- REQUIRED_CHANGES: any remaining must-fix items (should be empty or near-empty if convergence is reached)
- OPTIONAL_IMPROVEMENTS: any remaining non-blocking improvements
- UNRESOLVED: any remaining opposite opinions needing user decisions
- CONVERGENCE_ASSESSMENT: your assessment of whether the plan has converged (YES/NO) with brief reasoning

## Configuration

- Model: gpt-5.5
- Effort: high
- Timeout: 3600s
- Timestamp: 2026-05-30_22-12-33
- Tool: codex
