CORE_RISKS

- GitHub “updates” semantics are underspecified. PR/Issue `updated_at` does not cleanly map to meaningful changes, and comments, reviews, labels, commits, timeline events, reactions, and status changes may require different endpoints.
- Cursor correctness is fragile. If `last_successful_run_at` is based on wall-clock time, updates arriving during the run or sharing timestamp granularity can be missed unless the query window has overlap and deduplication.
- The rule “write cursor only after GitHub delta and report succeed” conflicts with “without LLM configured, save delta logs but skip report.” You need to define whether this advances the cursor.
- First-run “today 00:00” is simple but may produce empty or low-context reports. Users often expect recent project intelligence, not only same-day activity.
- GitHub API rate limits and pagination can dominate behavior even for MVP. Public repos, private repos, many sources, comments/reviews, and timeline APIs can multiply requests quickly.
- Plaintext token storage is acceptable only if very explicit. The tool must avoid logging tokens, printing config values, or including secrets in error reports.
- LLM report generation can fail for reasons unrelated to collection: network, auth, token limit, malformed provider response, rate limits, model errors. Tying run success to report success may cause repeated refetches and duplicate work.
- Local-first state can become inconsistent after interrupted runs, concurrent invocations, manual edits, or partially written files unless writes are atomic and state transitions are explicit.

MISSING_REQUIREMENTS

- Define what counts as a source: GitHub repo only, org/user, issue query, project board, saved search, or individual PR/Issue URL.
- Define supported GitHub URL formats: `https://github.com/owner/repo`, trailing slash, `.git`, SSH URLs, GitHub Enterprise, private repos.
- Add `source list`, `source remove`, and likely `source status`; otherwise users cannot inspect or correct project state.
- Add config inspection and deletion: `config get`, `config unset`, token redaction, and precedence rules for env vars versus config file.
- Specify report output format and naming: Markdown? JSON? daily filename by project timezone? overwrite or create revisions?
- Specify raw/delta retention policy. Local-first tools can grow quickly if every API response is saved forever.
- Define deduplication rules for reruns and overlapping windows.
- Define timezone configuration. “Project timezone” is mentioned but not how it is set, stored, validated, or defaulted.
- Define behavior for no activity: empty report, skipped report, or “no updates” report.
- Define CLI exit codes for doctor, auth failure, partial collection, LLM failure, invalid config, and no updates.
- Define private repo behavior and required GitHub token scopes.
- Define manual acceptance data: which real repos, which fake/mocked events, and expected digest shape.
- Define privacy expectations: whether repo content, comments, usernames, and issue bodies are sent to the LLM provider.

TECHNICAL_GAPS

- The data model is missing. You need explicit structs for source config, source state, run state, normalized events, raw API snapshots, and generated reports.
- The state machine is missing. A robust MVP likely needs stages such as `collect_started`, `collect_succeeded`, `report_started`, `report_succeeded`, with run IDs and timestamps.
- GitHub API strategy is not specified. REST search, Issues API, Pulls API, Timeline API, Reviews API, and GraphQL each have different tradeoffs.
- Pagination, retries, backoff, ETags, conditional requests, and abuse-rate-limit handling are not addressed.
- Atomic file writes and file locking are not addressed. Multiple `watcher run` invocations could corrupt state or produce duplicate reports.
- `anyhow/thiserror` split needs a convention: `thiserror` for domain/library errors, `anyhow` for CLI boundary is reasonable.
- Date/time crate choice is missing. Rust’s standard library is not enough for project timezones and date windows; likely need `time` or `chrono` plus timezone support.
- LLM abstraction is underdesigned. OpenAI-compatible APIs still vary in auth headers, response shape details, context limits, streaming, and error format.
- Prompting and token budgeting are missing. Large active repos can exceed context limits quickly; MVP needs summarization/chunking or hard truncation rules.
- `doctor` needs concrete checks: config parse, token presence, GitHub auth call, repo access for sources, LLM health call, writable directories, and state schema compatibility.
- Test plan is directionally good but should include interrupted runs, duplicate windows, rate-limit responses, pagination, malformed TOML, and redaction.

ALTERNATIVE_DIRECTIONS

- Use GitHub GraphQL for collection.
  Tradeoff: fewer round trips and more tailored queries, but higher schema/query complexity and harder mocking.

- Use REST API first.
  Tradeoff: simpler and familiar, but more calls are needed to gather PR reviews, comments, timeline events, and linked issue context.

- Advance collection cursor after successful GitHub delta, independent of report generation.
  Tradeoff: avoids repeated API collection when LLM fails, but requires a separate “pending report” queue/state.

- Keep the current all-or-nothing cursor.
  Tradeoff: simpler mental model, but repeated LLM failures can cause repeated fetches and duplicate local artifacts unless carefully deduped.

- First run defaults to last 24 hours or last 7 days instead of today 00:00.
  Tradeoff: better initial value, but more API calls and higher chance of large reports.

- Store token only in environment variable for MVP.
  Tradeoff: less convenient but avoids plaintext secret persistence.

- Store plaintext config but support env override and redact aggressively.
  Tradeoff: pragmatic for MVP, but must be documented clearly.

- Generate report from normalized local delta files only.
  Tradeoff: improves reproducibility and lets failed reports be regenerated, but requires stronger local schema design.

QUESTIONS_FOR_USER

- Should MVP optimize for public repos only, or must private repos work in v0.1?
- What exactly is a “GitHub source”: repository URL only, or broader GitHub queries?
- Should `watcher run` advance the cursor when GitHub collection succeeds but LLM report generation fails?
- What should happen when LLM is not configured: is the run successful, partially successful, or failed?
- What initial window gives the expected user experience: today only, last 24 hours, last 7 days, or configurable?
- Should reports be reproducible from saved local deltas without hitting GitHub again?
- Is plaintext token storage acceptable if environment variables are also supported?
- What report format is required for MVP: Markdown only, JSON metadata plus Markdown, or both?
- Should Watcher send full issue/PR bodies and comments to the LLM, or only metadata and extracted snippets?
- Is GitHub Enterprise in scope for MVP?

CANDIDATE_CRITERIA

- `watcher init <project-name>` creates a valid project with `watcher.toml`, `sources/`, `reports/`, and a configured timezone default.
- `watcher source add <github-url>` accepts canonical GitHub repo URLs, rejects invalid/non-repo URLs, generates stable source IDs, and prevents duplicates.
- `watcher run` creates a run record with a deterministic window, fetches paginated GitHub updates, writes normalized delta files, and records source state atomically.
- Re-running with an overlapping window does not duplicate events in the normalized delta.
- `watcher run --since <YYYY-MM-DD>` backfills from the requested date in the project timezone and records the chosen window in run metadata.
- If GitHub collection succeeds and LLM is unavailable, local deltas are preserved and the CLI clearly reports that no digest was generated.
- If report generation fails after collection, the user can retry report generation without refetching GitHub data, or the draft explicitly accepts the refetch behavior.
- `last_successful_run_at` semantics are documented and covered by tests for success, partial success, and failure.
- `watcher doctor` validates global config, project config, token auth, source access, LLM config, writable paths, and prints secrets only as redacted values.
- Unit tests cover URL parsing, source ID generation, timezone window calculation, TOML read/write, cursor update rules, and malformed config.
- Mock API tests cover pagination, rate limits, auth failure, empty activity, comments/reviews, and duplicate timestamp boundaries.
- CLI integration tests run in temp directories and verify file layout, exit codes, stdout/stderr hints, and secret redaction.
