# OpenCode schema adapter implementation

## Root cause

The source can open as valid SQLite while using OpenCode 2.3 tables instead of the legacy message/session tables. Legacy page/anchor SQL then fails and aborts the sync driver. Real v2 usage also moves role into the type column, model into model.id, and tools into assistant content.

## Changed surfaces

- `src/parsers/opencode.rs`: detect legacy/v2/empty layouts before touching checkpoints; keep unknown schemas fatal. V2 completed assistant rows use numeric JSON time.completed as visibility high water and event time. Raw archive retains original time_created. Resume the entire completion timestamp boundary, skipping checkpointed ids. V2 inline tools share parent message shard commits. Legacy parts keep their existing independent rowid scan. Empty source schema returns explicit last_error without cursor writes or history deletion.
- `src/parsers/behavior.rs`: recognize observed shell as a Bash builtin and observed skill input.id as fallback for skill input.name.
- `tests/sync/sources/opencode.rs`: synthetic metadata-only v2 fixture and six regression scenarios; no user conversation copied.

## Red/green evidence

- Red: `cargo test --locked --all-features --test sync opencode_v2_imports_completed_usage_model_inline_tools_and_raw_archive -- --test-threads=1` ran before parser edits. Result: 0 passed, 1 failed, 157 filtered; exact cause `no such table: message` (SQLite error code 1).
- Initial green: `cargo test --locked --all-features --test sync opencode_v2 -- --test-threads=1`: 5 passed, 158 filtered.
- Complete OpenCode integration slice: `cargo test --locked --all-features --test sync opencode -- --test-threads=1`: 18 passed, 145 filtered (7.74s).
- Schema-preflight unit: `cargo test --locked --all-features --lib schema_preflight_distinguishes_empty_and_partial_sources -- --test-threads=1`: 1 passed, 1052 filtered.
- Complete sync target: `cargo test --locked --all-features --test sync -- --test-threads=1`: 163 passed (134.97s), including existing failure-job, raw-archive, legacy-accounting, recent-window and progress regressions.
- `cargo fmt --all --check`: PASS after the main session applied mechanical formatting to preexisting help/report edits. Owned-file `git diff --check`: PASS. Full clippy/shared Rust gate and `just ci` belong to the main session.

## Same-pattern sweep

OpenCode paging and anchor queries now both select the same schema and visibility expression. The two legacy part helpers are called only for the Legacy variant; v2 uses inline content and never guesses part-table payloads. The model and tool-shape differences are covered by positive tests, so a table-name-only patch cannot pass. Unknown table/SQL failures are not swallowed; the existing failed-run test still passes. No other OpenCode legacy-message SQL path remains unguarded.

## Regression coverage

1. Exact model/token/event timestamp mapping; executed=false inline shell/skill calls still import; event/session association; safe tool preview; raw original created time; no source byte changes; second sync inserts zero.
2. Incomplete positive-token assistant is deferred; after completion it imports final counters despite a newer-created row already imported; lower id at the same completion timestamp is recovered. User-typed row with apparent tokens is excluded.
3. Legacy→v2 anchor reset retains legacy history and imports an older-completed v2 row.
4. V2 recent-days follows completion/event time, includes an old-start/recent-finish request, leaves cursor unchanged, and later full sync recovers older usage. Archive stays off by default.
5. 1002 rows at one completion timestamp span two page commits, each checkpoint observed atomically after commit; second sync imports zero.
6. Empty source after positive history preserves exact cursor/history and permits healthy Claude import; explicit source last_error remains visible.
7. In-module schema test distinguishes empty/known layouts and rejects partial legacy/v2 tables; existing job-failure test remains unchanged.

## Boundaries

- Existing OpenCode token accounting and costs remain unchanged; no session cached aggregates imported and no accounting version bump.
- No source DB writes, compatibility views, rebuild, multi-DB selection changes, or speculative session_part reader.
- Completion watermark SQL scans a JSON expression with no upstream completion index. This prioritizes finalization correctness; no performance improvement is claimed.
- Real sample set contains only completed messages. Streaming regression is a controlled synthetic lifecycle test; parent owns real data read-only acceptance and full CI.
