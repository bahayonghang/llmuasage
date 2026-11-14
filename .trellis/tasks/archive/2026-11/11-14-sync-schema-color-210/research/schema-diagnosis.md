# Research: OpenCode schema transition causing sync failure

- Query: Diagnose `llmusage sync` → `no such table: message`, including source discovery, cursor, raw archive, and tool ingestion consequences.
- Scope: internal source inspection plus read-only local SQLite schema probes; no user message contents inspected.
- Date: 2026-11-14

## Findings

**Evidence update:** the user later generated real usage and approved sample-backed implementation. See `research/v2-sample-evidence.md` for current parsing evidence, sanitized fixture and cursor strategy. Initial no-parser recommendations below are historical, not the current task boundary.

### Root cause and proof

The parser assumes the legacy OpenCode `message`/`session`/`part` schema, while the installed OpenCode database uses `session_message`/`session_v2`/`session_part`; a valid SQLite database passes `PRAGMA schema_version` and then the legacy table query aborts the complete sync.

- `src/parsers/opencode.rs:130`: source connection is accepted solely on successful SQLite open/schema-version read.
- `src/parsers/opencode.rs:372`: `open_source_db` is correctly read-only with a five-second busy timeout. It does not establish the OpenCode application schema.
- `src/parsers/opencode.rs:434`: nonempty persisted cursor invokes an anchor existence query against `message` (`:443`) before any page loading.
- `src/parsers/opencode.rs:395`: fresh/default cursor reaches page loading, whose SQL uses `message`, `session`, and `project` (`:409`). Both missing-table errors propagate with `?`.
- `src/parsers/driver.rs:193`: parser `.await?` aborts all remaining sources; `src/sync/engine.rs:388` propagates that failure. The preceding Grok legacy-accounting warning comes from a separate policy and is not the cause.

Read-only probe against the local default `~/.local/share/opencode/opencode.db` (schema only, no values):

```text
legacy-page prepare failed: no such table: message
v2-page-columns prepare succeeded: [id, session_id, time_created, type, worktree, data]
v2-parts-columns prepare succeeded: [rowid, message_id, session_id, ordinal, type, call_id, time_created, data]
```

Both successful probes used `LIMIT 0`. No rows, prompts, tool arguments, session labels, or model/token values were read.

A second isolated temporary SQLite probe established why an empty/uninitialized DB also exhibits the symptom: schema version `0`, no tables, and both the fresh-page SQL and saved-anchor SQL fail with precisely `no such table: message`. This is a sibling case, not the diagnosis for the actual nonempty v2 DB.

### Confirmed v2 schema

Relevant local `sqlite_master.sql` table definitions:

- `session_message`: `id TEXT PRIMARY KEY`, `session_id TEXT NOT NULL`, `type TEXT NOT NULL`, `seq INTEGER NOT NULL`, `time_created INTEGER NOT NULL`, `time_updated INTEGER NOT NULL`, `data TEXT NOT NULL`. FK `session_id → session_v2.id`.
- `session_v2`: includes `id`, `project_id`, `directory`, metadata/title fields, cached cost/token aggregates, timestamps. FK `project_id → project.id`.
- `session_part`: `message_id`, `session_id`, `ordinal`, `type`, `call_id`, `time_created`, `time_updated`, `data`. Composite primary key `(message_id, ordinal)`; message FK points to `session_message`.
- `project.worktree` remains present and usable for the existing project join.
- `event`, `blob`, and `migration` exist, but no compatibility views exist.

The schema alone does not prove JSON payload compatibility. The parent is independently verifying minimal redacted message/token structure and upstream schema semantics. Do not assume `session_message.data.tokens`, `data.time`, `data.modelID`, or legacy tool JSON fields still exist.

### Discovery and selection

- `src/integrations/opencode.rs:163`: parser selects only the first discovered DB.
- `:175`: explicit `OPENCODE_DB` wins; otherwise `OPENCODE_HOME` restricts roots; otherwise official and legacy roots are searched.
- `:219`: discovery uses filename shape only, not schema compatibility.
- `:238` and `:254`: `opencode.db` ranks ahead of channel DBs, then lexical path order.
- Existing tests cover explicit path and channel fallback (`tests/sync/sources/opencode.rs:358`, `:399`). This task should not silently change precedence or merge several DBs into the single `local` cursor.

### Initial minimal repair boundary (historical; superseded by user-generated samples)

The parent confirmed `session_message=0`, `session_part=0`, `session_v2=0` in the local database. The file itself is populated, but the new session projection tables are empty. No positive token/message sample exists. `docs/agents/passive-parser-onboarding.md` forbids a speculative new reader without real samples and verified token semantics. Accordingly, **do not implement v2 ingestion in this task**.

Use a preflight on the already-open read-only connection, before anchor queries or cursor mutation:

1. Legacy `message` + `session` + `project` application schema → continue through unchanged legacy reader.
2. Recognized v2 `session_message` + `session_v2` + `project` schema → return nonfatal source stats with a precise unsupported-schema warning and `absent=false`. Preserve all usage history and cursor fields. This fixes global sync failure for the actual local schema without claiming new-format imports. A future nonempty v2 source must retain the explicit warning rather than silently returning successful zero imports.
3. A completely empty/uninitialized DB → return an explicit uninitialized-source diagnostic. It is not evidence of a successful source scan. Avoid destructive initialization in the third-party database.
4. Final parent planning decision R3 broadens missing-required-table handling to explicit nonfatal source degradation. True SQL/column failures remain fatal. The failed-run fixture can change from missing tables to required tables with incorrect columns, retaining its failure-recording purpose. Do not swallow arbitrary SQL prepare failures.

`stats.last_error` already blocks missing-file sweeping (`src/parsers/driver.rs:215`) and current-accounting certification (`src/sync/engine.rs:807`). Returning without cursor save/shard commit preserves checkpoints. Existing engine `SourceFailure::Other` projection can render this source warning; do not emit `SqliteOpenFailed`, since the readable source opened successfully.

This is a deliberately bounded compatibility repair: finish healthy-source synchronization and expose that the newer source layout is unsupported. It does not import v2 usage, and final user wording must state that limit. Do not create compatibility views, delete the source database, force rebuilds, or change source discovery precedence.

### Deferred v2 adapter considerations

A later sample-backed adapter must route anchor lookup, message paging, part upper-bound, and part paging through the same selected schema. Patching only message paging still breaks saved cursors. V2 part primary keys use `(message_id, ordinal)`; association must come from source columns when legacy JSON `id`/`messageID`/`sessionID` fields are absent. Cached session token totals cannot be imported in addition to per-message usage. Verified JSON time/model/token semantics are a prerequisite.

### Cursor, archive, and history boundaries

- Existing message cursor uses `(time_created, same-timestamp ids)`, independently from part `rowid`; anchors deliberately detect replacement rather than file length/mtime (`src/parsers/opencode.rs:135`). The DB need not reset merely because the application schema changed when preserved message ids still anchor correctly.
- `snapshot_opencode_cursor` (`:379`) skips all cursor updates for `--recent-days`; v2 must keep this.
- Data and cursor snapshots commit together (`:243`, `:305`, `:331`); `tests/sync/sources/opencode.rs:528` guards this. Keep these transaction boundaries.
- If v2 part rowids restart while message anchors survive a schema migration, existing `last_part_rowid` can exceed the new table upper bound. Parent should decide and test the minimum schema-transition cursor adaptation; resetting the part scan and preserving stable tool keys may be necessary.
- Raw archive serializes the normalized source row (`serialize_opencode_row`, `:600`) only when enabled (`:155`, `:218`). Ensure v2 uses verified original row data and preserves event association; `tests/sync/runtime/raw_archive.rs:130` covers legacy behavior.
- Missing DB and corrupt/unreadable DB currently return stats without advancing the successful cursor (`tests/sync/sources/opencode.rs:317`, `:586`). Do not regress them.
- Actual malformed schema is currently intentionally fatal: `tests/sync/jobs.rs:4` seeds `CREATE TABLE broken` using `tests/sync/main.rs:1198` and verifies failed-run recording. Preserve that test's purpose rather than rewriting it to bless swallowed source errors.

### Proposed regression coverage

- Recognized v2-only fixture: unfixed code fails with reported missing-table error; repaired run succeeds overall with explicit positive `last_error` identifying unsupported OpenCode schema, `absent=false`, and zero import claims for that source.
- A separately seeded healthy source still imports in ordinary multi-source sync, proving the source cannot abort all following sources.
- Seed historical OpenCode usage and nondefault message/part cursor first; point at recognized v2 fixture and assert exact history/cursor preservation, no accounting recertification, and no missing-file sweep.
- Empty DB reports an explicit uninitialized-source diagnostic without source or local cursor mutation; source remains read-only.
- Existing malformed `broken` schema fixture still records a failed run (`tests/sync/jobs.rs:4`).
- Existing legacy import, same-timestamp high water, part idempotency, replacement recovery, recent-window cursor preservation, corrupt DB, read-only, and raw archive tests remain passing.
- Human CLI positive diagnostic and canonical JSON/shard data remain distinct; no translated/presentation text should enter persisted source data merely for terminal styling.

## Files Found

- `src/parsers/opencode.rs`: source parser, SQL, high waters, normalization, raw records, tool facts.
- `src/integrations/opencode.rs`: explicit environment and official/legacy/channel DB discovery.
- `src/parsers/driver.rs`: sequential source parser dispatch, failed parse propagation, missing-file sweeps.
- `src/sync/engine.rs`: whole-run aggregation, notice projection, status/accounting certification.
- `src/parsers/feedback.rs`: private typed known-source feedback channel.
- `src/store/cursor.rs`: OpenCode cursor persistence.
- `tests/sync/sources/opencode.rs`: legacy import, cursor, tool, discovery, read-only, corrupt-db regressions.
- `tests/sync/jobs.rs`: malformed-schema failure recording.
- `tests/sync/main.rs`: fixture builders for schema and messages.
- `tests/sync/runtime/raw_archive.rs`: source row archive behavior.

## Related Specs

- `.trellis/spec/llmusage/backend/source-sync-contracts.md`: presentation-only private feedback, canonical source stats, missing sweeps, sync contracts.
- `.trellis/spec/llmusage/backend/token-accounting-contracts.md`: legacy history preservation and nonreasoning token totals.
- `docs/adr/0001-source-registry-and-parser-trait.md`: parser/driver boundary.
- `docs/adr/0006-source-file-state-machine.md`: successful-inventory sweep boundaries.

## External References

No external references used here. Current installed database schema is stronger evidence for the reported failure than assuming an upstream version number; the parent is verifying upstream/current payload semantics separately.

## Caveats / Not Found

- No real message or tool payload values inspected. V2 JSON normalization remains unknown; no v2 usage reader is authorized by the selected repair. The parent found all three relevant v2 session tables empty.
- Python `LIMIT 0` probes prove source schema compatibility and reproduce failure; they do not prove a Rust repair or any new-format usage import. Run the actual regression suite after implementation.
- No product files, user DBs, git state, specs, or other tasks changed.
- Filename-only discovery choosing an empty default ahead of a populated channel DB is a sibling risk; do not broaden this fix into multi-DB ingestion without a separate cursor design.
