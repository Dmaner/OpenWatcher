# Watcher MVP v0.1 Implementation Plan

## Goal Description

Implement Watcher MVP v0.1: a local-first Rust CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered Markdown daily reports. The tool maintains per-source cursor-based incremental collection with bootstrap-on-first-run behavior. The MVP goal is to complete the full闭环: `init project → add GitHub source → run today/bootstrap delta → LLM summary → Markdown report → README with install/usage instructions`.

## Acceptance Criteria

Following TDD philosophy, each criterion includes positive and negative tests for deterministic verification.

- AC-1: Project Initialization
  - Positive Tests (expected to PASS):
    - `watcher init myproject` creates a directory containing watcher.toml (valid TOML with name, schema_version="0.1", timezone="UTC"), sources/ (empty), reports/ (empty)
    - init with a path argument creates the project at the specified location
  - Negative Tests (expected to FAIL):
    - init with an empty name, path traversal patterns (../escape), or names with shell metacharacters are rejected
    - init targeting an existing directory fails with a clear error message
    - init without write permissions in the parent directory fails with a clear error

- AC-2: Global Configuration
  - Positive Tests (expected to PASS):
    - `watcher config set github-token <token>` writes valid TOML to ~/.watcher/config.toml with file permissions 600, creating the directory if needed
    - `watcher config set llm --provider <name> --base-url <url> --api-key <key> --model <model>` writes a complete LLM config section to ~/.watcher/config.toml
    - `watcher config get <key>` displays the current value of a config key (tokens/keys shown as `[set]`)
    - Env vars WATCHER_GITHUB_TOKEN and WATCHER_LLM_API_KEY override config file values at runtime
  - Negative Tests (expected to FAIL):
    - config set without required flags fails with clap-generated usage error
    - config writes to a path where ~/.watcher/ is not writable fails with a clear error
  - AC-2.1: Token/Secret Redaction
    - Positive: doctor, config get, and all error messages show tokens as `[set]` or `[redacted]`, never as plaintext
    - Negative: HTTP error response bodies are not included verbatim in CLI error output (may contain auth headers)

- AC-3: Source Management
  - Positive Tests (expected to PASS):
    - `watcher source add https://github.com/owner/repo` creates sources/<source-id>/ with config.toml (name, type="github", url, owner, repo) where source-id is a stable slug derived from owner/repo
    - `watcher source add` normalizes URLs (strips trailing slash, .git suffix) before storing; adding the same canonical URL twice is rejected as duplicate
    - `watcher source list` shows all sources with source-id, URL, and whether state.toml exists (has been run)
    - `watcher source remove <source-id>` removes the source directory and all its contents after confirmation
  - Negative Tests (expected to FAIL):
    - Invalid URLs (not github.com, non-repo paths like /settings, malformed URLs) are rejected with a specific error message
  - AC-3.1: Source scope for MVP is strictly GitHub repository URLs (owner/repo). Org-level feeds, saved searches, and issue queries are deferred.

- AC-4: GitHub Collection — Bootstrap (First Run)
  - Positive Tests (expected to PASS):
    - First `watcher run` for a source with no state.toml fetches PRs and Issues with updated_at between project timezone today 00:00:00 and run_started_at (inclusive start, exclusive end)
    - Collection uses GET /repos/{owner}/{repo}/issues (state=all, sort=updated, direction=asc) and GET /repos/{owner}/{repo}/pulls (state=all, sort=updated, direction=asc), with updated_at filter applied client-side from the time window
    - /issues results are filtered to exclude items where `"pull_request"` field is present (PRs are collected only from /pulls); dedup key is `id` within each endpoint
    - Collection handles pagination (Link header following), rate limits (429 retry with Retry-After header), and conditional requests (ETag/If-None-Match)
    - Fetched items saved as sources/<source-id>/raw/YYYY-MM-DD.json (newline-delimited JSON, one line per API item)
    - Normalized delta appended to sources/<source-id>/logs/YYYY-MM-DD.md (Markdown with `## <type> #<number> <title>` per item)
  - Negative Tests (expected to FAIL):
    - GitHub API auth failure (401) produces clear error, no files written, exit code 3
    - Rate limit exhaustion after retries produces clear error with retry-after hint, partial results not saved
    - Empty activity window writes an empty raw NDJSON file and a "No activity" log entry, not an error

- AC-5: GitHub Collection — Incremental (Subsequent Runs)
  - Positive Tests (expected to PASS):
    - Subsequent `watcher run` for a source with state.toml fetches from last_successful_run_at (exclusive) to run_started_at (inclusive), using the same endpoints, pagination, and PR filtering as bootstrap
    - Overlapping windows do not produce duplicate entries in delta logs — deduplication by GitHub node_id (globally unique) within each append operation
  - Negative Tests (expected to FAIL):
    - Corrupted state.toml (invalid TOML, missing required fields) is detected at parse time and reported with a specific message; run aborts before any API calls

- AC-6: Cursor State Management
  - Positive Tests (expected to PASS):
    - Per-source state.toml contains last_successful_run_at (ISO 8601 UTC) and last_run_id (UUID), written atomically via write-to-temp-then-rename
    - Case A: GitHub collection succeeds + LLM is configured + report generation succeeds → cursor advances
    - Case B: GitHub collection succeeds + LLM is NOT configured → cursor advances (delta saved, report skipped with hint on stderr)
    - Case C: GitHub collection succeeds + LLM configured + report generation fails → cursor does NOT advance; delta preserved on disk; next run covers the gap with deduplication
    - Case D: GitHub collection fails → cursor does NOT advance; no partial state written
  - Negative Tests (expected to FAIL):
    - Interrupted run (simulated kill mid-write) does not leave corrupt state.toml; on next run, any temp file is ignored and prior state is used

- AC-7: LLM Report Generation
  - Positive Tests (expected to PASS):
    - With LLM configured, watcher constructs a prompt from the delta log content organized by the 3 default topics (project_updates, architecture_changes, community_signals) and calls the OpenAI-compatible chat completions endpoint
    - Report written to reports/YYYY-MM-DD.md (project-level, aggregating all sources for that day)
    - Without LLM configured, delta logs are saved, report is skipped, and stderr prints: "LLM not configured — reports disabled. Run 'watcher config set llm ...' to enable."
  - Negative Tests (expected to FAIL):
    - LLM API returns non-2xx → cursor NOT advanced per AC-6 Case C, delta preserved, exit code 5
    - LLM response is empty or malformed → cursor NOT advanced, error reported
  - AC-7.1: Privacy-conscious prompting — only GitHub activity metadata is sent to the LLM: PR/Issue titles, numbers, labels, state, timestamps, URLs, participant usernames/counts, PR review counts, changed file paths, file counts, additions, and deletions. Issue bodies, PR bodies, comment bodies, review bodies, diffs, and patches are not deserialized, saved, or sent. This is a hard privacy boundary for MVP.

- AC-8: Backfill Mode
  - Positive Tests (expected to PASS):
    - `watcher run --since 2026-05-01` fetches from that date 00:00:00 in project timezone regardless of state.toml existence
    - Backfill runs follow the same per-source raw+log write pattern
    - Multi-day backfill produces one reports/YYYY-MM-DD.md per calendar day; if a report file already exists, appends a "## Backfill (run <run_id>)" section rather than overwriting
    - Per-source raw/ and logs/ files also use append semantics when the target file already exists
    - Dedup by node_id within each append operation (no duplicate entries within the same file)
    - Backfill does NOT update last_successful_run_at (it is a supplementary fetch, not the main cursor)
  - Negative Tests (expected to FAIL):
    - --since with a future date is rejected
    - --since with a malformed date string is rejected with clear error
    - --since date equal to or after last_successful_run_at is rejected (use normal incremental run instead)

- AC-9: Doctor Validation
  - Positive Tests (expected to PASS):
    - `watcher doctor [project-path]` checks and reports status for: global config file parse, GitHub token presence (as `[set]`), LLM config completeness (as WARNING if missing, not ERROR — exit code 0), project config parse, each source's GitHub repo accessibility (HTTP 200 on repo endpoint), writability of sources/ and reports/ directories
    - Missing LLM config is reported as: "LLM: not configured (reports disabled)" with exit code 0
    - Unreachable source repo is reported as: "Source <id>: unreachable (HTTP <status>)" with exit code 0
  - Negative Tests (expected to FAIL):
    - Unparseable config files, missing GitHub token, or unwritable directories produce exit code 2

- AC-10: CLI Robustness
  - Positive Tests (expected to PASS):
    - All commands return distinct, documented exit codes: 0=success, 1=usage/input error, 2=config error, 3=auth error, 4=network/GitHub error, 5=partial success (collected but report generation failed)
    - Case B (no LLM configured) exits 0 with stderr hint — LLM is optional
    - Case C (LLM configured but failed) exits 5 — collected but not fully successful
    - Top-level error handler converts Result errors to stderr messages + exit codes; the binary never panics into unwinding messages
    - Concurrent `watcher run` on the same project acquires an advisory file lock (project/.watcher.lock) and exits with "Another watcher run is in progress" if the lock is held
    - Lock file is cleaned up on normal exit and on SIGINT/SIGTERM (signal handler)
  - Negative Tests (expected to FAIL):
    - Lock file left by a crashed process (stale PID) does not block subsequent runs (PID check)

## Path Boundaries

Path boundaries define the acceptable range of implementation quality and choices.

### Upper Bound (Maximum Acceptable Scope)

Full implementation of all 5 top-level commands (init, config, source, run, doctor) with all subcommands. GitHub REST API client with pagination (Link header), ETags (If-None-Match), rate-limit handling (429 + Retry-After). OpenAI-compatible LLM integration with topic-based prompt construction and privacy boundary (titles+metadata only to LLM). Atomic file writes via temp+rename for all state and config files. Advisory file locking for concurrent run prevention. Exit codes 0-5 with consistent error mapping. Unit tests covering URL parsing, TOML I/O, time window calculation, source ID generation, cursor rules, and dedup. Mock API tests covering normal responses, pagination, rate limits, auth errors, empty activity, and LLM error modes. CLI integration tests exercising the full init→config→source→run→doctor loop in temporary directories. README with cargo install instructions, usage examples, config reference, plaintext token warning, and LLM data sharing privacy note.

### Lower Bound (Minimum Acceptable Scope)

All acceptance criteria AC-1 through AC-10 must pass — no AC is optional. The lower bound describes the simplest implementation that satisfies each criterion: config get returns raw TOML value strings; file locking uses a simple PID-check .lock file (not fs2); backfill processes days sequentially in a loop; ETags handled via reqwest's default behavior; signal handling via basic tokio signal stream. Every feature in the upper bound is in scope for v0.1; the distinction is about implementation complexity, not feature inclusion.

### Allowed Choices

- Can use: GitHub REST API (Issues + Pulls endpoints, not search), chrono crate for timezone/date handling, reqwest with native-tls, TOML for all config and state files, atomic writes via temp+rename pattern, fs2 or PID-file for advisory locking, env vars (WATCHER_GITHUB_TOKEN, WATCHER_LLM_API_KEY) as overrides to config file values
- Cannot use: GitHub GraphQL API, any database (SQLite, etc.), async runtimes beyond tokio, TUI frameworks, cloud service dependencies, full issue/PR bodies in LLM prompts
- Fixed per draft: Rust, clap (derive), serde, toml, reqwest, tokio, anyhow (CLI boundary) / thiserror (library), directories crate, cargo install --path . for distribution, OpenAI-compatible API only for MVP
- Explicitly deferred: config unset (use config set to overwrite), GitHub Enterprise support (URL parsing should accept GHE URLs without crashing, but no testing or documentation commitment), Hugging Face integration, Homebrew distribution, system keychain token storage, report regeneration command, org-level and saved-search sources

## Feasibility Hints and Suggestions

> **Note**: This section is for reference and understanding only. These are conceptual suggestions, not prescriptive requirements.

### Conceptual Approach

The implementation follows a library + binary structure with clear separation of concerns:

1. **Data model crate** (`watcher-core` or inline `models` module): Define all structs with serde derives — GlobalConfig, ProjectConfig, SourceConfig, SourceState, RunManifest, NormalizedEvent. This is the foundation everything else depends on.

2. **Config layer**: Implement read/write for ~/.watcher/config.toml (global) and <project>/watcher.toml (project) plus per-source config.toml and state.toml. All writes use the atomic temp+rename pattern. Config values are read with env var overrides applied at access time, not at file read time.

3. **GitHub collector**: A module that constructs REST API requests for /issues and /pulls endpoints, iterates paginated results, filters /issues to exclude PR-shaped items (checking for `"pull_request"` key), applies client-side updated_at filtering against the time window, and deduplicates by id/node_id. Rate limiting is handled with a retry loop that respects Retry-After headers.

4. **Time window calculator**: Resolves project timezone from watcher.toml (defaulting to UTC), computes bootstrap window (today 00:00 to now in project TZ), incremental window (last_successful_run_at to now), and backfill window (--since to now). All internal timestamps are UTC; windows are converted for display only.

5. **Delta normalizer**: Converts raw GitHub API items (issues and PRs) into a normalized Markdown format for the delta log. Each item becomes a `## <type> #<number> <title>` block with metadata (state, labels, updated_at). Deduplication by node_id happens at this stage.

6. **Report generator**: Constructs an LLM prompt with system message defining the 3 topics, then feeds the day's delta content organized by topic. The prompt includes only titles, numbers, labels, state, and timestamps — never body text. Calls the OpenAI-compatible /v1/chat/completions endpoint and writes the response to reports/YYYY-MM-DD.md.

7. **CLI layer**: clap derive structs define the command hierarchy. Each subcommand handler calls into the library layer. A top-level error handler in main() converts errors to exit codes. The signal handler runs in a tokio task and cleans up the lock file.

8. **Doctor**: Sequentially runs validation checks — TOML parse, token presence, GitHub API health call, LLM endpoint health call (if configured), directory writability, source accessibility. Reports each check with a status icon and aggregate exit code.

### Relevant References

- (Greenfield project — no existing code to reference)
- Draft document at the bottom of this file contains the complete original specification
- Key Rust crates: clap (derive feature), serde (derive feature), toml, reqwest (native-tls), tokio (full features), anyhow, thiserror, directories, chrono (timezone feature), fs2, uuid
- GitHub REST API docs: /repos/{owner}/{repo}/issues, /repos/{owner}/{repo}/pulls — both support state, sort, direction, since, per_page parameters

## Dependencies and Sequence

### Milestones

1. Core Data Model and Config: Define all data structures and implement config file read/write
   - Phase A: Define GlobalConfig, ProjectConfig, SourceConfig, SourceState, RunManifest, NormalizedEvent structs with serde derives
   - Phase B: Implement config read/write for global config (~/.watcher/config.toml) and project config (watcher.toml) with atomic temp+rename writes
   - Phase C: Implement timezone resolution from project config and time window calculation (bootstrap, incremental, backfill modes)

2. GitHub Collection: Implement REST API client with bootstrap and incremental modes
   - Phase A: GitHub REST API client module with auth header construction, pagination (Link header parsing), rate-limit handling (429 retry with Retry-After), ETag/If-None-Match support
   - Phase B: Delta collector — fetch Issues + Pulls within the computed time window, filter /issues to exclude PR-shaped items, save raw NDJSON, normalize to Markdown delta log with node_id dedup
   - Phase C: Per-source cursor state management following the 4-case cursor advancement rules (A/B/C/D) with atomic writes

3. LLM Integration: Implement report generation via OpenAI-compatible API
   - Phase A: OpenAI-compatible chat completions client (configurable base_url, api_key, model)
   - Phase B: Prompt constructor — assemble delta content organized by the 3 default topics, enforce privacy boundary (titles+metadata only)
   - Phase C: Report writer — generate and atomically write reports/YYYY-MM-DD.md with append semantics for backfill

4. CLI and Integration: Wire all commands and add tests
   - Phase A: Implement all clap commands wired to library functions — init, config (set, get), source (add, list, remove), run (bootstrap, incremental, backfill), doctor
   - Phase B: File locking (.watcher.lock with PID check), signal handling (SIGINT/SIGTERM cleanup), error-to-exit-code mapping
   - Phase C: Unit tests, mock API tests, CLI integration tests in temp directories, README

Dependencies between milestones: Milestone 2 depends on Milestone 1 (data model and config needed before GitHub collection). Milestone 3 depends on Milestone 2 Phase B (delta must be collected before reports can be generated). Milestone 4 depends on Milestones 2 and 3 (CLI wires completed functionality).

## Task Breakdown

Each task must include exactly one routing tag:
- `coding`: implemented by Claude
- `analyze`: executed via Codex (`/humanize:ask-codex`)

| Task ID | Description | Target AC | Tag | Depends On |
|---------|-------------|-----------|-----|------------|
| T1 | Define data model structs in library crate (GlobalConfig, ProjectConfig, SourceConfig, SourceState, RunManifest, NormalizedEvent) | AC-1, AC-6 | coding | - |
| T2 | Implement global config read/write (~/.watcher/config.toml) with atomic writes, env var overrides, and token redaction | AC-2 | coding | T1 |
| T3 | Implement project config read/write (watcher.toml) with validation | AC-1, AC-3 | coding | T1 |
| T4 | Implement timezone resolution and time window calculation (bootstrap, incremental, backfill) | AC-4, AC-5, AC-8 | coding | T1 |
| T5 | Implement GitHub REST API client (auth, pagination, rate-limit retry, ETag) | AC-4, AC-5 | coding | T1, T2 |
| T6 | Implement delta collection (raw NDJSON save, /issues PR filtering, normalize to Markdown, node_id dedup) | AC-4, AC-5 | coding | T4, T5 |
| T7 | Implement per-source cursor state management (4-case rules, atomic temp+rename writes) | AC-6 | coding | T1, T6 |
| T8 | Implement source add/list/remove commands with URL normalization | AC-3 | coding | T1, T3 |
| T9 | Implement LLM client (OpenAI-compatible chat completions, configurable base_url/api_key/model) | AC-7 | coding | T1, T2 |
| T10 | Implement report generation (topic-based prompt construction, privacy boundary enforcement, Markdown output with append semantics for backfill) | AC-7 | coding | T6, T9 |
| T11 | Implement doctor command (multi-check validation, warning vs error distinction) | AC-9 | coding | T2, T3, T5, T9 |
| T12 | Implement CLI layer (all clap commands, exit code mapping, top-level error handler) | AC-10 | coding | T7, T8, T10, T11 |
| T13 | Implement file locking (.watcher.lock with PID check) and signal handling (SIGINT/SIGTERM cleanup) | AC-10 | coding | T3 |
| T14 | Write unit tests (URL parsing/normalization, TOML round-trip, time window calc, source-id generation, cursor rules, dedup, malformed config) | AC-1 through AC-10 | coding | T1-T13 |
| T15 | Write mock API tests (GitHub responses: normal, paginated, rate-limited, empty, auth error, PR-in-issues; LLM responses: normal, error, empty, malformed) | AC-4, AC-5, AC-7 | coding | T5, T6, T9, T10 |
| T16 | Write CLI integration tests (init→config→source→run in temp dirs, verify file layout, exit codes, and redaction) | AC-1 through AC-10 | coding | T12, T13 |
| T17 | Write README (cargo install, usage examples, config reference, plaintext token warning, LLM privacy note) | AC-1 | coding | T12 |
| T18 | Review error handling completeness and exit code consistency across all code paths | AC-10 | analyze | T12 |
| T19 | Review token/secret redaction in all output paths (stdout, stderr, logs, error messages) | AC-2.1 | analyze | T12 |
| T20 | Manual acceptance test plan: run against real repos (e.g., sgl-project/sglang), verify bootstrap + incremental behavior | AC-4, AC-5 | analyze | T16 |

## Claude-Codex Deliberation

### Agreements

- Draft covers sufficient scope for MVP v0.1 with clear boundaries and explicit design decisions
- Per-source cursor state is the correct granularity (not project-wide) for partial source failure tolerance
- Privacy boundary (titles+metadata only to LLM, no full bodies/comments) is a necessary MVP guardrail
- Flat-file storage with atomic writes is appropriate for a local-first MVP without database dependencies
- Rust stack selection (clap, serde, toml, reqwest, tokio, anyhow/thiserror, directories, chrono) is well-suited to the task
- Cursor advancement needs explicit case-by-case rules rather than a single rule — resolved with 4 cases (A/B/C/D)
- GitHub /issues endpoint must filter out PR-shaped items (checking for `"pull_request"` key) to avoid double-counting with /pulls
- Backfill needs explicit append semantics for multi-day ranges and must not advance the main cursor
- All acceptance criteria are required for v0.1; the lower bound describes implementation simplicity, not feature optionality
- Case B (no LLM configured) should exit 0 with a hint, not exit 5 — LLM is an optional enhancement, not a requirement
- Missing LLM config in doctor is a WARNING, not an ERROR; exit code 0

### Resolved Disagreements

- **AC-6 cursor contradiction (Round 1)**: Original plan had conflicting cursor rules. Resolved by splitting into 4 explicit cases (A: all success → advance, B: no LLM → advance, C: LLM fail → no advance, D: collection fail → no advance).
- **Storage layout scoping (Round 1)**: Original plan did not scope raw/ and logs/ to per-source directories. Resolved by adding explicit on-disk layout section with sources/<source-id>/raw/ and sources/<source-id>/logs/.
- **GitHub update semantics (Round 1)**: Original plan did not specify what constitutes an "update." Resolved by specifying exact REST endpoints (/issues + /pulls), client-side updated_at filtering, and explicit PR exclusion from /issues.
- **Doctor LLM behavior (Round 1)**: Original plan had ambiguous doctor behavior for missing LLM config. Resolved — missing LLM is WARNING with exit code 0.
- **Cursor on LLM failure (Round 1)**: Listed as both decided and pending. Resolved — Case C explicitly does NOT advance cursor; delta preserved; next run covers the gap with dedup.
- **Backfill behavior (Round 2)**: Underspecified multi-day backfill naming and append/overwrite semantics. Resolved — per-day report files with append semantics; raw/log files also append; node_id dedup within each append.
- **Config inspection (Round 1)**: config get was missing. Resolved — added to AC-2; config unset explicitly deferred.
- **Command count (Round 1)**: "All 7 commands" was inaccurate. Resolved — 5 top-level commands: init, config (set/get), source (add/list/remove), run, doctor.
- **Exit codes (Round 1)**: Overdesigned with panic-catching language. Resolved — 5 documented codes, top-level error handler phrasing, explicit Case B=0 / Case C=5.
- **Lower bound vs ACs (Round 2)**: Lower bound said features "can be deferred" while ACs required them. Resolved — all ACs required; lower bound describes simpler implementations, not feature optionality.
- **GitHub PR/Issue dedup (Round 2)**: Using both /issues and /pulls would double-count PRs. Resolved — filter /issues results to skip items with `"pull_request"` field present.
- **Case B exit code (Round 2)**: Ambiguous whether no-LLM exits 0 or 5. Resolved — exits 0; LLM is optional.

### Convergence Status

- Final Status: `converged`
- Rounds executed: 3 (Phase 3 Codex first-pass + 2 convergence rounds with second Codex)
- Round 1: 9 REQUIRED_CHANGES identified, all addressed in v2
- Round 2: 5 REQUIRED_CHANGES identified, all addressed in v3
- Round 3: 0 REQUIRED_CHANGES, 0 DISAGREE — plan converged

## Pending User Decisions

- DEC-1: Bootstrap window — "today 00:00 to run_started_at" in project timezone per draft specification
  - Claude Position: Follow the draft exactly. Simplest implementation, fewest API calls, consistent with incremental-from-now philosophy.
  - Codex Position: Consider last 24h or last 7d for richer initial reports, but acknowledge the draft is explicit.
  - Tradeoff Summary: Today-only may produce empty reports for quiet projects on first run but minimizes API usage and is truest to the "daily digest" concept.
  - Decision Status: RESOLVED — Today 00:00 per draft

- DEC-2: Private repository support in MVP
  - Claude Position: Public repos only for MVP. Token with public_repo scope is sufficient. Document private repo support as post-MVP.
  - Codex Position: Agree with public-only. GHE URL parsing should not actively crash but no testing commitment.
  - Tradeoff Summary: Private repos require broader token scopes, additional auth testing, and more complex error handling. The draft assumptions lean toward MVP simplicity.
  - Decision Status: RESOLVED — Public repos only

- DEC-3: Report regeneration from local raw/delta files
  - Claude Position: Nice-to-have, defer to post-MVP. Raw JSON and delta Markdown are preserved on disk so manual or script-based regeneration is possible.
  - Codex Position: Prefer explicit `watcher report regenerate` command, but accept deferral.
  - Tradeoff Summary: A regen command adds CLI surface and state management complexity. Local files are human-readable so the value of automation is lower than other MVP features.
  - Decision Status: RESOLVED — Defer to post-MVP

- DEC-4: Plaintext token storage in ~/.watcher/config.toml
  - Claude Position: Acceptable for MVP with prominent README warning about plaintext storage, 600 file permissions, and env var override (WATCHER_GITHUB_TOKEN) as an alternative.
  - Codex Position: Agree but must be very explicit about risks in documentation.
  - Tradeoff Summary: Plaintext is a pragmatic MVP choice that avoids keychain complexity. Env var override gives security-conscious users an alternative. The README warning is the key mitigation.
  - Decision Status: RESOLVED — Plaintext with README warning + env var override

- DEC-5: GitHub Enterprise in MVP
  - Claude Position: Out of scope. URL parsing should accept GHE-style URLs (github.internal.com/owner/repo) without crashing, but no testing, documentation, or feature commitment.
  - Codex Position: Agree.
  - Tradeoff Summary: GHE adds API base URL configuration, different rate limit semantics, and testing surface. Not worth the MVP complexity. Not crashing on GHE URLs is a zero-cost courtesy.
  - Decision Status: RESOLVED — Out of scope; parse without crashing

## Implementation Notes

### Code Style Requirements
- Implementation code and comments must NOT contain plan-specific terminology such as "AC-", "Milestone", "Step", "Phase", or similar workflow markers
- These terms are for plan documentation only, not for the resulting codebase
- Use descriptive, domain-appropriate naming in code instead

### On-Disk Layout (Reference)

```
~/.watcher/
  config.toml          # Global: github_token, llm section, optional hf_token placeholder

<project>/
  watcher.toml          # Project: name, schema_version, timezone, topics[], sources[]
  .watcher.lock         # Advisory lock file during run (contains PID)
  sources/
    <source-id>/        # source-id = slug(owner-repo), e.g. "sgl-project-sglang"
      config.toml       # name, type="github", url, owner, repo
      state.toml        # last_successful_run_at, last_run_id (created after first successful run)
      raw/
        YYYY-MM-DD.json # Newline-delimited JSON: one line per API item, filtered to time window
      logs/
        YYYY-MM-DD.md   # Normalized Markdown delta: ## <type> #<number> <title> per item
  reports/
    YYYY-MM-DD.md       # LLM-generated daily report aggregating all sources
```

### Default Topics

The three default topics used for LLM prompt construction:

- `project_updates`: What important changes happened in the project today?
- `architecture_changes`: Are there architecture, module boundary, or core code path changes?
- `community_signals`: Which PRs/Issues reflect community attention and direction?

### Cursor Advancement Rules (Reference)

| Case | GitHub Collection | LLM Configured | Report Generation | Advance Cursor? | Exit Code |
|------|-------------------|----------------|-------------------|-----------------|-----------|
| A    | Success           | Yes            | Success           | Yes             | 0         |
| B    | Success           | No             | Skipped           | Yes             | 0         |
| C    | Success           | Yes            | Failed            | No              | 5         |
| D    | Failed            | —              | —                 | No              | 3 or 4    |

### Exit Codes (Reference)

| Code | Meaning |
|------|---------|
| 0    | Success (reports generated, or LLM not configured — delta saved) |
| 1    | Usage/input error (invalid arguments, bad URL, malformed date) |
| 2    | Config error (unparseable config, missing required fields) |
| 3    | Auth error (bad GitHub token, 401 response) |
| 4    | Network/GitHub error (rate limited, DNS failure, connection refused) |
| 5    | Partial success (GitHub collection succeeded but report generation failed) |

--- Original Design Draft Start ---

# Watcher MVP v0.1：开源项目增量情报 CLI

## Summary

Watcher 是一个本地优先的开源项目增量情报工具。用户为项目配置 GitHub source 和关注 topic 后，Watcher 拉取新增 PR/Issue，保存 Markdown/TOML 本地知识库，并调用 OpenAI-compatible LLM 生成日报，帮助用户维护"相比之前认知，项目发生了什么变化"。

MVP 目标是跑通闭环：`init project -> add GitHub source -> run today/bootstrap delta -> LLM summary -> Markdown report -> README 安装使用说明`。

## Key Decisions

- 第一次 `watcher run` 不把 `last_successful_run_at` 设为 `0`，也不拉全历史。
- 当 source 没有运行状态时，进入 bootstrap 模式：只拉取项目时区"今天 00:00 到当前运行开始时间"的 PR/Issue 更新。
- 第一次成功运行后写入 `last_successful_run_at = run_started_at`；后续默认从该 cursor 增量拉取，避免漏跑。
- 如果用户想补历史，使用显式参数：`watcher run --since 2026-05-01`。
- LLM provider 第一版只实现 OpenAI-compatible API，支持 DeepSeek/OpenAI 这类 base URL + api key + model 配置。

## README 文案

**一句话：** Watcher helps you maintain a living mental model of fast-moving open source projects.

**中文介绍：** Watcher 是一个本地优先的开源动态追踪 CLI。你可以为一个项目配置 GitHub 仓库和关注 topic。第一次运行时，Watcher 会拉取今天的 PR/Issue 更新；之后每次运行会基于上次成功运行时间继续拉取增量更新，并用 LLM 生成 Markdown 日报。它关注的不是泛泛的新闻流，而是"这个项目相比我之前的理解，发生了哪些值得更新认知的变化"。

## Implementation Changes

- 使用 Rust 实现 CLI：`clap`、`serde`、`toml`、`reqwest`、`tokio`、`anyhow/thiserror`、`directories`。
- CLI 命令：
  - `watcher init <project-name>`：创建项目目录、`watcher.toml`、`sources/`、`reports/`。
  - `watcher config set github-token <token>`：写入 `~/.watcher/config.toml`。
  - `watcher config set llm --provider deepseek --base-url <url> --api-key <key> --model <model>`：配置 LLM。
  - `watcher source add <github-url>`：在当前项目添加 GitHub source。
  - `watcher run [project-path]`：第一次拉今天，后续从 `last_successful_run_at` 增量拉取并生成报告。
  - `watcher run --since <YYYY-MM-DD>`：手动指定历史补拉起点。
  - `watcher doctor [project-path]`：检查全局配置、项目配置、GitHub token、LLM 配置。
- 目录结构：
  - `~/.watcher/config.toml`：GitHub token、Hugging Face token 预留字段、LLM 配置。
  - `<project>/watcher.toml`：项目名、schema、timezone、sources、topics、summary 配置。
  - `<project>/sources/<source-id>/config.toml`：source 名称、类型、URL。
  - `<project>/sources/<source-id>/state.toml`：第一次成功运行后创建，保存 `last_successful_run_at`。
  - `<project>/sources/<source-id>/raw/YYYY-MM-DD.json`：GitHub API 返回摘要。
  - `<project>/sources/<source-id>/logs/YYYY-MM.md`：按天追加 delta。
  - `<project>/reports/YYYY-MM-DD.md`：LLM 生成的项目日报。
- 默认 topic：
  - `project_updates`：项目今天有什么重要变化？
  - `architecture_changes`：是否出现架构、模块边界、核心代码路径变化？
  - `community_signals`：哪些 PR/Issue 体现社区关注方向？

## First Run Rules

- 如果 `state.toml` 不存在：计算项目 timezone 下今天 00:00 到 `run_started_at` 的窗口，只抓这个窗口。
- 如果 `state.toml` 存在：从 `last_successful_run_at` 到 `run_started_at` 抓增量。
- 如果传入 `--since`：优先使用用户指定起点。
- 只有 GitHub delta 和 report 都成功写入后，才更新 `last_successful_run_at`。
- 如果没有配置 LLM，仍然保存 delta log，但跳过 report summary，并提示用户运行 `watcher config set llm ...`。

## Test Plan

- 单元测试：GitHub URL 解析、TOML 配置读写、source id 生成、bootstrap 今日窗口计算、cursor 窗口计算。
- Mock API 测试：模拟 GitHub PR/Issue 返回，验证 raw/log/report 文件生成。
- CLI 集成测试：`init -> config set -> source add -> run` 能在临时目录完成。
- 手动验收：添加 `sgl-project/sglang` 或 `sglang-omni`，第一次运行只生成今天的更新；第二次运行从上次成功时间继续增量拉取。

## Assumptions

- 安装第一版使用 `cargo install --path .`；卸载使用 `cargo uninstall watcher`。
- Homebrew、Hugging Face、blog、可视化规划、模块热力图和网页导出只保留后续扩展接口，不进入 MVP。
- Token 第一版明文保存在 `~/.watcher/config.toml`，README 明确这是 MVP 行为，后续再接系统 keychain。

--- Original Design Draft End ---
