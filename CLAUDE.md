# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Build & Test Commands

```bash
# Build
cargo build

# Run all tests
cargo test

# Run a specific test (unit or integration)
cargo test test_init_creates_project_structure

# Run all tests in a specific module
cargo test collector::tests

# Run only integration tests (the two wiremock-based test files)
cargo test --test api_tests
cargo test --test cli_tests

# Build and run the binary locally
cargo run -- <command args>

# Install from source
cargo install --path .
```

## Architecture

Watcher is a local-first Rust CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered daily Markdown reports.

### Module Map

| Module | Purpose |
|---|---|
| `src/main.rs` | Entry point: CLI dispatch, top-level command handlers for init/config/source/run/doctor. Contains the `cmd_run` orchestration (normal mode vs backfill mode) and all interactive prompts for LLM setup. |
| `src/interface/` | Interface layer: user-facing CLI surface and command argument parsing. |
| `src/interface/cli.rs` | Clap derive structs for `Cli`, `Command`, `ConfigAction`, `ConfigTarget`, `SourceAction`. |
| `src/engine/` | Engine layer: application workflow, data processing, cursor decisions, report generation, and LLM calls. |
| `src/engine/collector.rs` | `Collector` — fetches issues and PRs via `GitHubClient`, applies `WindowActivityFilter`, normalizes matches into `NormalizedEvent`, saves raw NDJSON and Markdown delta logs. Deduplicates by `node_id` both in-batch and against existing files. |
| `src/engine/filter.rs` | Generic filtering contracts: `EventFilter<T>` and `WindowActivityFilter`. Issues match only when opened in-window and not PR-shaped; PRs match when opened or merged in-window. |
| `src/engine/runner/` | Model runner boundary for text generation. Keep remote API runners and future local model runners behind `TextGenerationRunner`. |
| `src/engine/runner/llm.rs` | `LlmClient` — remote API runner supporting OpenAI-compatible (`/v1/chat/completions`) and Anthropic-compatible (`/v1/messages`) protocols. |
| `src/engine/report.rs` | Builds system prompt from project topics, builds user content from events (filters by label for architecture/community sections), calls a `TextGenerationRunner`, and writes Markdown reports. Supports both normal (overwrite) and backfill (append) modes. |
| `src/engine/cursor.rs` | Cursor management: `advance_cursor()` writes state after success, `evaluate_cursor()` decides whether to advance or hold based on collection + report outcomes. Cursor holds if collection succeeded but LLM report failed (to allow re-run without data loss). |
| `src/engine/doctor.rs` | `run_doctor()` — validates global config, project config, GitHub token, source accessibility (hits GitHub API per source). |
| `src/data/` | Data layer: external data access, source metadata management, and time-window retrieval boundaries. |
| `src/data/github.rs` | `GitHubClient` — paginated GitHub REST API client (issues + pulls endpoints). Handles ETag-based `304 Not Modified`, `403`/`429` rate-limit retry (`Retry-After`, `x-ratelimit-reset`, exponential secondary backoff), and auth error detection (401/403). `extract_owner_repo()` validates and parses GitHub URLs. |
| `src/data/source.rs` | Source CRUD: `add_source()` (validates URL, generates slug-id, writes `config.toml`), `list_sources()`, `remove_source()`. |
| `src/data/timewindow.rs` | Time window calculations: bootstrap (today 00:00 → now), incremental (last cursor → now), backfill (date range iterator), day window (full day boundaries). All windows are project-timezone-aware. |
| `src/models.rs` | Data types: `GlobalConfig`, `LlmConfig`, `ProjectConfig`, `SourceConfig`, `SourceState`, `NormalizedEvent`, `GitHubIssue`, `GitHubPullRequest`, `WatcherError` (error enum with `exit_code()` mapping), `ExitCode` (0–5, semantic). |
| `src/config.rs` | Read/write for TOML configs. Uses atomic write (write to `.tmp`, then rename) and sets file permissions `0600` on Unix for the global config. `redact_secret()` displays `[set]` instead of raw tokens. |
| `src/lock.rs` | Advisory file lock (`.watcher.lock`) with PID. Checks whether the PID is alive (Unix: `libc::kill(pid, 0)`). Cleans up on drop and on SIGINT/SIGTERM. |
| `src/logging.rs` | Minimal terminal logger for the `log` crate. Info goes to stdout; warnings/errors go to stderr. |

### Data Flow (normal run)

```
GitHub API → GitHubClient (paginated, ETag-aware)
  → Collector::collect() applies WindowActivityFilter
    → NormalizedEvent (node_id, event_type, number, title, state, labels, updated_at)
      → save_raw() → sources/<id>/raw/YYYY-MM-DD.json (NDJSON, deduplicated)
      → save_delta_log() → sources/<id>/logs/YYYY-MM-DD.md (Markdown, deduplicated)
      → generate_report() builds prompt → LlmClient → reports/YYYY-MM-DD.md
      → evaluate_cursor() → advance_cursor() writes state.toml with new ETags
```

### Key Design Decisions

- **Bootstrap vs Incremental**: First run on a source (no `state.toml`) bootstraps from today 00:00 (project timezone) to `run_started_at`. Subsequent runs go from `last_successful_run_at` to `run_started_at`. No full-history backfill unless `--since` is used.
- **Cursor advancement**: Cursor only advances if collection succeeded AND (LLM was not configured OR report generation succeeded). If LLM fails, cursor holds so the user can re-run without losing data.
- **Exit codes**: 0=Success, 1=Usage, 2=Config, 3=Auth, 4=Network, 5=PartialSuccess (data collected but report failed).
- **LLM data sent**: Only titles, numbers, labels, state, and timestamps — never issue/PR bodies or comments.
- **ETags**: Persisted per-source in `state.toml` to avoid re-fetching unchanged data on the issues endpoint.
- **GitHub rate limits**: Authenticated REST primary budget is treated as 5,000 requests/hour; secondary REST budget is treated as 900 points/minute. Rate-limited responses retry up to 3 times.
- **Activity filtering**: "Today's issue" means issue `created_at` is in the project timezone window. "Today's PR" means PR `created_at` is in-window, and "merged PR" means `merged_at` is in-window.

### Testing Patterns

- `tests/api_tests.rs`: Wiremock-based tests for `GitHubClient` + `Collector` integration. Spin up a `MockServer`, mount responders, exercise the real client against mock URLs.
- `tests/cli_tests.rs`: `assert_cmd` tests that invoke the built binary via `Command::cargo_bin("watcher")`. Use `TempDir` for isolated project directories.
- Unit tests live in `#[cfg(test)] mod tests` blocks within source files (e.g., `collector.rs`, `cursor.rs`, `github.rs`, `llm.rs`, `timewindow.rs`).

### Config File Locations

- `~/.watcher/config.toml` — global: GitHub token, LLM config (permission `0600` on Unix)
- `<project>/watcher.toml` — project: name, timezone, topics, schema_version
- `<project>/sources/<source-id>/config.toml` — source metadata (owner, repo, URL, type)
- `<project>/sources/<source-id>/state.toml` — runtime cursor (last_successful_run_at, ETags)
