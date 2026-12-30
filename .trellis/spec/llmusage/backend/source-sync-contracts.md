# llmusage Source Sync Contracts

## Scenario: OpenCode legacy and v2 SQLite visibility

### 1. Scope / Trigger

Apply when changing OpenCode schema selection, message paging, anchors, raw
records, inline tool facts, or the existing `OpencodeCursor` fields.

### 2. Signatures

- Legacy tables: `message`, `session`, `project`; optional `part`.
- V2 tables: `session_message`, `session_v2`, `project`; usage is JSON in
  assistant messages, tools are `content` entries rather than `session_part`.
- `OpencodeCursor.last_time_created` retains its wire/storage name but means
  legacy creation time or v2 completion visibility time (epoch milliseconds).

### 3. Contracts

Validate application tables after read-only open and before anchors or writes.
Select page and anchor SQL from the same schema. V2 only exposes assistant
messages with integer `data.time.completed`; use that timestamp for paging and
recent-window filtering, while preserving original table creation time in raw
archive. Read `model.id` and reuse current token normalization and stable
`opencode:<message-id>` keys. Session cached aggregates are not usage events.

Resume v2 scans from the whole high-water timestamp, then skip persisted ids;
starting at max saved id loses later completions with a lower id in that ms.
Within a run, page by visibility time/id. An incompatible anchor resets the
scan watermark without deleting imported history. Recent windows do not save
cursors. Inline tools use stable tool ids and parent message/session association,
reuse safe evidence, and commit with the message shard. `executed=false` does
not negate an observed completed call. Do not scan v2 `session_part` without
verified payload evidence or count both representations.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Readable SQLite with no application tables | Explicit source error, history/cursor retained, healthy sources continue |
| Unknown/incomplete schema | Explicit failure; failed-run recording remains covered |
| V2 streaming message lacks completion | No immutable partial usage; later completion remains eligible |
| Same completion timestamp, later lower message id | Imported on next sync, then deduplicated |
| Legacy DB replaced by v2 | Schema-specific anchor recovery, old usage retained |
| Explicit or inherited `recent_days` | Completion-window import, persistent cursor unchanged |

### 5. Good/Base/Bad Cases

Good: completed v2 messages normalize model/token/tool facts once. Base: legacy
schema keeps its existing creation-watermark and optional-part behavior. Bad:
assuming SQLite open validates tables, replacing only the paging table name,
or importing session cached totals beside message usage.

### 6. Tests Required

`tests/sync/sources/opencode.rs` covers v2 model/token/tool/raw mapping,
streaming-to-complete and same-ms lower ids, legacy transition with retained
history, recent/full recovery, more than one page at equal completion times,
and empty-schema history/cursor preservation with healthy-source progress.
Keep legacy high-water/part/replacement/atomic-cursor/read-only/corrupt-db and
unknown-schema failed-job coverage.

### 7. Wrong vs Correct

Wrong: query `message` after any successful SQLite open, or persist v2 partial
token counts using creation time. Correct: select verified application schema
first, then expose only finalized v2 messages by completion visibility time.

## Scenario: Private Human Feedback Without Data Translation

### 1. Scope / Trigger

Use when adding translated sync progress, recovery explanations, source failures,
or CLI summary notices. Public engine/parser types and persisted diagnostics remain
canonical; language belongs to the presentation adapter.

### 2. Signatures

- `engine::run_once_with_feedback` accepts an optional crate-private `NoticeSink`;
  existing public entry points delegate without one.
- `sync::notices::RunNotice` carries observed coverage, recovery choice, retained
  stock, typed source issues/failures, remote outcomes and actual cancellation.
- Private `SyncFailure { kind: FailureKind, canonical: String }` retains its exact
  original `Display`. `RebuildRisk` retains host, source and protected counts.
- Private `parsers::feedback::collect(Future)` returns the existing result plus
  invocation-local neutral SQLite-open or inventory facts.
- Private `SourceFileListing::error_summary_with_feedback(SourceKind)` returns
  the unchanged canonical summary and emits typed inventory provenance only at
  the six existing parser consumers that assign this summary to `last_error`.
- Private `JobRegistry::with_presentation_observer` borrows notices and typed
  terminal errors before public event stringification, keyed by the existing job
  id. The default presentation path delegates the same locked engine core.
- `RunNotice::RemoteSkipped` carries the original host id and optional private
  importer facts alongside canonical detail. CLI progress and summary consumers
  project these same-call facts without altering the public skipped event.
- Private `RegistryFailure` retains command/status, typed terminal-write error
  and optional original typed failure. Its complete canonical Display has no
  additional Error source, avoiding duplicated persisted error chains.

### 3. Contracts

Emit notices at existing decision points, using already-observed data. Do not
rediscover inputs, query every file again, or infer state from English/Chinese
error strings. Cancellation feedback belongs to the branch that observes it and
withholds accounting certification, not a token check after successful return.

Observers carry neutral facts only; the TUI projects them on its UI thread.
They do not change public executors, events, snapshots, run-log strings, worker
fencing, acquisition order, cancellation/drain policy or remote partial commits.
Remote facts come from the original importer result; contact state, skipped-host
reason, accounting certification and watermarks keep their canonical behavior.
`common::i18n::sync::notice_lines` is the shared pure notice projector; CLI
styling remains in the command adapter and TUI joins the same projected lines.

Parser feedback uses nested Tokio task-local scopes around the same driver
future. Outside a scope emission is a no-op; spawned tasks do not inherit it.
Collection does not add a parser API field, global buffer, locale, extra DB open,
store write, or wire field. OpenCode/ZCode keep their original `last_error` and
exit behavior while the private notice identifies the known SQLite-open failure.

Inventory facts are indexed into the original error list; multi-root merges
adjust indices. Root-not-directory, external IO and traversal context remain
distinct from arbitrary unknown details. Discovery for coverage or ownership
alone emits no failure. Ownership-skip notes remain excluded. Inventory samples
retain the original cap of three and numeric omitted count; parse-issue samples
retain their separate cap of eight. Do not compare `last_error` strings to decide
whether a known inventory notice replaces its human presentation.

Human progress captures the startup language before spawning its reporter. On
failure, drain the reporter before privately rendering typed failure facts.
`SyncEvent::Failed.error`, stored errors and structured file logs retain canonical
strings. Keep original validation order, lock/transaction boundaries, recovery
choices and rebuild safeguards. Typed refusal facts are also available to the
CLI final-error and console-log adapters without a sync-to-commands dependency.

Summary rendering uses the closed-table contract below. Faults
(malformed/oversized) and informational skipped/accounting/absent state remain
distinct; absence uses the existing typed flag. Diagnostics follow the bottom
border, with unchanged numeric cells, sample caps and privacy rules.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Feedback enabled versus disabled | Same imports, cursors, accounting and retained history |
| Known refusal, en/zh, logging off/error | Localized human progress/final/log text; canonical machine/file errors |
| OpenCode/ZCode SQLite open fails | Localized known context; original stats and success exit preserved |
| Nested/concurrent/dropped collector | Independent facts; previous scope restored |
| Token cancelled after completed decision | No invented cancellation notice |
| `--json-events` / `--emit-shards` | Original serialization; no human text on machine stdout |

### 5. Good/Base/Bad Cases

- Good: an existing DB-open error emits a neutral hint and returns the same stats.
- Base: direct public parser/engine calls work without any feedback consumer.
- Bad: translating persisted `last_error`, parsing it to recognize a known error,
  or changing `SyncEvent` solely to carry presentation text.

### 6. Tests Required

- `optional_feedback_preserves_imports_cursors_accounting_and_kept_history`
  compares exact positive-import snapshots, excluding only named audit wall times.
- `nested_collectors_and_concurrent_tasks_are_isolated_and_restored` and
  `dropped_or_failed_collection_restores_scope_and_direct_emit_is_noop` cover scope
  lifecycle, no inheritance and error/cancellation cleanup.
- `bilingual_lossy_refusal_translates_all_human_sinks_and_keeps_canonical_wire_error`
  exercises real temporary history and all three human failure sinks.
- `bilingual_sqlite_open_failure_keeps_success_exit_and_canonical_stats_and_shards`
  covers both producers and protected canonical output.
- `consumed_inventory_summary_has_typed_provenance_cap_and_unknown_details` and
  `paired_inventory_diagnostics_keep_cap_counts_and_additional_unknown_detail`
  check consumption-only feedback, original summaries, cap/omitted counts and
  retained arbitrary details. `bilingual_inventory_root_fault_is_localized_without_private_path_or_wire_changes`
  exercises the actual regular-file root and canonical machine records.
- Existing accounting/rebuild, recovery input/stream matrix, JSON/shard, progress
  interleaving, terminal cleanup, Unicode table and bounded sample tests remain required.

### 7. Wrong vs Correct

Wrong: use `stats.last_error.contains("打开失败")` to choose an English sentence.
Correct: emit `SqliteOpenFailed { source }` at that existing producer, keep stats
unchanged, and let the human adapter choose its language.

## Scenario: Parser Stats And Monitor-Only Platforms

### 1. Scope / Trigger

- Trigger: changes to `SourceKind`, parser `SourceSyncStats`, `source-status`,
  `sync` summaries, `Dashboard::sync_command_center`, or TUI source/sync panels.
- Source parser changes are cross-layer: parser output flows through sync driver
  status, SQLite-derived query payloads, CLI summaries, docs, and TUI rendering.
- Platform monitoring is not parsing. A platform can be detected and shown as
  monitor-only without adding a stable `SourceKind` or importing token rows.
- Usage import is passive-only. Source descriptors do not carry hook/plugin
  activation or integration capabilities, and `init` never installs them.

### 2. Signatures

- Parser runtime stats: `SourceSyncStats { files_processed, changed_files,
  skipped_files, events_emitted, stored_events }`.
- Query/TUI payload: `SyncSourcePayload { files_processed, changed_files,
  skipped_files, stored_events, malformed_lines, oversized_lines,
  skipped_lines, accounting_anomaly_lines, ... }`. Counters only; parse-issue
  samples never enter interactive dashboard JSON.
- Store status rows persist existing source status columns. Do not add a schema
  migration for derived skipped counts unless a consumer needs historical
  skipped totals independent of the latest source sync status.
- Schema v15 adds `source_cursor.last_part_rowid` and
  `(source, source_path_hash)` indexes on `usage_turn` and `usage_tool_call`.
  OpenCode owns the part cursor; file-backed sources continue using `FileCursor`.
- Schema v22 adds `source_cursor.last_skipped_at` and
  `source_cursor.last_skipped_ids_json`. ZCode owns the skip watermark;
  file-backed sources and OpenCode do not read or write these columns. Do not
  reuse `last_processed_ids_json` or `last_total_json` for skip diagnostics.
- Stable passive parser ids include `kimi_code` for
  `~/.kimi-code/sessions/**/wire.jsonl`, `pi` for `~/.pi/agent/sessions` (or
  comma-separated `PI_AGENT_DIR`), `omp` for `~/.omp/agent/sessions`, and
  `cindy` for official Cindy profile `pi-agent-home/sessions`.
  Overlapping canonical paths belong to `pi`, then `omp`. Grok Build uses `grok`
  for direct sidecars under `~/.grok/sessions/*/*/` or `GROK_HOME/sessions`.
- Registered passive parsers are Codex, Claude, OpenCode, Antigravity CLI/IDE/App, Kimi
  Code, Pi, Oh My Pi, Cindy, Grok Build, ZCode, and DeepSeek Harness.
- Monitor descriptors live outside parser promotion and report detection status,
  candidate roots, and parser availability.

### 3. Contracts

- `skipped_files` means known source artifacts that were seen but not reparsed
  because their fingerprint/cursor state did not require importing events.
- `files_processed` counts source artifacts considered by the parser for that
  run, not rows committed to `usage_event`.
- `changed_files` counts artifacts that produced new or refreshed parser work.
- Public `write_ms` retains its existing elapsed-time boundary. Ordinary shards
  start the timer after host-prefix preparation and behavior deduplication,
  and stop after commit. Antigravity product `write_ms` covers apply plus
  marker writes; shared group reset, BEGIN, and commit are outside those
  per-product timers. Private profiling reports complete transaction time
  separately. `parse_ms` is a residual elapsed value, not parser CPU time;
  `scanned_bytes` is reader-specific logical input accounting, not disk I/O.
- Claude logical dedupe is scoped to the first directory below
  `~/.claude/projects`. If any file in a project changes, replay every current
  JSONL in that project, but do not replay other projects or reset missing
  historical paths. Projects parse independently; outputs from one bounded
  parallel batch may share one atomic `SyncShard` commit.
- Codex remains file-cursor incremental: unchanged files are metadata-only and
  append work reads only bytes after the stored offset.
- Kimi Code imports only explicit `type=usage.record` plus
  `usageScope=turn` rows. It preserves the raw model id and maps non-cached
  input, cache read, cache creation, and output as separate channels.
- Pi, Oh My Pi, and Cindy share one parse implementation and register three sources.
  `pi` lists `PI_AGENT_DIR` or `~/.pi/agent/sessions`. `omp` lists
  `~/.omp/agent/sessions` and skips a candidate when its canonical path
  overlaps a Pi root (equal / ancestor / descendant). Pi wins; unconflicted
  `.omp` files remain. `cindy` lists official
  `{config_dir}/Cindy/pi-agent-home/sessions` and
  `{config_dir}/CindyGlobal/pi-agent-home/sessions`, unless
  `LLMUSAGE_CINDY_SESSION_DIRS` replaces those roots. It does not read
  `PI_AGENT_DIR`, omits `sessions/shared`, and skips paths owned by `pi` or
  `omp`. Skip notes stay on the listing for diagnostics and
  must not set `SourceSyncStats.last_error`, so the missing-file sweep still
  runs. All three sources use the ordinary append/reparse `FileCursor` state
  machine. Assistant usage keeps the upstream total authoritative and
  reasoning diagnostic-only. `event_key` is `{source}:{hash}`.
- Grok Build discovery uses exactly two `read_dir` levels for
  `sessions/<workspace>/<session>` and only joins the whitelisted direct
  sidecars `updates.jsonl`, `signals.json`, `summary.json`, `events.jsonl`, and
  `usage.json`; it never uses recursive `WalkDir` discovery. Any sidecar
  change reparses the complete session and resets one shared session path hash.
  A tracked missing sidecar preserves prior events and lets the ordinary
  source-file sweep plus lossy-rebuild guard own recovery until it returns.
  A validated 1.0.45 ledger emits one event per owned numbered turn. Completed
  updates must uniquely reconcile when both files exist. Partial or ambiguous
  snapshots retain previous events and cursors. Legacy sessions without a
  ledger read completed usage or the older total-only approximation. A ledger requires an unsigned integer turn count equal to the number of entries, including zero. An empty ledger cannot displace stored context usage.
- OpenCode database replacement detection uses persisted message anchors
  `(last_time_created, last_processed_ids)`. Preserve all cursors when every
  anchor exists; if any anchor disappeared, reset message and part cursors.
  File size, mtime, head signatures, and Windows creation time are not database
  generation identities.
- OpenCode tool parts use a persisted `last_part_rowid`. Read pages only inside
  `(last_part_rowid, MAX(rowid)]`, advance after the closed range completes,
  and leave the cursor unchanged on cancellation/failure. A missing `part`
  table degrades to no tool rows.
- Writer reset paths must be set-oriented where cardinality amplifies work:
  behavior deletes use a temporary path-key table, and reset bucket pricing is
  recomputed with one source-range event scan joined to a temporary bucket-key
  table. Never issue one source-range event scan per touched bucket.
- An event reset with one distinct path keeps the original SQL plan and
  statement preparation. Repeated entries of that path do not enable adaptive
  selection. Skip selection counts and unused path-index statements.
  A reset with multiple distinct paths counts host/source candidates once
  per batch. Each path probe uses the existing covering source/path index and stops at
  the remaining host/source row count. Force the path index only when that
  probe finds fewer candidates; otherwise use the default SQL plan. Subtract
  actual deleted rows after each path. A zero host count skips the probe but
  retains the aggregate/delete protocol. All selection work stays in the
  fenced transaction and inside WRITE; no durable index or cache is added.
- `stored_events` is the committed event count after store dedupe and reset
  behavior; it can be lower than parser-emitted raw events.
- Sync request validation has one owner: `ValidatedSyncRequest`. CLI, Web, and
  public `JobRegistry::try_start` must return `unknown_source`,
  `invalid_recent_days`, or `invalid_parallelism` before creating work.
- Sync execution has one application owner: `src/sync/engine.rs` selects
  parsers and owns rebuild/repair, remote import/sweep, status persistence,
  and `SyncSummary` assembly. `src/sync/default.rs` owns
  `DefaultSyncExecutor` and `JobRegistry::default()` composition.
- `commands::sync` owns transport-only behavior: CLI bootstrap/lease timing,
  Ctrl-C, human/NDJSON rendering, summary formatting, emit-shards, and public
  compatibility delegates. The historical `CommandSyncExecutor` name is a
  re-export of `sync::DefaultSyncExecutor`; it must not regain an impl body.
- Web, TUI, and other non-command consumers construct `JobRegistry::default()`
  or inject a `SyncExecutor` from `crate::sync`; they never depend on
  `crate::commands::sync`.
- Per ADR 0019 and #112, `SharedPolicy::resolve` applies ordinary sync defaults
  before the command chooses a recovery prompt. Each explicit field overrides
  its shared value once. With `sync.recent_days = 7` and `sync.parallelism = 2`,
  `llmusage sync --parallelism 1` still imports seven days. Explicit rebuild
  inherits no time window. Its existing replay and loss checks still apply.
  Reporting filters never override import options.
- A `recent_days` run uses one UTC cutoff. File-backed sources must filter by
  normalized event time when metadata cannot safely exclude a file. OpenCode
  must apply the cutoff in its SQLite page queries. Bounded runs may reuse an
  existing full-history cursor as a lower bound, but must not advance that
  cursor or execute whole-file resets; a later full sync must still recover
  window-excluded history.
- Monitor-only platforms must surface as diagnostics/status entries with token
  quality labels, not as parser-backed usage, until sanitized fixtures and token
  semantics exist.
- A persisted source descriptor without a parser must surface as
  `historical_only`, never `passive_ready` or `passive_no_data`. Historical
  events remain queryable and dashboard filters remain valid, but sync writes
  no new events.
- Antigravity CLI (`antigravity`), IDE (`antigravity_ide`) and App
  (`antigravity_app`) share a read-only decoder under the Gemini base.
  Read regular `conversations/*.db` in the `antigravity-cli`,
  `antigravity-ide` and `antigravity` directories. Resolve cross-root identities
  before applying filters. CLI uses enum 17. Enum 1 requires the regular
  App or IDE root. The monitor still reports inaccessible roots and .pb-only
  desktop directories as restricted inputs. Enum 22 in the regular App root
  attributes to `antigravity_app`; a copied `1` in CLI, enum `22` outside the
  App root, and App-root missing/unspecified metadata have unresolved ownership.
  Local diagnostics resolve safe basenames for unresolved native DBs from the
  regular product roots without adding them to tracked `source_file` membership.
  For established CLI/IDE sources, absent or unspecified native metadata
  retains root fallback. A recognized empty database contributes zero tokens and
  no attribution diagnostic. For each database supplying a committed request
  whose product depends solely on its directory, record one accounting anomaly
  with reason `product_metadata_absent_root_attribution`, database path hash,
  and offset 0. Apply native mirror resolution, source selection and the time
  window first. The human usage view explains the attribution once per product.
  Verbose and source-status show a representative basename when available.
  Native Antigravity samples retain one example per kind and reason within
  the eight-sample cap. The class counters include every occurrence.
  App requires native evidence. Mixed product metadata
  remains a conflict. See [ADR 0017](../../../../docs/adr/0017-antigravity-native-accounting.md#three-product-replay).
- Native generation usage can aggregate all `retry_infos`: prefer usable
  attempt records and deduplicate generation/step mirrors. Do not sum the
  aggregate with attempts or merge unrelated requests by token amounts/time.
  Only typed generation/step timestamps are request time; file mtime and
  ChatStartMetadata context-window bytes are never time fallbacks.
- Antigravity replays one group per product. Read SQLite in read-only
  transactions, observe DB and WAL changes, and stage complete group output
  before a fenced commit. Missing/unreadable/malformed members or cancellation
  preserve prior group events and cursors. Cross-product ownership changes
  require an unbounded run selecting all three products, committed together.
  Bounded imports never reset historical groups or advance full cursors.
- Antigravity checks tracked-input coverage after family discovery and
  bounded fingerprinting. If every selected product is blocked, return before
  opening usage tables or decoding observations. Discovery and fingerprint
  costs remain; do not claim zero I/O. Partial blocking retains cross-root
  decoding and native ownership/identity resolution. A failure limited to an
  unselected historical product is not sufficient to block selected products.
  An inaccessible root with unknown contents may contain any product and
  blocks the family conservatively.
- `source_files::list_matching_files` retains initial root metadata errors
  in `SourceFileListing.errors`. Only `NotFound` produces an empty successful
  listing; other errors and non-directory roots remain failures. A successful
  post-discovery metadata probe cannot erase a discovery-time failure. New
  root-error summaries do not include the private root path.
- A tracked local path absent from discovery is not necessarily missing.
  Distinguish physical absence, existing input outside current discovery, and
  metadata/access failure. Existing legacy JSON and changed-root paths retain
  their history. Do not probe remote paths on the local filesystem. Failed
  coverage checks may persist source diagnostics with counts and observation
  time, but do not advance usage cursors or successful source-file observations.
  `--allow-lossy-rebuild` does not waive discovery or access failures.
- Antigravity explicit rebuild skips the engine's pre-reset. One writer
  transaction replaces selected host/source attributed parser rows, cursors
  and accounting markers. Empty/NULL-path hook rows remain queryable and
  counted, with a retained-history warning. Missing-file loss requires
  `--allow-lossy-rebuild`; unreadable input never becomes an accepted empty
  snapshot. Empty recognized usage tables form an empty session; a database
  with neither `gen_metadata` nor `steps` fails. Steps
  alone remain usable when `gen_metadata` is absent.
- ZCode reads `~/.zcode/cli/db/db.sqlite` `model_usage` completed rows with a
  `completed_at` high-water cursor. Unfinished `error`/`cancelled` rows are
  counted as `skipped` against both that completed watermark and a separate
  skip watermark (`last_skipped_at` + `last_skipped_ids`). A row is reported
  only when it is new relative to both watermarks. A full uncancelled run
  advances the skip watermark to this batch's newest unfinished
  `completed_at` and the ids at that timestamp. A bounded run may reuse both
  cursors as lower bounds but must not advance either. Cancellation must not
  persist the skip watermark, including after a completed page save. Missing
  completed anchors reset both watermarks. Unfinished rows are never imported
  as `UsageEvent`.
- DeepSeek Harness discovers `$DSH_HOME` (default `~/.dsh`) `sessions/` at any
  depth for files named exactly `session.jsonl` or `session.jsonl.zstd`.
  Compression is dispatched by zstd frame magic. An unbounded fingerprint
  change replays the session family; a bounded run must not reset or advance
  cursors.
- `sync --rebuild --source <source>` must reject a persisted source without a
  registered passive parser even when `--allow-lossy-rebuild` is present. It
  must never delete historical-only events that no parser can reconstruct.
- Sync emits `BootstrapStarted` before lock acquisition for immediate feedback,
  then emits `LockWaiting` / `LockAcquired`; migration and pricing progress run
  only after acquisition on the fenced Store. Existing migration events keep
  their names and meaning; embedded pricing upgrades add
  `pricing_upgrade_started`, `pricing_upgrade_progress`,
  `pricing_bucket_reconcile_started`, and `pricing_upgrade_finished` before
  parser source events.
- Safe legacy accounting repair adds
  `token_accounting_repair_started` before targeted resets and
  `token_accounting_repair_finished` only after writer, marker, and source
  status success. These are additive lifecycle events shared by human stderr,
  NDJSON, TUI, and Web jobs; failure/cancellation remains terminal through the
  existing events.
- After the local parser driver, `llmusage sync` serially imports each
  `transport='ssh'` host through `RemoteImporter` and `commit_shard` on the
  same fenced Store. One host failure records `last_error`, emits
  `RemoteHostSkipped`, and continues. Process exit stays success when local
  sync succeeded. `remote sync [--host <label>]` uses the same importer and
  does not run the local driver.
- Remote shard Header (`SHARD_PROTOCOL_VERSION` 2) carries
  `source_accounting_versions` for every source in that stream. `sync
  --emit-shards` lists the registry parsers selected for the run. The
  decoder owns wire/structure version. The importer validates token
  accounting after Header and before the first related shard commit. Same
  wire protocol does not mean the same token semantics. Old protocol
  streams fail with an explicit mismatch; do not guess accounting from
  `llmusage_version` or schema version. Schema version stays diagnostic.
- Missing or unequal per-source accounting versions refuse before the first
  related shard commit. Do not change existing events or watermarks for that
  host/source. The error names the source and the upgrade action. A shard
  whose source is absent from the Header is refused before that commit.
- Persist certified remote history in the existing `meta` table as
  `token_accounting_version.<host_id>.<source>`. Do not add a schema and do
  not use the local global marker as remote truth. `source-status` for a
  remote host uses that host/source evidence. No evidence stays `unknown`,
  not local-marker `current`.
- If a remote source already has rows and the historical marker is unknown
  or incompatible, refuse a current-version incremental mix-in. Tell the
  caller a full restore is required (not implemented here). Keep old rows
  and watermarks. Do not auto-backfill historical markers.
- Establish a host/source marker only when the source was empty (Pi rows
  that the first remote Omp shard will reset count as empty), the request
  has no `since`, the trailer succeeds, and that source has no parse error
  (`ParseIssues::total()` and `last_error`). Matching existing markers may
  increment. Mid-stream failure does not advance marker or watermark.
- Additive sync events `remote_host_started`, `remote_host_finished`, and
  `remote_host_skipped` are public `--json-events` / job tags. Dashboard job
  UI must tolerate unknown event tags.
- Missing sweep runs only for hosts in this run's in-memory `contacted` set,
  plus local always. Do not compare `host.last_contacted_at` to wall clock.
  `stats.last_error.is_some()` still skips the sweep for that source.
- `source-status` is read-only (`require_initialized()`). Host lifecycle is
  derived from persisted fields only: `never_contacted` when
  `last_contacted_at` is NULL, `unreachable` when `last_error` is non-empty,
  otherwise `idle`. `live` appears only in sync events, never in
  `source-status`. `source_sync_status` rows are keyed by `(host_id, source)`.
- Pricing started/progress events carry source/target catalog versions and
  processed/total event counts. Reconcile/finished events carry bucket counts;
  finished also carries deleted orphan count and elapsed milliseconds.
- Human stderr and `sync --json-events` consume one bootstrap-to-sync mapping.
  On a TTY the same live line shows processed/total and percentage, then
  bucket reconciliation. Completion closes the line. Redirection prints
  plain progress lines. JSON mode keeps stdout NDJSON-only and treats pricing variants as
  additive. No-op or pinned catalog bootstrap emits no pricing variants.
- Bootstrap callback delivery must not persist progress or alter migration,
  pricing activation, lock acquisition, failure, or cancellation semantics.
- `Dashboard::sync_command_center` headline and reason describe one ordinary
  sync signal. Busy lock wins, then the newest usage-import `run_log` row with
  `status == "failed"`, then an empty-status state, then ready. Lossy rebuild
  risk is retained only as structured `safety` facts and never selects the
  ordinary-sync warning tone or headline. Recovered `aborted` usage-import
  rows do not select the failed headline after a later successful
  usage-import run. Live job overlay may replace keys for a running, failed,
  cancelled, or completed foreground job; completed overlays use the ready/good
  keys until the refreshed payload is rendered.
- Command-center `last_run` and `safety.recent_failures` read the last N
  usage-import commands (`sync`, `sync --rebuild`, `hook-run`). They must not
  use a mixed `serve`/other-command window. `safety.recent_failures` counts
  `status == "failed"` rows in that window. `RunRecord::counts_as_failure`
  remains the doctor/health predicate, includes aborted recovery, and excludes
  user-cancelled (`cancelled`) runs. The store owns one stale-recovery entry
  point for all three usage-import commands; CLI and JobRegistry must use it.
- Human progress rendering lives in `src/commands/sync_progress.rs` behind one
  event entry and one copy source (`human_progress_line`). TTY stderr renders
  indicatif bars (OpenCode is a spinner because its `files_scanned` counts
  rows, not files; Codex/Claude use determinate bars whose length and position
  both count files planned for replay in the current run). File-backed parser
  workers increment one relaxed atomic counter per completed file; the async
  parser side samples at no more than 5 Hz, emits a boundary snapshot before
  commit, and refreshes committed record counts after commit. A full TTY bar
  shows the commit phase until `SourceFinished`; non-TTY or any non-empty
  `LLMUSAGE_PROGRESS` falls back to plain lines and must never emit ANSI
  escapes. Progress stays on stderr, the `Sync finished` summary table stays
  on stdout, and renderer
  teardown is owned by a command-level RAII guard so early `?` returns,
  failures, and Ctrl-C cancellation all leave a clean terminal. CLI Ctrl-C
  cancels through `run_once_with_cancel`'s token; a ctrl-c task that clones
  the event sender must be aborted and awaited before the reporter channel is
  relied on to close.
- The interactive TUI is a synchronous renderer running inside the process
  Tokio runtime. It must submit sync work through the in-process `JobRegistry`;
  it must never create a nested runtime or call `block_on` from the render
  thread. A second sync action requests cancellation instead of spawning a
  second job. TUI exit cancels an active job and waits only for a documented,
  bounded interval before restoring the terminal.
- The default human `Sync finished` block (`SummaryDetail::Usage`, rendered by
  the pure `format_sync_report`) is a last-7-days window read after the worker
  lock is released: `sync_summary::load_window_usage` builds a `ReportFilter`
  with local timezone, `unified_report::apply_daily_default`, and the sync's
  `--source`, calls `reports::load_daily_reports_by_source`, and pivots into
  `WindowUsage { since, until, days }` (newest day first, sources by cost
  desc). Its raw `TOTAL` must equal `llmusage daily --json` totals at that moment;
  never build it from `inserted_usage`, which double-counts replayed files.
  Columns: Date / Source / Input / Output / Cache Create / Cache Read / Total
  Tokens / Cost (USD); date only on a day's first row, a `Subtotal` / `小计` row only for
  days with 2+ sources, `├┼┤` between days and before `TOTAL`, `*` for rows with
  `notes.unpriced`. Empty window → `No usage in the last 7 days.` and no table.
  A query failure must not fail sync: warn (`commands.sync.04`), print
  `Usage summary unavailable` on stderr, and keep the digest and diagnostics.
  The dim digest line reports this run (files, seen, written, bytes,
  parse/write); absent-only sources share one `Not detected:` line. Narrow
  terminals hide both cache columns with a note before shortening source names.
  Keep the three Antigravity products distinguishable even in plain text.
  All five token columns sum original integers before rendering lowercase
  decimal `k/m/b` to at most two decimal places, with rollover into the next
  unit. Source names reuse the report palette, subtotals use the terminal
  foreground, and the weekly total uses bold default foreground below a rule.
  Piped stdout, `NO_COLOR`, or `LLMUSAGE_NO_COLOR` gives plain text.
  `SourceSyncStats.inserted_usage` stays an additive `#[serde(default)]`
  wire field accumulated by the writer for rows
  `INSERT OR IGNORE` actually inserted (`--emit-shards` leaves it zero).
- Human repair hints print the command bare (no backticks, no trailing
  punctuation) so a copied line runs as-is.
- Startup stderr is folded by `StartupDigest` in `sync_progress.rs` for both
  renderers: `BootstrapStarted`/`LockWaiting`/`MigrationStarted` are live TTY
  status only, `MigrationFinished` lines collapse into one
  `✓ Database schema upgraded to vN (k migrations, Xms)` line flushed at the next
  non-migration event or teardown, and `LockAcquired` stays permanent only when
  `wait_ms >= 1000` (the engine emits `LockWaiting` on every run, so it is not a
  contention signal). Permanent success phase lines carry a `✓` mark; warning
  copy already starts with "Warning:"/"警告：" and gets no extra mark.
- `sync --verbose` (`SummaryDetail::Pipeline`, conflicts with `--json-events`)
  keeps the previous pipeline table: a closed ten-column table (files/changed/skipped/
  seen/committed/stored plus human-readable bytes and parse/write durations)
  rendered by the pure `format_summary_lines_with_basenames` (tests may call
  `format_summary_lines`, which is the same formatter with an empty path map);
  coloring is stdout-TTY-only and applied after Unicode display-width computation.
  Borders frame the header, aligned data rows, and an aggregated `TOTAL` row;
  diagnostic lines (`↳`, parse issues, samples, warnings, and errors) appear
  strictly after the bottom border, never between table data rows. These notices
  are grouped by source in table order, omitting private paths, path hashes,
  and duplicate tracing text. Protected or blocked sources show `COMMITTED = 0`,
  retained `STORED`, `CHANGED = 0`, `BYTES = 0`, and `WRITE = 0`; `FILES` shows
  the discovered file count from read-only coverage. `SourceFinished` closes
  live stderr progress without emitting a second permanent success sentence;
  failures and cancellation remain diagnostic lines. Narrow rendering may
  truncate only the display label, never numeric cells. `SyncEvent`/`SourceSyncStats`
  wire shapes are unaffected by display changes.
- Interactive recovery prompting: when stdin, stdout, and stderr are all
  terminals, without `--json-events`, `--rebuild` or any effective window, and read-only
  coverage detects recoverable loss for `antigravity` or `antigravity_ide`, the user
  may interactively accept loss (`r`) or keep history (`k` or empty input/Enter).
  Accepted products are rebuilt in the same worker lock and process via lossy
  unbounded staged snapshot without pre-reset. Non-interactive runs, windowed runs,
  redirected streams (stdout or stderr redirected, or stdin pipe), and non-Antigravity
  legacy sources never prompt and never read stdin.

### 4. Validation & Error Matrix

- Missing sanitized fixture -> keep platform monitor-only and document the gap.
- Unknown token semantics -> keep token quality as unsupported/unknown and do
  not compute costs.
- Second unchanged sync -> `skipped_files > 0`, `changed_files == 0`, and
  imported usage remains available.
- Source rewrite or fingerprint change -> artifact leaves skipped state and the
  focused regression must show refreshed parser/store visibility.
- OpenCode growth with all message anchors present -> keep message and part
  high-waters; database replacement with a missing anchor -> reset both.
- OpenCode `part` table absent -> message sync succeeds and part cursor does not
  advance.
- Existing JSON without `skipped_files` -> serde default must load as `0`.
- Omitted source -> `SyncSourceSelection::All`; an unknown source string ->
  `unknown_source` before a job id or sync worker is created.
- `recent_days` outside `1..=3650` -> `invalid_recent_days`; parser parallelism
  outside `1..=32` -> `invalid_parallelism`. Do not clamp either value.
- A bounded run succeeds -> mark `recent_completed_at` and emit
  `RecentReady` only after every requested parser stage and status write
  completes; cancellation/failure emits neither completion signal.
- A command compatibility entry is called -> delegate to the matching
  `sync::engine` public function with the same arguments and output; do not
  duplicate validation, locking, parser selection, or run-log state.
- Remote Header missing or unequal `source_accounting_versions` -> refuse
  before the first related shard commit; keep that host/source events and
  watermark; name the source and the upgrade action.
- Remote source has rows and historical host/source marker is unknown or
  not current -> refuse current-version incremental mix-in; require a full
  restore (not implemented); keep old rows and watermarks.
- Remote `source-status` with no host/source marker -> `unknown`, never
  local-marker `current`.
- Antigravity read-only coverage derives discovered, missing, and out-of-scope
  counts purely from filesystem metadata without decoding usage or writing
  cursors/inventory/marker; it ignores stale stored diagnostics.
- Antigravity selected products all blocked by coverage -> zero usage decoder
  calls and no committed/replayed usage; preserve events, buckets, inventory,
  cursors, and accounting markers. Record actual preflight elapsed time;
  set `FILES` to discovered file count, and leave `changed_files`, `bytes_scanned`,
  and `write_ms` at 0.
- Stream capabilities: stdin, stdout, or stderr redirected, stdin pipe, or
  `--json-events` -> never prompts, never reads stdin.
- Windowed ordinary sync discovers Antigravity gap -> does not prompt or rebuild;
  post-table notice advises clearing shared `sync.recent_days` and running
  `llmusage sync` without `--recent-days`
  (interactive) or explicit rebuild without `--recent-days` (non-interactive).
  Interactive wording follows the three terminal streams, not whether a prompt
  callback is installed. Neither window source may install a callback, and an
  injected callback must not be called or flip the notice.
- Existing tracked input absent from current discovery -> explain the coverage
  gap without claiming physical deletion; preserve the affected history.
- Antigravity root discovery/access failure -> preserve all Antigravity groups,
  including when only the other product was selected. Explicit lossy rebuild
  must not turn access failure into an empty successful snapshot.

### 5. Good/Base/Bad Cases

- Good: a new monitor descriptor lists candidate roots and parser availability
  while leaving `SourceKind` unchanged.
- Good: one changed Claude file replays only its project, then a bounded group
  of parsed projects shares one writer transaction.
- Base: Codex/Claude/OpenCode parser stats include processed, changed, skipped,
  emitted, and stored counts in CLI JSON/human output and TUI payloads.
- Base: an omitted source selects all registered parsers through the validated
  request; no transport adapter interprets `None` independently.
- Good: `JobRegistry::default()` composes `DefaultSyncExecutor` inside
  `src/sync/`, while CLI/Web/TUI remain replaceable adapters.
- Good: a recent event appended to an old JSONL file is imported by a bounded
  run, while the old event remains recoverable by a later full sync.
- Bad: treating a growing OpenCode DB as replaced because its mtime/length
  changed, or refreshing pricing with one `usage_event WHERE source = ?` scan
  per bucket.
- Bad: converting an unknown source to `None`, advancing the full-history
  cursor during a bounded run, or emitting `RecentReady` after only one parser
  when the request selected all sources.
- Bad: implementing `SyncExecutor` or `Default for JobRegistry` in
  `commands`, or making Web/TUI import `CommandSyncExecutor`.
- Bad: adding a Gemini/Cursor/etc. parser ID only because a root directory was
  detected, without token fixtures and cursor/fingerprint tests.
- Bad: importing a remote shard because `shard_protocol` matches while the
  Header omits or disagrees on that source's token-accounting version.
- Bad: printing remote `accounting=current` from the local global marker
  when that host/source has no certified evidence.
- Good: all selected Antigravity groups fail coverage, so usage decoding is
  skipped while persisted history remains available.
- Bad: treating an existing tracked JSON file outside native DB discovery as
  physically deleted, or ignoring an inaccessible unselected product root.
- Good: interactive ordinary sync prompts for Antigravity loss, user enters 'r', rebuilding Antigravity in the same run while keeping skipped Codex.
- Bad: ordinary sync prompts when stdout or stderr is redirected, stdin is a pipe, or either an explicit or inherited time window is in effect.
- Bad: treating an installed prompt callback as an interactive terminal, so a windowed terminal prints the explicit lossy command, or a windowed non-terminal run with a callback prints the choice notice.

### 6. Tests Required

- Parser stats tests for changed and unchanged sync runs, including
  `skipped_files`.
- Backward-compatible serde/default tests when adding optional stats fields.
- Query/TUI payload tests when a stats field becomes visible in dashboard or
  terminal panels.
- Registry/monitor tests proving monitored platforms do not accidentally become
  parser-backed sources.
- Descriptor/status tests proving CLI and IDE have distinct passive parser
  capabilities, filters and coverage; CLI readiness never implies IDE readiness.
- Behavior-level rebuild coverage proving explicit Antigravity repair replaces
  attributed parser history atomically and retains unattributed hook facts,
  including failed reads, rollback and reopened retained-history warnings.
- Report and dashboard projection coverage proving historical Antigravity rows
  remain aggregated and selectable.
- Kimi, Pi, Oh My Pi, and Grok fixture tests covering normalized fields, raw/future model ids,
  malformed/non-usage rows, second-sync idempotency, append, rewrite/truncate,
  deleted history/rebuild protection, missing roots, and status projections.
  Pi/Oh My Pi listing tests cover disjoint roots and the three overlap shapes.
- Sync-summary unit/subprocess tests covering the `TOTAL` row, absent and empty
  sources, ANSI-free redirected output, stderr/stdout separation, removed
  completion sentences, and narrow/wide column budgets.
- Test both the command guard (`windowed_terminal_notice_does_not_read_stdin`)
  and engine guard (`inherited_window_keeps_both_legacy_products_without_prompting`).
  See [token accounting](token-accounting-contracts.md) for the history assertions.
- Interactive recovery tests assert that only confirmed Antigravity CLI/IDE products rebuild, direct enter keeps all, rebuild failure rolls back events and marker together, other legacy sources (e.g. Codex) are not prompted, windowed sync never prompts, and redirected streams or stdin pipes do not read stdin. Windowed notice tests cover both sentences: three terminals say to clear `sync.recent_days` and run `llmusage sync` without `--recent-days`. A redirected stream gives `llmusage sync --rebuild --source <source> --allow-lossy-rebuild` without `--recent-days`. An injected callback must neither be called nor change that wording.
- Claude multi-project tests proving unchanged projects remain skipped while
  cross-file streaming/sidechain dedupe inside the changed project is stable.
- Codex append tests asserting only the changed file and appended byte range are
  scanned.
- OpenCode growth/replacement and part high-water tests covering hot zero-row,
  one-row append, closed upper bounds, and idempotent replacement replay.
  OpenCode source DB open is read-only with a non-zero busy timeout; malformed
  tool-part JSON increments `parse_issues.malformed_lines`; OpenCode/ZCode
  SQLite cursors commit in the same `commit_shard` transaction as their events.
- Table-driven CLI, Web, and public `JobRegistry::try_start` tests asserting
  the same validation codes and no job creation for invalid input.
- Architecture tests scan `sync`/`remote -> commands`, every non-command
  layer's dependency on `commands::sync`, and sync-owned trait/type impls
  placed in `commands`; each policy has a negative fixture.
- Remote accounting tests drive the shipped importer, protocol
  encode/decode, and `source-status`. Missing/mismatched Header versions
  refuse before the first related shard commit. Local current plus remote
  unknown/old fixtures print accurate labels. Existing remote rows without
  a trusted marker refuse current-version incremental mix-in. Empty source
  plus no `since` plus success may establish a host/source marker that
  survives Store reopen; mid-failure does not. Matching-version replay,
  cross-host isolation, OMP/Pi migration, and missing-trailer watermark
  rules stay green. No live SSH. No history restore.
- Recent-window regressions asserting event-time filtering, an old file with a
  recent append, no bounded cursor/reset writes, later full-history recovery,
  OpenCode SQL lower-bound pruning, and `RecentReady` ordering.
- Migration/query-plan tests proving behavior reset indexes exist; writer tests
  proving shard-local behavior dedupe and shared-bucket pricing recovery.
- Writer performance comparisons restore the same immutable seed before every
  measured run. Build the seed with the original algorithm. Keep fixture
  generation, input cloning, database copying, and checkpointing outside the
  timed operation; report writer open/finish separately from shard WRITE.
  Keep detailed stage collection test-only and disable it for acceptance A/B.
- Freeze fixtures, pair counts, alternating order, and acceptance metrics
  before measuring a candidate. Keep all samples and failed controls. A ratio
  of medians and a median of paired ratios are different statistics; do not
  change the acceptance metric after a failure. Profile a failed control
  separately before assigning a cause. Aggregate timing alone cannot assign
  a regression to a query, cache behavior, or background load.
- Compare all persistent tables and complete SQLite schema before accepting a
  writer candidate. Only cost columns allow a documented absolute tolerance;
  other values are exact. Include untouched source/host/status sentinels,
  duplicate replay, shared buckets, failure rollback, and cancellation.
  Path-index changes need a skewed multi-host control because source path
  hashes are shared across hosts and the existing path index omits host_id.
- Single-path reset tests assert no selectivity stage and only default-plan
  selections, including repeated entries of the same path. Review the lazy
  statement preparation to confirm unused path-index statements are skipped.
  Multi-path tests assert the adaptive route, path/default-plan decisions,
  and unchanged persistent state.
- Human and subprocess tests covering pricing phase text, ordered additive
  NDJSON variants, stdout purity, and structured log phase fields.
- A multi-thread `#[tokio::test]` covering the TUI sync action, duplicate-start
  cancellation, progress text projection, and bounded shutdown behavior.
- Command-center regressions covering recovered abort plus later successful
  sync with rebuild risk (ready/good headline, success last_run, preserved
  risk facts), usage-import last-run surviving serve-row noise, and failed
  last-run pairing the failed headline with `lastRunFailed` even when rebuild
  risk is also present.

### 7. Wrong vs Correct

#### Wrong

```rust
// Root detected, so add a SourceKind and let the dashboard show zero-cost rows.
SourceKind::Gemini
```

#### Correct

```rust
// Root detected, but no trusted token fixture yet: expose monitor-only status.
PlatformMonitorDescriptor {
    id: "gemini",
    parser_available: false,
    token_quality: TokenQuality::Unsupported,
    candidate_roots,
}
```

```rust
// Validate the persisted parser anchor; content metadata is not a DB generation.
if !opencode_cursor_anchor_exists(&connection, &cursor)? {
    cursor.last_time_created = 0;
    cursor.last_processed_ids.clear();
    cursor.last_part_rowid = 0;
}
```

```rust
// Wrong: unknown source silently becomes the all-sources sentinel.
let source = input.source.as_deref().and_then(SourceKind::parse_id);

// Correct: validate transport input once, then pass only typed selection.
let request = ValidatedSyncRequest::new(input)?;
let source = request.source_kind();
```

```rust
// Wrong: an adapter owns the application implementation.
impl crate::sync::SyncExecutor for CommandSyncExecutor { /* core flow */ }

// Correct: commands preserves only the old import path.
pub use crate::sync::DefaultSyncExecutor as CommandSyncExecutor;
```

## Scenario: Bounded Passive JSONL Records And Cooperative Cancellation

### 1. Scope / Trigger

- Trigger: any Codex, Claude, Kimi Code, Pi, or Grok JSONL read loop, parse issue
  projection, file cursor update, or blocking parser cancellation change.
- The shared reader owns byte bounds, JSON decoding, durable record boundaries,
  privacy-safe issues, and cancellation polling. Source parsers own only the
  decoded JSON-to-domain mapping.

### 2. Signatures

- `BoundedJsonlReader::new(reader, start_offset)` uses a 4 MiB maximum record
  size; tests may use `with_limit` for smaller boundaries.
- `read_json_records(source, path_hash, cancel, issues, callback)` passes
  `JsonlRecord { start_offset, end_offset, value }` to the source callback.
  `read_json_records_with_oversized` additionally exposes the bounded 4 MiB
  prefix so a parser can recover or reclassify an oversized record.
- Domain-owned `ParseIssues { malformed_lines, oversized_lines, skipped_lines,
  accounting_anomaly_lines, samples }` is embedded in `SourceSyncStats` and
  `SourceSyncStatus` with serde defaults for the two new counters. Parser
  modules may re-export it but storage must not depend on parser modules.
  `total()` is malformed + oversized (faults). `informational_total()` is
  skipped + accounting_anomaly. Record diagnostics make doctor warn only when
  `total() > 0`; a separate source failure also makes doctor warn.
- `ParseIssueSample` includes `reason` (serde default empty). `record`
  sanitizes reason to at most 64 characters in `[A-Za-z0-9_:-]`.
- `ParseIssueKind` is `malformed`, `oversized`, `skipped`, or
  `accounting_anomaly`. The four classes are mutually exclusive.
- Schema v17 persists the latest bounded diagnostic payload in
  `source_sync_status.parse_issues_json TEXT NOT NULL`.
- A crate-private persisted DTO flattens the existing `ParseIssues` fields and
  adds optional `source_issues`. Each source issue has a closed-set code, count,
  UTC observation time, and product-group scope. It contains no raw path,
  record body, or free-text error. Keep public diagnostic and sync-status
  struct literals compatible; no schema migration is required.

### 3. Contracts

- The reader searches for newlines through `BufRead::fill_buf`; it buffers at
  most 4 MiB of record content and discards the rest of an oversized record in
  bounded chunks through the next newline.
- `complete_offset` advances only after a newline record boundary. A
  syntactically complete JSON value at EOF may still produce an event for
  compatibility, but it cannot advance the durable cursor until its newline is
  observed. A truncated EOF value produces neither an event nor a malformed
  issue.
- Cancellation is checked before each buffered read/discard chunk and between
  files. Async parser loops must await every spawned blocking handle in the
  current batch before returning; a cancelled batch is drained and not
  committed.
- Malformed, oversized, skipped, and accounting-anomaly samples contain only
  source id, bounded path hash, byte offset, issue kind, and an optional
  closed-set reason. Raw JSON, prompts, assistant content, full paths,
  `error_message`, and raw row ids are forbidden in samples, human summaries,
  and logs. CLI sample lines print kind and reason when present. `@offset` is
  printed whenever `offset > 0` for JSONL, including samples with a reason.
  ZCode's existing offset stores a millisecond timestamp, so print
  `timestamp_ms=<offset>` instead. Do not change stored location values or label
  a timestamp as a byte offset. OpenCode's offset is a private database rowid;
  omit that value from human output. Optional
  basename may follow when a file cursor can resolve it. They never print
  `path_hash` or record text.
- At most eight samples are retained per source run. Counters continue with
  saturating arithmetic after the sample budget is exhausted. The human summary
  prints the combined diagnostic count and the omitted sample count. Each
  diagnostic class counts separately; one record can produce multiple accounting
  anomalies. These counters do not count distinct physical records.
- Codex classifies an oversized prefix from the first 8 KiB of payload/msg
  type: other types are silently skipped with zero parse issues (matching
  in-limit non-usage records); a complete `token_count` JSON prefix (trailing
  whitespace allowed) is recovered with no issue; a `token_count` prefix that
  cannot be parsed stays oversized. Peek-none (unclassified junk) stays
  oversized, not skipped.
- Pi, Oh My Pi, and Cindy classify an oversized prefix with
  `parsers::json_prefix`, which keeps only object members whose values end
  inside the 4 MiB prefix and never guesses a truncated value. A prefix proving
  a non-`message` type or a non-`assistant` role is silently skipped with zero
  parse issues (matching in-limit non-usage records). An assistant prefix holding a complete
  `message.usage` (Oh My Pi writes `usage` before the large `providerPayload`)
  is recovered through the normal ingest path with the record start offset, so
  its `event_key` equals the unbounded parse. Members cut by the limit are
  dropped; tool evidence survives only when `content` is complete. Anything
  else stays oversized. This recovery does not bump the token-accounting
  version (existing rows keep their meaning); lines already behind a cursor are
  backfilled with `llmusage sync --rebuild --source omp` (or `pi`/`cindy`).
- ZCode `error`/`cancelled` rows are skipped. The unfinished reason is
  `zcode_unfinished:{status}:{error_type}` where status is
  `error`/`cancelled`/`other` and `error_type` comes from
  `model_usage.error_type` when the column exists and matches
  `[A-Za-z0-9_-]`; otherwise `unknown`. Never read `error_message`. Cache
  overlap and `computed_total` mismatch are accounting anomalies; events
  still store.
- Antigravity discovery, fingerprint, missing tracked member, snapshot-change,
  database metadata access, and incomplete snapshot failures use source issues.
  Coverage codes are `tracked_member_missing` for a confirmed absent local
  path, `tracked_member_out_of_scope` for an existing path outside discovered
  input, and `tracked_member_unreadable` for metadata/access failure. Each
  code carries an affected-path count, UTC observation time, and product-group
  scope. `discovery_incomplete` also covers inaccessible or invalid roots.
  A metadata access error remains a blocker even with lossy rebuild consent.
  A non-record decoder failure (`metadata_unreadable`) emits
  `parsers.antigravity.02` with a closed `reason` (`metadata_sqlite_busy`,
  `metadata_sqlite_error`, `metadata_decode_error`), the full cause chain, and
  `path_hash`. It adds no malformed sample: source faults stay separate from
  record counts, and the persisted source issue stays free of text. SQLite
  busy/locked reads retry three times with 250/500/750 ms backoff first.
  A source failure must not create a fabricated malformed record. Actual row
  decode and timestamp errors retain their record-level diagnostics. Neither
  failure class may reset imported events or advance the file cursor. An output
  checksum mismatch or conflicting observations fails the complete product
  snapshot; conflicting observations also record an accounting anomaly. Missing
  all request identities uses a file+location fallback with an accounting
  anomaly; a missing response ID alone can use message/provider ID.
- Source issues persist through status updates, query diagnostics, and remote
  transport. All clean-success and accounting certification checks must examine
  source issues as well as record faults. A successful new source run clears
  prior source failures. A stored inventory state describes its completed
  observation; it must not be presented as a current filesystem existence check.
- Grok sidecars over the size cap stay oversized; bad sidecar JSON stays
  malformed. OpenCode records malformed tool-part JSON as `malformed_lines`
  and continues other parts; non-usage message rows stay silent.
- Sync human summary prints every non-zero class (`malformed=`, `oversized=`,
  `skipped=`, `accounting=`). Warning color is only for malformed/oversized.
- Interactive dashboard `SyncSourcePayload` carries the four counters and
  never parse-issue samples. Source cards and the TUI Usage wide table show
  non-zero counts from those fields, not by parsing human summary strings.

### 4. Validation & Error Matrix

- Record exceeds 4 MiB and reaches newline -> the wrapper path increments
  `oversized_lines`; a source-specific oversized callback may instead recover
  usage (`Accepted`), count `skipped_lines`, or count `malformed_lines`, then
  advance to that boundary and continue with the next record.
- Complete record is invalid JSON -> increment `malformed_lines`, skip it, and
  continue without failing the file.
- Complete non-usage JSONL rows that a parser ignores are not parse issues.
- ZCode unfinished rows that are new relative to both watermarks ->
  `skipped_lines` plus a reason sample. A later unchanged sync of the same
  unfinished rows -> `skipped_lines == 0`, no samples, and no new
  parse-issue info event. Token-channel inconsistency with a stored event ->
  `accounting_anomaly_lines`.
- EOF contains invalid/incomplete JSON -> keep the prior durable offset and do
  not count malformed until a record boundary exists.
- Cancellation during ordinary read or oversized discard -> stop without a
  cursor for the interrupted file; drain every blocking worker before terminal
  cancellation.
- Persisted issue JSON is invalid -> diagnostics/status loading fails as a
  SQLite conversion error instead of silently inventing clean counters.
- Old `parse_issues_json` without `skipped_lines` / `accounting_anomaly_lines`
  deserializes those counters as `0`. Old samples without `reason`
  deserialize `reason` as `""`.
- Old diagnostic JSON without `source_issues` loads an empty source-failure list.
  Every typed read/write path in the current binary preserves the optional
  field. A source-only failure has zero record faults but still blocks clean
  repair certification.
- Doctor `parse.issues` is `ok` when every source `total() == 0`, even if
  skipped or accounting-anomaly counts are non-zero.
- Antigravity conversation DB open failure, `sqlite_master` probe failure, or
  `gen_metadata` prepare failure other than a missing table -> a source issue,
  no fabricated malformed record, no `reset_path_hashes`, no success cursor,
  prior `usage_event` rows kept.
- Antigravity missing `gen_metadata` table -> read `steps` when present. Only
  a complete successful product snapshot may reset its group. Empty recognized
  usage tables are valid; a DB missing both tables or containing a malformed
  usage table preserves history.
- Antigravity row decode, wire-type, timestamp, and output-checksum faults
  remain malformed record diagnostics with stable reasons. Attach private typed
  row context before propagating decode errors; do not classify by matching
  free-text error messages. Product-attribution and SQL access failures remain
  source issues. Both classes block the affected product-group commit and keep
  events, buckets, cursors, inventory, and accounting markers unchanged.
  Attribute each row fault to the native product carried by typed row context.
  Affected historical owners retain separate source blockers; the row-fault
  count belongs to the native product only.

### 5. Good/Base/Bad Cases

- Good: a 10 MiB line yields one oversized issue while the in-memory record
  buffer stays at or below 4 MiB, then the following valid line is parsed.
- Base: valid newline-delimited records advance `complete_offset` and emit the
  same source events as before.
- Good: a valid EOF record is visible immediately but is retried from the prior
  durable boundary; event keys/store dedupe keep the retry idempotent.
- Good: a missing tracked Antigravity member records a source issue with count
  and observation time, persists it across restart, and preserves prior usage.
- Bad: converting a source-access error into a malformed sample or treating
  zero record faults as sufficient evidence for clean accounting certification.
- Bad: `BufRead::read_line`, `lines()`, or a source-local `serde_json::from_str`
  loop in a passive JSONL parser.
- Bad: dropping `JoinHandle`s when cancellation is observed; blocking tasks
  continue consuming CPU/I/O after the job reports cancelled.

### 6. Tests Required

- Shared Codex/Claude/Kimi/Pi/Grok contract harness: 10 MiB oversized line,
  malformed line with secret content, UTF-8 record, EOF tail, identical issue
  counters, safe samples, and durable offset. The 10 MiB junk-line prefix
  (`x` bytes) remains oversized, not skipped.
- Reader unit tests: maximum buffered bytes, discard continuation, malformed
  privacy, mid-discard cancellation, start offsets, EOF stability, and
  oversized-prefix reclassification (`Skipped` / recovered / oversized).
- Codex tests: 10 MiB non-`token_count` -> skipped + later rows parse;
  complete `token_count` prefix padded with whitespace -> event and zero
  issues; unusable `token_count` prefix -> oversized + later rows parse.
- Per-source partial-tail/append tests plus `tests/sync/sources/` for
  rewrite, retry, idempotency, and stored totals.
- Antigravity row/source classification fixtures cover generation/step/trajectory
  protobuf, invalid usage wire types, timestamp nanos, missing timestamps, output
  checksum mismatch, and SQL prepare failure. Start from positive history; verify
  all persisted usage/cursor/inventory state is preserved, clean certification
  does not occur, diagnostics survive restart, and repaired input clears them.
  Include a copied database whose native product differs from its historical
  owner, with a source-limited sync, to verify row attribution and protection.
- Antigravity preflight tests count actual decoder invocations for CLI-only,
  IDE-only, and both-selected all-blocked runs. Compare persisted events,
  buckets, inventory timestamps, cursors, and markers before and after the
  failure. Verify diagnostics survive restart and restored input recovers.
  Cover existing JSON, changed roots, metadata permission errors, non-directory
  roots, incomplete discovery, and an inaccessible unselected root. Retain
  partial blocking, copied product ownership, stronger unselected identity,
  WAL-only changes, bounded/cancelled runs, hook history, and explicit rebuild
  with and without lossy consent.
- Sync-summary, doctor, and source-status tests covering four-class counters,
  warning color only for faults, CLI samples without `path_hash`/record text
  or `@0`, JSONL reason and `@offset` together, ZCode `timestamp_ms=`,
  OpenCode rowid suppression, 13 diagnostics / 8 samples / 5 omitted, and
  doctor skipping skipped-only sources while warning on source failures.
- ZCode skip-watermark tests covering first-sighting reasons, a second
  unchanged sync with `skipped_lines == 0`, a newer unfinished row reported
  once, `--recent-days` not advancing the skip watermark, cancel after the
  first page save not persisting the skip watermark, and rebuild resetting
  both watermarks.
- Query/dashboard/TUI tests covering `SyncSourcePayload` four counters, no
  samples in interactive JSON, source-card counts, and Usage Issues column.
- JobRegistry test: status remains `cancelling` and `finished_at` stays absent
  until a blocking worker confirms drain.
- Migration/status tests: v17 default payload and `ParseIssues` round trip,
  including missing new fields deserializing as zero. Source-only diagnostics
  survive all status updates and remote transport; a successful new run clears
  old source issues. Remote source failures block repair certification.
- Antigravity: unreadable rewrite after a successful import keeps event count
  and the previous cursor fingerprint; missing `gen_metadata` retains steps
  support; prepare error on an existing table does not reset the group.

### 7. Wrong vs Correct

#### Wrong

```rust
let mut line = String::new();
while reader.read_line(&mut line)? != 0 {
    let Ok(value) = serde_json::from_str(&line) else { continue };
    parse_source_value(value)?;
}
```

#### Correct

```rust
reader.read_json_records(source, path_hash, cancel, &mut issues, |record| {
    parse_source_value(record.value)
})?;
```
