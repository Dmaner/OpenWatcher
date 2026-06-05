# Watcher

Watcher helps you maintain a living mental model of fast-moving open source projects.

A local-first CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered Markdown daily reports, helping you understand "what changed in this project since I last checked."

## Installation

```bash
cargo install --path .
```

To uninstall:

```bash
cargo uninstall watcher
```

## Quick Start

```bash
# 1. Initialize a project
watcher init my-project

# 2. Configure GitHub token
watcher config set github-token <your-github-token>

# 3. Add a source repository
watcher source add https://github.com/sgl-project/sglang

# 4. Run today's collection
watcher run my-project
```

## Commands

### `watcher init <project-name>`

Create a new watcher project with `watcher.toml`, `sources/`, and `reports/`.

### `watcher config set`

Configure global settings stored in `~/.watcher/config.toml`:

```bash
# Set GitHub personal access token
watcher config set github-token <token>

# Configure LLM provider (OpenAI-compatible API)
watcher config set llm --provider openai --base-url https://api.openai.com --api-key <key> --model gpt-4o

# Or use DeepSeek
watcher config set llm --provider deepseek --base-url https://api.deepseek.com --api-key <key> --model deepseek-chat
```

### `watcher config get <key>`

Read a configuration value (tokens are displayed as `[set]`):

```bash
watcher config get github_token
watcher config get llm.model
```

### `watcher source add <github-url>`

Add a GitHub repository as a tracking source:

```bash
watcher source add https://github.com/owner/repo
```

### `watcher source list`

List all configured sources with their run status.

### `watcher source remove <source-id>`

Remove a source and all its data:

```bash
watcher source remove <source-id> --yes
```

### `watcher run [project-path]`

Collect today's PR/Issue updates and generate a report. On first run, fetches from today 00:00 (project timezone). On subsequent runs, fetches incrementally from the last successful run.

```bash
# Run from project directory
watcher run

# Run from elsewhere
watcher run my-project

# Backfill from a specific date
watcher run --since 2026-05-01

# Rebuild today's local data and report
watcher run --reset-today
```

`--reset-today` removes today's raw files, delta logs, and report, then resets each source cursor to today's 00:00 in the project timezone before running again. Use it when you want to regenerate today's collection and LLM summary from scratch.

### `watcher doctor [project-path]`

Validate configuration and connectivity:

```bash
watcher doctor
```

## GitHub Rate Limiting

Watcher uses authenticated GitHub REST requests. GitHub's primary REST limit for a personal token is 5,000 requests per hour, and common REST `GET` requests count as 1 point against the secondary limit of 900 points per minute.

The GitHub client follows pagination through the `Link` header, uses ETags with `If-None-Match`, retries rate-limited `403`/`429` responses up to 3 times, honors `Retry-After` first, falls back to `x-ratelimit-reset` when `x-ratelimit-remaining` is `0`, and otherwise uses exponential secondary-limit backoff starting at 60 seconds.

## Directory Structure

```
~/.watcher/
  config.toml          # Global: GitHub token, LLM config

<project>/
  watcher.toml          # Project: name, timezone, topics
  .watcher.lock         # Advisory lock during run
  sources/
    <source-id>/
      config.toml       # Source metadata
      state.toml        # Run cursor (created after first successful run)
      raw/
        YYYY-MM-DD.json # Raw GitHub API data (NDJSON)
      logs/
        YYYY-MM-DD.md   # Normalized Markdown delta
  reports/
    YYYY-MM-DD.md       # LLM-generated daily report
```

## Security Notes

### Token Storage (MVP)

GitHub tokens are stored in **plaintext** at `~/.watcher/config.toml` with file permissions set to 600 (owner read/write only). This is an MVP behavior. Future versions will integrate with the system keychain.

As an alternative, you can use environment variables:

```bash
export WATCHER_GITHUB_TOKEN=<your-token>
export WATCHER_LLM_API_KEY=<your-api-key>
```

Environment variables take precedence over config file values.

### LLM Data Sharing

Watcher sends GitHub activity metadata to the LLM provider for report generation: PR/Issue titles, numbers, labels, state, timestamps, URLs, participant usernames/counts, PR review counts, changed file paths, file counts, additions, and deletions. Watcher does **not** deserialize, save, or send issue bodies, PR bodies, comment bodies, review bodies, diffs, or patches.

## Requirements

- Rust toolchain (install via [rustup](https://rustup.rs))
- GitHub personal access token (public_repo scope for public repos)
- Optional: OpenAI-compatible LLM API access (OpenAI, DeepSeek, etc.)

## License

MIT
