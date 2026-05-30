# Ask Codex Input

## Question

You are the SECOND reviewer in round 3 (FINAL) of a convergence loop. Verify all REQUIRED_CHANGES from round 2 are resolved. This is the last review round — maximum rounds reached after this.

## Round 2 REQUIRED_CHANGES and Their Resolutions

### RC-1: GitHub duplicate semantics (FIXED)
Old issue: /issues endpoint returns both issues and PRs; using both /issues and /pulls would double-count PRs.
Fix: Filter /issues results — skip any item where `"pull_request"` field is present (those are PRs). Collect non-PR issues from /issues, collect PRs from /pulls. Dedup key is `id` (issue number) within /issues, `id` within /pulls. No cross-endpoint dedup needed since the filter guarantees disjoint sets. This is now specified in AC-4.

### RC-2: Backfill persistence (FIXED)
Old issue: Multi-day backfill report naming and append/overwrite behavior unspecified.
Fix: 
- Backfill produces one report per calendar day in the range: reports/YYYY-MM-DD.md (same naming as normal runs)
- If a report file already exists for a given day (from prior normal run or backfill), the backfill APPENDS a "## Backfill (run <run_id>)" section rather than overwriting
- Per-source raw/YYYY-MM-DD.json follows the same append semantics if file exists
- Per-source logs/YYYY-MM-DD.md follows the same append semantics if file exists
- Dedup by node_id within each append operation (no duplicate entries within same file)
- This is now specified in AC-8.

### RC-3: Lower Bound vs ACs (FIXED)
Old issue: Lower Bound said features "can be deferred" while ACs required them.
Fix: Lower Bound rewritten. All ACs are required for v0.1. The lower bound describes the simplest implementation that satisfies all ACs — e.g., config get can return raw TOML values, file locking can be a simple .lock file with PID check instead of fs2, backfill can process one day at a time sequentially. No AC is optional.

### RC-4: Case B exit code (FIXED)
Old issue: Case B (collection success, no LLM configured) exit code was ambiguous between 0 and 5.
Fix: Case B exits 0 (success). stderr prints: "LLM not configured — reports disabled. Run 'watcher config set llm ...' to enable." Exit code 5 is reserved for Case C only (collection success + LLM configured but LLM failed). This is now specified in AC-10 positive tests.

### RC-5: DEC numbering collision (FIXED)
Old issue: Original DEC-1 (cursor on LLM failure) was resolved but numbering had collision.
Fix: Pending decisions renumbered DEC-1 through DEC-5 with no collisions. Resolved decisions are tracked in "Resolved Disagreements" not in pending decisions.

## FINAL Plan Summary (v3)

### Goal Description
Implement Watcher MVP v0.1: a local-first Rust CLI that tracks GitHub repository PR/Issue updates and generates LLM-powered Markdown daily reports with per-source cursor-based incremental collection.

### Acceptance Criteria (condensed — showing only changes from v2)

AC-4 (updated): GitHub Collection — Bootstrap
- Positive: /issues filtered to exclude items with `"pull_request"` field; PRs collected only from /pulls. Dedup key: `id` within each endpoint.
- All other AC-4 items unchanged from v2.

AC-8 (updated): Backfill Mode  
- Positive: Multi-day backfill produces one reports/YYYY-MM-DD.md per calendar day. If file exists, appends "## Backfill (run <run_id>)" section. Raw/log files also append if exist. Dedup by node_id within each append.
- All other AC-8 items unchanged from v2.

AC-10 (updated): CLI Robustness
- Positive: Case B (no LLM configured) exits 0 with stderr hint. Case C (LLM configured but failed) exits 5. Exit code 5 = "partial success: collected but report generation failed."
- All other AC-10 items unchanged from v2.

### On-Disk Layout (unchanged from v2)

### Path Boundaries

Upper Bound: Full implementation of all commands with GitHub REST API (pagination, ETags, rate-limit retry), OpenAI-compatible LLM, atomic writes, file locking, privacy boundary (titles+metadata only to LLM), exit codes 0-5, unit + mock API + CLI integration tests, README with security warnings.

Lower Bound: All ACs satisfied with straightforward implementations. config get returns raw TOML value strings. File locking via simple PID-check .lock file. Backfill processes days sequentially. ETags handled via reqwest default behavior. No AC is optional — every AC must pass.

Allowed Choices: (unchanged from v2)

### Milestones (unchanged from v2)

### Task Breakdown (unchanged from v2 — 20 tasks, 17 coding + 3 analyze)

### Claude-Codex Deliberation

Agreements (cumulative across all rounds):
- Draft covers sufficient scope for MVP v0.1 with clear boundaries
- Per-source cursor state is correct granularity
- Privacy boundary (titles+metadata only to LLM) is necessary MVP guardrail
- Flat-file storage with atomic writes is appropriate
- Rust stack selection is well-suited
- Cursor advancement needs explicit case-by-case rules
- GitHub /issues endpoint must filter out PR-shaped items
- Backfill needs explicit append semantics for multi-day ranges
- All ACs are required; lower bound describes simplicity not optionality
- Case B (no LLM) exits 0, Case C (LLM fail) exits 5

Resolved Disagreements (cumulative):
- AC-6 cursor contradiction → 4-case rules (A/B/C/D)
- Storage layout scoping → explicit on-disk layout with per-source dirs
- GitHub update semantics → specified REST endpoints + client-side filter + PR exclusion from /issues
- Doctor LLM behavior → WARNING not ERROR, exit 0
- DEC-1 (cursor on LLM failure) → resolved as Case C (do not advance)
- Backfill behavior → explicit per-day reports with append semantics
- Config inspection → config get added, config unset deferred
- Command count → 5 top-level commands: init, config (set/get), source (add/list/remove), run, doctor
- Exit codes → 5 documented codes, Case B=0, Case C=5
- Upper/lower bound → rewritten: all ACs required, lower bound = simpler implementations
- GitHub PR/Issue dedup → /issues filtered to exclude pull_request items
- Case B exit code → explicit exit 0

Convergence Status: (to be assessed in this round)

### Pending User Decisions
- DEC-1: Bootstrap window — "today 00:00" per draft, or last 24h/7d? Claude: follow draft. Codex: consider richer initial window. PENDING
- DEC-2: Private repos in MVP? Claude: public only, document private as post-MVP. Codex: agree. PENDING
- DEC-3: Report regeneration from local deltas? Claude: nice-to-have, defer. Raw/delta preserved for manual use. Codex: prefer explicit command. PENDING
- DEC-4: Plaintext token + env override acceptable? Claude: yes with README warning. Codex: agree with loud warnings. PENDING
- DEC-5: GitHub Enterprise in MVP? Claude: out of scope, but parse URLs without crashing. Codex: agree. PENDING

## Instructions
This is the FINAL review round (3 of 3). Verify ALL 5 REQUIRED_CHANGES from round 2 are resolved. Output:
- AGREE: points now accepted
- DISAGREE: any remaining issues (should be minimal)
- REQUIRED_CHANGES: must be EMPTY for convergence
- UNRESOLVED: items genuinely needing user decision (should only be the 5 DEC items)
- CONVERGENCE_ASSESSMENT: YES or NO with brief reasoning

## Configuration

- Model: gpt-5.5
- Effort: high
- Timeout: 3600s
- Timestamp: 2026-05-30_22-14-42
- Tool: codex
