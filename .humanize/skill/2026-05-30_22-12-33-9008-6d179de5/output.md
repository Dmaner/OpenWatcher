**AGREE**

- Cursor advancement is now explicit and resolves the original LLM-failure ambiguity: collection succeeds + LLM fails means cursor does not advance.
- Per-source storage layout is now coherent: each source has its own `config.toml`, `state.toml`, `raw/`, and `logs/`.
- Per-source cursor state granularity is defined.
- Doctor now treats missing LLM config as a warning, not a failure.
- `config get` is added, and `config unset` is explicitly deferred.
- GitHub collection is much better specified: REST endpoints, pagination, client-side `updated_at` filtering, and no GraphQL.
- Bootstrap window is explicitly specified as project-local today 00:00 to `run_started_at`.

**DISAGREE**

- GitHub PR/Issue dedup semantics are still wrong or incomplete. `GET /issues` includes pull requests as issue-shaped items, and `GET /pulls` also returns those PRs as pull-request-shaped items. Dedup by `node_id` may not collapse them because the issue node and pull request node can differ. The plan must say either: filter `issues` results where `pull_request` exists, or intentionally collect PRs only from `/pulls` and non-PR issues only from `/issues`.

- Backfill is still underspecified despite the “resolved” note. AC-8 says it produces “a report for the backfill day range,” but the layout only defines `reports/YYYY-MM-DD.md`. It does not define report naming for multi-day backfills, whether existing raw/log/report files are appended, overwritten, merged, or rejected, or how duplicate preserved deltas are handled.

- Lower bound still contradicts acceptance criteria. The ACs require `config get`, `source list/remove`, file locking, backfill, and ETags, but the Lower Bound says those can be deferred post-MVP. That makes the implementation target ambiguous.

- Exit code `5=partial success (collected but no report)` conflicts with optional LLM behavior. Case B says no LLM configured is acceptable and cursor advances. The plan should state whether Case B exits `0` or `5`. If LLM is optional, Case B should probably be exit `0` with a warning.

- Raw file format has a small contradiction: layout says newline-delimited JSON, but AC-4 says empty activity writes an empty raw JSON array. Pick one. For NDJSON, empty activity should be an empty file or a metadata manifest, not `[]`.

**REQUIRED_CHANGES**

1. Fix GitHub duplicate semantics:
   - Either exclude PRs from `/issues` by skipping issue items with `pull_request`, or define a stable cross-endpoint identity rule that actually maps issue-form PRs to pull-form PRs.

2. Fully specify backfill persistence:
   - Report filename for single-day and multi-day backfills.
   - Whether raw/log/report files append, overwrite, merge, or fail if present.
   - Dedup behavior when backfill overlaps normal runs.

3. Reconcile Lower Bound with ACs:
   - Either remove the “can be deferred” items from ACs, or state clearly that all ACs are required for v0.1 and the lower bound is only a contingency slice, not acceptance.

4. Define Case B exit code:
   - No LLM configured should have an explicit exit code and test expectation.

5. Resolve the DEC numbering collision:
   - Original DEC-1 was LLM failure cursor behavior and is resolved.
   - Current pending “initial bootstrap window” decision should be renamed, e.g. DEC-6.

**OPTIONAL_IMPROVEMENTS**

- Add `--until` for backfill so date ranges are explicit instead of implied as `--since` to now.
- Add a run manifest per source/day to record `run_id`, window start/end, item counts, and whether report generation succeeded.
- Use GitHub Issues API `since` where possible to avoid scanning all pages, while still applying client-side filtering.
- Add `source remove --yes` for noninteractive testability.
- Consider a future `watcher report regenerate` command, but it does not need to block MVP.

**UNRESOLVED**

- Bootstrap UX remains genuinely unresolved: today-only vs last 24h vs last 7d. The plan currently chooses today-only, but the pending decision says this is still open.
- Private repo scope remains open. The ACs imply token-authenticated access works, but the pending decision says public-only may be MVP.
- Report regeneration remains open but can stay post-MVP.
- Plaintext token storage is acceptable only if the README warning and env-var override remain required.
- GitHub Enterprise should remain explicitly out of MVP unless the user decides otherwise.

**CONVERGENCE_ASSESSMENT**

NO. The plan is close, and most round 1 blockers are addressed, but convergence is not complete because GitHub PR/Issue dedup, backfill file/report semantics, lower-bound vs AC scope, and Case B exit behavior still create implementation ambiguity.
