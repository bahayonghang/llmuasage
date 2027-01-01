# Dashboard Performance Contracts

## Scenario: Interactive time-range refresh

### 1. Scope / Trigger

- Apply this contract when changing `/api/dashboard`, dashboard range controls,
  secondary dashboard endpoints, Explorer query routing, or SQLite query
  cancellation.
- The interactive path is additive. Full dashboard and static snapshot/export
  payloads remain complete and backward compatible.
- The representative-data budgets are: click feedback p95 at most 100 ms,
  interactive API p95 at most 400 ms after one warm-up, and interactive JSON at
  most 128 KiB.

### 2. Signatures

```text
GET /api/dashboard?scope=interactive&range=<today|rolling24h|1d|7d|30d|all>&window=<day|week|month|all>&as_of=<RFC3339>
Dashboard::interactive_snapshot(&QueryFilter, window: &str)
    -> Result<DashboardInteractiveSnapshot>
load_via_dashboard(state, section, query) -> Future<Result<T>>
DashboardQuerySupervisor::supervise(query_id, section, blocking_task)
    -> hard-deadline response + background JoinHandle settlement
GET /api/diagnostics
    -> DiagnosticsPayload fields + dashboard_query_inflight + timed_out_tasks
       + orphaned_tasks + orphan_duration_ms
TUI PanelRequest(panel, filter, time_window, generation, refreshing)
    -> bounded PanelResult channel
TimeWindow::query_filter(&QueryFilter)
    -> QueryFilter with inclusive local-calendar since/until dates
```

`QueryFilter` fields shared by bucket and fact queries are `source`, `model`,
`project_hash`, `since`, `until`, `timezone`, and `host_id`.

### 3. Contracts

- The interactive response contains exactly one selected `trends` series plus
  `overview`, `models`, `sources`, `hosts`, `projects`, `costs`,
  `sync_command_center`, `diagnostics`, and `health`.
- Loopback interactive also returns `resolved_range: {since, until, rolling, as_of}` and
  `source_summary: [{source, last_event_at, local_evidence}]`. The dates are
  nullable. History includes remote imports and zero-token events. Local
  evidence is `installed` for a recognized launcher, `detected` for a known
  data root, or null. A row requires history or local evidence. The full,
  core, public and static payloads omit this machine-specific summary.
- Live Web and native request generations pin `as_of`, including secondary queries,
  record pages, and drilldowns. The true `rolling24h` range requires this instant
  and selects events in `[as_of - 24h, as_of)`. Calendar drilldowns intersect the
  pinned interval. Explicit refresh advances it. `today`, `7d`, `30d` and inclusive
  custom dates use the report timezone. Legacy `day`, `1d` and `24h` keep
  yesterday plus today. Date-only Rust callers retain the original `QueryFilter`.
- Use the query connection’s bound statistics window when compiling event, bucket,
  turn or tool predicates. Partial 30-minute buckets use underlying event instants.
  The live short-range series uses offset-qualified local hours, the 7-/30-day
  series uses local dates, and longer series use at most 120 calendar periods.
- The source summary is shared across filters with a 30-second single-flight
  cache. A terminal sync invalidates it and fences an in-flight fill.
  Current-filter badges use `sources[].event_count`. The last successful usage
  import includes `sync`, `sync --rebuild` and historical `hook-run` rows.
- `hosts` is an additive per-host breakdown (`host_id`, `label`,
  `total_tokens`, `last_event_at`, `event_count`). It does not replace
  `sources`. Full and core snapshots include the same field.
- `sync_command_center` source rows may include four parse-issue counters
  (`malformed_lines`, `oversized_lines`, `skipped_lines`,
  `accounting_anomaly_lines`) with serde defaults. Parse-issue samples stay
  out of interactive dashboard JSON.
- Interactive `health` is a summary with `cursor_count`; it must not serialize
  the full cursor array. Full and core contracts keep their existing shapes.
- A range click updates selected/loading state before its first `await`, aborts
  the previous generation, and accepts results only when both generation and
  stable filters still match.
- Local statistics load the usage projection and sections belonging to the
  active page. Local Overview loads its event-level statistics summary, then its trend (at most 120 periods on the web and 180 on Windows) and the Top 5 sources and models plus their remainders. The local clients use the canonical session key and sum unclassified and excess Token counts independently per event. Certified v3 native Antigravity reasoning is a separate known component. Other reasoning remains diagnostic. On an empty time selection the summary may include the latest event matching the non-date filters. Source evidence and diagnostics belong to runtime status.
  Records loads logs and the applicable calendar. Source options use the selected
  bucket projection without computing the most recent event for each source.
  Sessions loads its range summary, up to 120 recent active reporting dates,
  project/model distributions (Top 10, remainder and unknown), Top Sessions and
  weekly activity. Whole-range and daily distinct counts use the report session
  identity independently. Behavior, Explorer and runtime status have their own
  destinations. Old fragments resolve to the page containing their panel.
- Web Overview and Records on both clients share `Dashboard::record_distribution` in
  `src/query/statistics.rs`. In one read snapshot, scan matching `usage_event`
  rows once for the trend, rankings and optional split series. The all-time
  scale may also probe the first and last timestamps. Stream seven columns:
  reporting period, model, source, input, output, stored total tokens and
  nullable priced cost. SQLite must not sort or group the event rows.
- `Dashboard::statistics_trend` in `src/query/trend.rs` shares that reducer and
  adds a granularity: automatic, hour, day, week or month. Clients never infer
  the scale. The result names the unit it used and each manual choice with its
  limit. `record_distribution`, `/api/statistics/distribution` and their
  serialized form do not change for callers that do not pass a granularity.

  | Inclusive reporting days | Automatic | Manual choices |
  | --- | --- | --- |
  | 1–2, and every rolling 24 hours | hour | hour, day |
  | 3–7 | day | hour, day |
  | 8–180 | day | day, week, month |
  | 181–1096 | week | week, month |
  | longer, through 10 calendar years | month | month |
  | more than 10 calendar years | year, or groups of years past 120 | none |

  Measure an open end to the first or last record matching every filter. An
  unavailable request returns the automatic unit. With an open end and no
  matching record there is no unit and all four choices report `no_records`. A
  closed range keeps its unit when it is empty. Weeks start on the reporting
  Monday and cross New Year. Clip every period to the selected range. Seven
  hourly days can have 169 periods across a clock change, and no result exceeds
  180. Tokens, record counts, priced counts and Token ranks are identical at
  every granularity. Costs may differ by floating-point rounding only.
- Keep one accumulator per distinct `(period, model, source)` in a Rust
  `BTreeMap`, never a buffer of events. For G distinct triples the reducer
  retains O(G) entries plus the bytes of their keys, not a fixed Top 5 budget.
  Repeated events reuse an entry; in the worst case every event has a distinct
  key. Return periods in start-time order and rank by descending metric, then
  ascending name, with a single unnamed remainder after the Top 5.
- Preserve both cost rounding steps. Sum `cost_with_cache_usd` for `static`,
  `snapshot` and `source_reported` rows in scan order within each triple using
  SQLite-compatible compensated summation. Finish each group before adding its
  rounded cost to period, model, source and split totals in binary key order,
  again with compensation. Count priced zeroes; unpriced events contribute
  tokens and records but no cost. No priced values means null, not zero.
  Opposite infinities that produce an indeterminate group sum yield null for
  that group. No matches produce empty periods, rankings and series. Check
  integer additions within and across groups and propagate SQLite's
  `integer overflow` error rather than wrapping, saturating or returning partial
  totals.
- Recent activity has its own local HTTP/IPC cursor, with a default of 20 sessions
  and a server maximum of 100 per page. Order by the last scoped event instant
  descending, then the report session identity ascending. The read transaction
  binds its boundary to the effective filters and the persistent usage-event revision.
  Committed inserts, deletes and changes to stored event values advance this revision.
  Rolled-back writes and updates that preserve every stored value keep the cursor valid.
  Corrected UTC-instant ordering invalidates transient cursors issued with the older offset ordering, using the existing stale-cursor response.
  An automatic refresh revalidates the displayed or pending page. An expired
  boundary offers a fresh first page. This directory is live-only.
- Background sections, local retries, and interactive session sorting share
  two request slots. A superseded generation aborts its queued and active
  work. Late replies cannot overwrite current data or a newer manual sort.
- Local Overview bootstrap requests `scope=statistics` followed by `/api/statistics/distribution`. Native uses `statistics_summary` followed by `statistics_trend`. Changing the granularity repeats only the second read against the same revision. Runtime status uses `scope=interactive`. Both disable legacy fan-out. A failed core request
  issues no overview/trends/models endpoint fallback; full and legacy APIs remain available to
  explicit compatibility callers, and static snapshots still load their complete payload.
- Core loading renders before its first await, becomes slow after 2 seconds, and aborts at 6
  seconds. Retry creates a new generation/controller, so stale responses cannot replace it.
- After core paint, progress counts the actual planned sections. Each fulfilled
  or degraded section settles once and updates its own panel. A retry of a
  failed section does not increment the total. Public mode has zero private
  requests and completes after its aggregate core arrives.
- Explicit CSV export reuses the current filter's canonical statistics summary and daily
  trends if ready, requesting missing sections through the bounded loader. CSV explicitly requests the original ranking projection. Modern on-screen ranking requests priced-record coverage and excludes amounts lacking a pricing basis.
  In the local Web dashboard the browser downloads the CSV. In Windows each of the three statistics pages opens the native Save As dialog. Its CSV writer uses the on-demand export projection even when the visible ranking has been sorted or paged. Preserve one UTF-8 BOM, CRLF separators, formula neutralization and the legacy column order. Public CSV uses the public aggregates. Static export uses snapshot fields.
- Windows statistics navigation validates completed reads against the database identifier, usage-event revision, database-file identity and SQLite data version. The runtime reads schema, revision and worker lock on one retained read-only connection. Reopening that connection changes the validation token because SQLite data versions are connection-local. An active-page cache miss may run alongside validation. Re-read its result if the revision changes and discard it if navigation supersedes the read. Keep at most 32 successful projections for 10 seconds plus the displayed recent-session page. The key includes the command, resolved range/cutoff, filters and query options. Explicit refresh, automatic refresh and completed sync invalidate these reads. Cursor movement and raw-event expansion still contact Rust. A cached recent-session page can reappear only after validation of the matching scope and cursor.
- `Dashboard::recent_sessions` binds first and next cursors to the resolved
  selection, time zone, physical file, SQLite schema cookie, v25 database ID
  and usage-event revision. The open connection must still refer to the
  configured file, including after a directory junction changes. Compare the
  cookie within the same read snapshot as the revision. SQLite online restore
  increments the destination cookie even when restoring an equal-revision
  fork in place. Reject stale cursors and reopen a redirected reader before
  restarting. Do not compare `data_version` across connections or change
  durable source offsets to invalidate a page. See the
  `recent_sessions_reject_cursors_` cases in `tests/query/statistics.rs`.
- Live response caching keeps normalized request keys for 10 seconds, is
  capped at 32 entries, and aborts in-flight requests during invalidation.
- Server-side dashboard work remains on `spawn_blocking`, holds one of four
  query permits for the blocking task lifetime, and publishes an SQLite
  `InterruptHandle`. A timeout interrupts when possible and returns the
  structured timeout at the configured hard deadline; it does not await the
  blocking task in the request future. `DashboardQuerySupervisor` takes the
  `JoinHandle`, awaits it in a background Tokio task, and the blocking closure
  retains its permit until it actually exits.
- TUI panel reads follow the same cancellation boundary from its synchronous
  event loop: every request opens a fresh `Dashboard` inside `spawn_blocking`,
  holds one of five TUI-local permits, publishes an interrupt handle through a
  shared slot, and sends one typed result through a bounded channel. The UI
  thread never opens a dashboard connection or waits for a query.
- TUI result acceptance requires panel, generation, time window, and every
  stable `QueryFilter` field to match current state. A cold request keeps the
  payload empty so the loading frame is reachable; a forced refresh retains
  the current payload and marks it stale until the matching result arrives.
- TUI windows are `Today`, `7d`, `30d`, and `All`; bounded windows are inclusive
  local calendar days in `QueryFilter.timezone`, and `All` is the startup
  default. Windows govern Models, Daily, Hourly, Cost, Stats context
  pressure, and Behavior activity/tools/optimize/compare. Overview, the 365-day
  heatmap, sync center, zombie inventory, and Blocks keep their fixed semantics.
- Bounded all-source context pressure executes one `(source, event_at)` indexed
  range per registered source. The TUI may run those ranges concurrently, then
  reconstruct `avg_percent` by weighting each source average by
  `priced_events`; counts sum and `peak_percent` is the maximum source peak.
- Recent Blocks preserves the historical anchor chain. It reverse-probes each
  registered source through `idx_usage_event_source_event_at`, merges timestamps,
  and starts the normal block engine at the first event after the latest
  pre-cutoff adjacent gap at least as long as the block session. No qualifying
  gap falls back to the full scan. Project filters and `token_limit=max` also
  retain the full scan because their historical semantics cannot be truncated.
- Explorer uses `usage_bucket_30m` only for source/model/project groupings with
  attributed cost, calls, or total-token metrics and no session/tool/is-tool/
  token-type filters. Other shapes keep event, turn, or attribution strategies.
- Source totals use the half-hour buckets when their boundaries align with
  the reporting date. Each source's latest timestamp comes from the exact
  filtered event instants. Compare mixed UTC spellings chronologically and
  return the stored timestamp from the winning event.
- Debug timing fields are `query_id`, `section`, `semaphore_wait_ms`, `query_ms`,
  and `cancelled`; API serialization adds `endpoint`, `serialization_ms`, and
  `payload_bytes`. A timed-out blocking task emits `Dashboard query orphan
  settled` with the same `query_id` and `section`, plus `orphan_duration_ms`
  and a bounded join-outcome label after the task really ends.
- `/api/diagnostics` appends live `dashboard_query_inflight`,
  `timed_out_tasks`, `orphaned_tasks`, and nullable `orphan_duration_ms` fields
  after loading the existing diagnostics payload. These values never enter the
  30-second diagnostics cache, and dashboard archive payloads keep their
  existing shape.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Unknown or omitted `scope` | Use the existing full dashboard contract |
| `scope=core` | Use the existing core contract |
| `scope=interactive` | Return the lean selected-window contract |
| Current events sum to zero tokens | Count the events, highlight the source, and show zero intensity |
| Successful core has zero events | Show one explanation for the selected range and collapse successful empty home panels |
| Empty range with older history | Show the relevant last record when known. View all time clears the dates and retains other filters |
| A home panel is pending or fails in an empty range | Show its own loading state or retry action until it settles |
| Latest import failed after a successful import | Show the successful finish time and the failed attempt separately |
| Public aggregate or old snapshot omits source evidence | Use available source rows and show timing availability for that view |
| Unknown `range`/`window` | Normalize to `day` |
| Browser abort or newer generation | Do not publish the obsolete result |
| TUI switch/filter/window supersedes a request | Interrupt it and discard any late result that fails the full request match |
| TUI refresh with cached payload | Keep rendering cached data and expose refreshing status |
| TUI window changes on a governed panel | Invalidate governed payloads, increment generation, interrupt the old request, and reload with local-date bounds |
| TUI window changes on a fixed/lifetime panel | Update the visible window label without changing that panel's payload semantics |
| Recent Blocks finds no pre-cutoff gap | Fall back to the historical full scan and retain identical block rows |
| Recent Blocks uses project filtering or `token_limit=max` | Keep the full scan so fuzzy-project and historical-maximum semantics remain exact |
| Query timeout before/after handle publication | Interrupt when possible, transfer the JoinHandle to the supervisor, return the structured timeout at the hard deadline, and retain the permit until background settlement |
| Timed-out task ignores SQLite interrupt | Request still returns within timeout +100 ms; inflight/orphan metrics remain nonzero until the closure really exits |
| Supervisor task settles | Emit the matching query-ID settled event, decrement inflight/orphan counts, and record orphan duration without user dimensions |
| SQLite reports `OperationInterrupted` | Map to `LlmusageError::Cancelled`, not configuration failure |
| Semaphore closes | Return structured `ConfigInvalid` detail |
| Secondary section fails | Keep other sections usable and mark only that section degraded/stale |
| Explorer query is not bucket compatible | Route to the corresponding fact strategy without approximation |

### 5. Good/Base/Bad Cases

- Good: `scope=interactive&range=7d&window=week&source=codex` returns one
  weekly trend, no cursor rows, and filtered source/model/project totals.
- Base: a full `/api/dashboard` request still returns all historical trend
  windows and secondary sections for compatibility.
- Bad: a rapid `1d -> 7d -> 30d -> all` sequence lets a slower `1d` response
  overwrite the selected `all` state or leaves its SQLite statement running.
- Good: a timed-out non-cooperative closure returns at the hard deadline, keeps
  its permit while running, then produces a query-ID-matched settled event.
- Bad: `drop(task)` detaches an unobservable query, or `task.await` in the
  request future turns the configured timeout into an unbounded response.
- Good: switching from Stats to Blocks immediately paints the Blocks loading
  state; a late Stats result is discarded after its SQLite statement is
  interrupted.
- Good: switching `All -> 30d` reloads Models/Stats/Behavior with inclusive
  local-date bounds while Overview totals and the 365-day heatmap remain stable.
- Good: a recent Blocks scan re-anchors after a five-hour gap and returns the
  same rows as the full engine while scanning only post-gap events.
- Base: continuous history without a five-hour gap keeps the full Blocks scan.
- Bad: starting Blocks at `now - 3d - 5h`; a block anchor can chain across that
  timestamp and change every later block boundary.
- Bad: a TUI key handler calls a `Dashboard` query before returning to draw,
  making the existing loading branch unreachable.
- Bad: an Explorer request with `session_id` reads buckets and silently drops
  session semantics.

### 6. Tests Required

- When comparing the three-view statistics flow, record cold Windows process launch, input feedback, IPC response bytes and the first correct rendered content separately from Web HTTP measurements. Use the same source rows and report timezone on both versions. Compare the matching 7-day, 30-day and all-time ranges. Measure Today and rolling 24 hours independently of the legacy yesterday-plus-today preset.
- Rust contract tests assert interactive fields, one selected trend, no cursor
  array, and unchanged full/core behavior.
- Distribution tests in `src/query/tests/facade_performance.rs` check SQL
  statement counts, zero SQLite sorts and ordered totals with repeated long keys at the
  [#98 wide model cardinality](../../../../docs/reports/spec-97/98.md).
  `tests/query/statistics.rs` covers two-stage rounding and integer overflow.
  A zero sort count does not measure process memory or replace the paired
  performance measurements.
- Rust cancellation tests force both an interruptible SQLite statement and an
  interrupt-ignoring closure. They assert the hard response boundary, permit
  ownership through real completion, supervisor counters/duration, matching
  settled lifecycle, and the additive live diagnostics fields.
- TUI tests force a slow SQLite statement, assert bounded cancellation, reject
  stale generation/filter results, render cold loading states through
  `TestBackend`, and compare parallel Stats/Behavior payloads to serial reads.
- TUI window tests assert Today/7d/30d inclusive local dates, `All` default and
  cleared bounds, governed-panel invalidation, and fixed-panel result matching.
- Context-pressure tests compare bounded all-source output with weighted
  per-source output and assert `idx_usage_event_source_event_at` in the plan.
- Blocks tests compare bounded/full rows across a cutoff-crossing block and
  cover gap re-anchor, active detection, and no-gap fallback. Representative
  release evidence records three-sample medians plus probe/main scanned rows.
- Explorer equivalence tests compare bucket and event totals, rows, Other,
  series, filters, and timezone boundaries for supported shapes; routing tests
  assert fact-only shapes do not use buckets.
- Source breakdown tests assert source/model/project/date filters and exact
  `last_event_at` values.
- Node request-lifecycle tests assert normalized coalescing, AbortSignal
  propagation, in-flight invalidation, and the 32-entry cache bound.
- Run `node scripts/benchmark-dashboard-range.mjs --url <dashboard-url>
  --iterations 5 --output <task-evidence.json>` against representative data and
  assert every range meets the API and payload budgets.
- Run `just ci` before completion.

### 7. Wrong vs Correct

#### Wrong

```text
timeout -> interrupt -> drop(blocking JoinHandle) -> return
```

This preserves response latency but loses the completion boundary needed for
permit diagnostics and paired performance evidence. Awaiting the handle in the
request future is also wrong because non-cooperative work can exceed the public
deadline.

#### Correct

```text
timeout -> interrupt -> supervisor owns JoinHandle -> return
background await -> same query_id settled log -> permit/inflight released
```

The supervisor exposes only bounded lifecycle metrics; it never persists query
inputs or response data.

#### Wrong

```sql
SELECT source, MAX(event_at)
FROM usage_event
GROUP BY source;
```

This scans and groups the full event table even when only a few sources exist.

#### Correct

```sql
SELECT source, SUM(event_count)
FROM usage_bucket_30m
GROUP BY source;

SELECT MAX(event_at)
FROM usage_event
WHERE source = ?;
```

For recent Blocks, the correct cutoff is data-dependent:

```text
cutoff = now - 3 days
anchor = first event after latest adjacent-event gap >= session_length
scan = events where event_at >= anchor
fallback = full history when anchor is absent
```

## Scenario: Behavior exact reads under bounded deadlines

### 1. Scope / Trigger

- Apply this contract when changing Activity, Tools, Optimize, or Compare
  queries, their loopback HTTP handlers, Behavior deadlines, or indexes used by
  normalized behavior facts.
- Behavior output stays exact. Performance work must not approximate distinct
  turns/sessions, sibling attribution, costs, filters, findings, or model
  comparison fields.

### 2. Signatures

```text
GET /api/activity|tools|optimize|compare?range=<1d|7d|30d|all>&...
Dashboard::activity_breakdown(&QueryFilter) -> Result<ActivityPayload>
Dashboard::tool_breakdown(&QueryFilter) -> Result<ToolsPayload>
Dashboard::optimize(&QueryFilter) -> Result<OptimizePayload>
Dashboard::model_compare(&QueryFilter, model_a, model_b)
    -> Result<ModelComparePayload>
WEB_BEHAVIOR_API_TIMEOUT = 3 seconds
WEB_API_TIMEOUT = 5 seconds
schema v18 = Behavior range/attribution indexes
schema v19 = idx_usage_event_activity_cost(event_key, cost_with_cache_usd)
```

Schema v18 creates `usage_event(event_at)`, `usage_turn(started_at)`,
`usage_turn(session_id)`, `usage_tool_call(event_key)`,
`usage_tool_call(occurred_at)`, and `usage_tool_call(model, occurred_at)`, and
recreates `idx_usage_turn_event_key_expr` for already-versioned drifted
databases.

Schema v19 adds only `idx_usage_event_activity_cost` on
`usage_event(event_key, cost_with_cache_usd)`. The index covers the full
event-cost projection used by Activity.

### 3. Contracts

- Activity groups filtered turns by category in SQL. For full history, materialize
  event keys and costs once using the v19 covering index. For a selective
  filter, join only the parents of matching turns. Missing or NULL event costs
  contribute zero. Order the results by cost, tokens, turns, then category.
- The v19 Activity index is schema-only. It must not change filters, NULL and
  missing-event cost handling, floating-point accumulation order, cache,
  concurrency, frontend behavior, PERF-002 settlement, or the three-second
  deadline. A fixed synthetic `SyncRunWriter` benchmark must keep the indexed
  median at or below `1.10` times the no-index median.
- Tools selects the union of matching event rowids and parent rowids of
  matching tools. For unfiltered history, scan the events directly. Left join
  the filtered tools and divide each event's signed cost by the number of rows
  in its partition. A parent with no matching tools contributes one
  `(non-tool)` row with zero calls. Orphan tools contribute no row.
- Optimize probes support with `EXISTS`, counts read/edit calls without joining
  every event, joins only edit rows for savings, selects the top session before
  its cost lookup, and leaves the other detector thresholds unchanged.
- Compare aggregates both selected models in one bucket query, one turn query,
  one tool query, and one category query while preserving missing-model,
  low-sample, metric, category, and working-style payloads.
- The browser keeps Behavior concurrency at two and each section settles
  independently. The Behavior deadline is three seconds; the general API
  deadline remains five seconds. PERF-002 interrupts timed-out work, returns at
  the hard deadline, and transfers the JoinHandle to the background supervisor;
  the blocking closure keeps its query permit until it actually exits.
- On representative data, every `1d` three-sample median must be below one
  second and every `all` sample must finish below three seconds without timeout
  degradation.
- Before a real database first bootstraps to a newer index schema, create and
  retain a separate SQLite online backup. Verify it read-only with the old
  schema version, `PRAGMA integrity_check=ok`, matching aggregate row counts,
  and a recorded restore path. A migrated profiling copy is not that backup.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| No matching normalized facts | Existing explicit `no_data` payload |
| Valid low-sample comparison | `low_sample`, not degraded |
| Tool row has no matching event | Exclude it from attributed output |
| Event has no filtered tool sibling | Include it in `(non-tool)` under the event filter |
| Query exceeds three seconds | Section-local degraded payload; interrupt, return at the hard deadline, and supervise background settlement while retaining the permit |
| Another Behavior section fails | Other sections continue and settle independently |
| v17 lacks the historical expression index | v18 creates it with all final indexes |
| Schema v18 opens in a v19 binary | Apply only the Activity covering-index migration and advance to v19 |
| v19 sync benchmark ratio exceeds `1.10` | Block the migration release; do not enter D2 automatically |
| Pre-migration backup is missing or fails integrity | Do not bootstrap the real database |
| Older binary opens schema v19 | Reject as newer schema; restore the retained pre-v19 backup for rollback |

### 5. Good/Base/Bad Cases

- Good: `range=1d` uses bounded projections, returns exact normalized payloads,
  and has a sub-second three-sample median.
- Base: `range=all` performs exact sequential aggregation and completes below
  the three-second Behavior deadline.
- Good: a model/date filter includes a linked filtered tool even when the
  linked event does not match the event filter, while non-tool rows still obey
  that event filter.
- Good: a v18 database upgrades to v19 and Activity serializes byte-for-byte
  identically for missing events, NULL costs, zero edit turns, category ties,
  and source/model/project/date/no-data filters.
- Bad: raising or removing the old one-second timeout without changing the
  query shape.
- Bad: migrating the only v17 copy during profiling and then calling that v18
  database a rollback backup.
- Bad: losing unmatched turns in an inner join or accepting an indexed sync
  median more than 10% slower as part of v19.

### 6. Tests Required

- Migration tests start from a v17-shaped database with the expression index
  removed, then assert schema v18 and all seven indexes; fresh bootstrap must
  expose the same set. Keep this test isolated with `MIGRATIONS[..18]`.
- The v19 migration test upgrades a v18 schema and bootstraps a fresh schema;
  both must reach version 19, expose the exact two index columns in order, and
  show the full event-cost projection using the covering index.
- Activity and Tools compare complete serialized results against the test-only
  Rust reducers across empty, filtered, multi-tool, non-tool, and orphan cases.
  Include signed sibling shares and an event whose date or model differs from
  the filtered tool. For query changes, compare direct GETs on identical copies:
  warm each section once and record at least five samples per 1d, 7d and all.
  Record query time, permit wait, bytes and actual bundled-SQLite plans.
- Activity additionally compares serialized bytes before and after creating
  the v19 index across missing-event, nullable-cost, zero-edit, category-tie,
  source/model/project/date, and no-data cases.
- Optimize and Compare compare complete serialized results against legacy
  implementations for positive, negative, filtered, missing-model,
  low-sample, and normalized cases.
- Query-plan tests assert every v18 index is usable; trace tests assert selected
  Compare models share each query family.
- Web tests prove Behavior may complete after the former one-second deadline,
  while the general five-second deadline and supervised cancellation/permit
  contracts remain intact.
- Representative validation records three `1d` and three `all` samples for
  each section, a concurrency-two round, and a real browser DOM check with no
  loading or timeout text.
- Run the ignored acceptance benchmark explicitly with one test thread. It
  must alternate indexed/no-index order over fixed 4,000-event shards, compare
  seven-sample medians, and hard-fail above ratio `1.10`.
- Run `python scripts/ci-rust.py` and `just ci` before completion.

### 7. Wrong vs Correct

#### Wrong

```sql
SELECT ...
FROM usage_tool_call tc
JOIN usage_event e ON e.event_key = tc.event_key
GROUP BY ...;
```

This repeats random event lookups and builds several temporary group/distinct
B-trees across the full history; a larger deadline only hides that cost.

#### Correct

```text
bounded event rowids ∪ matching tool parent rowids (full history: scan events)
left join filtered tool calls -> count rows per parent, including a lone non-tool row
group allocated rows -> exact distinct counts, time bounds, sort, top 50
```

For Activity, preserve the left join and category aggregation order. Recheck
the complete payload, including floating-point costs, when changing the scan
or join plan. Optimize counts tool kinds first, joins edit rows for savings,
and selects the top session before looking up its cost.

## Scenario: Live dashboard read cache and HTTP transfer

### 1. Scope / Trigger

- Apply this contract when changing WebState dashboard reads, diagnostics freshness, sync-job terminal hooks, web SQLite lock waits, embedded asset responses, compression, or automatic refresh routing.
- This is a web-boundary optimization. Direct query-library calls, sync writers, static export, and API response fields keep their existing semantics.

### 2. Signatures

```text
Store::open_connection_with_busy_timeout(Duration) -> Result<Connection>
Dashboard::open_with_busy_timeout(&Store, Duration) -> Result<Dashboard>
Dashboard::core_snapshot_with_diagnostics(&QueryFilter, &DiagnosticsPayload)
Dashboard::interactive_snapshot_with_diagnostics(&QueryFilter, window, &DiagnosticsPayload)
JobRegistry::register_terminal_hook(Fn() + Send + Sync + 'static)
GET /assets/<path> with If-None-Match / Accept-Encoding
GET /api/dashboard?scope=interactive&since=<date>&until=<date>
```

### 3. Contracts

- `WebState` owns one 30-second diagnostics cache shared by `/api/diagnostics` and dashboard scopes that include operations. `Dashboard::diagnostics()` and `Dashboard::home_overview()` remain uncached cold reads.
- Cold cache fills are single-flight. Every invalidation advances a generation while holding the cache write lock; an older in-flight computation must neither return nor store its pre-invalidation payload and recomputes under the same single-flight guard.
- Web query supervisor counters are attached to `/api/diagnostics` after the
  cached filesystem payload is obtained, so cache hits never freeze live
  inflight/orphan state. Dashboard archive fields do not gain these Web-only
  counters.
- Completed, failed, and cancelled sync jobs invalidate diagnostics through a cheap `JobRegistry` terminal hook. `/api/diagnostics/forget` also invalidates. TTL expiry detects external file deletion that bypasses both paths.
- A completed foreground sync renders a good/ready overlay first, then the
  post-sync interactive reload, then clears the active snapshot. All three
  states must retain the current run's `finished_at`; the old warning headline
  or old run time must not flash back between those transitions.
- `sync_command_center.safety.risk_details[]` is an additive structured
  projection of source, missing-file count, and protected-event count. Old
  payloads without this array normalize to an empty list; rebuild protection is
  factual and neutral in the ordinary sync command center.
- Web/API `Dashboard` connections use a 1500 ms `busy_timeout`; default Store connections retain 30 seconds for sync writers and migrations.
- Automatic and post-sync refresh use the active page’s core scope, including explicit `since`/`until`, then refresh its secondary sections with concurrency 2. They never fall back to full scope in live mode.
- Embedded assets return `Cache-Control: no-cache` and a stable content ETag. Matching strong or weak `If-None-Match` returns `304` with an empty body. gzip/Brotli compression applies to eligible assets and JSON responses; JSON endpoints do not gain cache headers.
- The live index HTML is generated once per process because it depends only on compile-time/runtime registry metadata.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Diagnostics cache hit before 30s | Return a clone with zero filesystem stat calls |
| TTL expires | Run exactly one new cold stat pass |
| Sync terminates during a cold fill | Fence the old generation and recompute before publishing |
| External file disappears | Keep the cached value only until TTL expiry, then report missing |
| SQLite remains locked | Surface the lock error near 1500 ms and enter the existing timeout/degraded path |
| Matching asset ETag | Return `304`, ETag, `Cache-Control: no-cache`, and no body |
| `Accept-Encoding: gzip` or `br` | Compress eligible asset/API bodies and preserve decoded content |
| Custom `since`/`until` auto-refresh | Request interactive core plus independent secondary sections, never full scope |

### 5. Good/Base/Bad Cases

- Good: eight concurrent cold dashboard reads perform one diagnostics stat pass and share the payload.
- Good: a sync completes during that pass; the old generation is discarded and the waiter receives a post-sync recomputation.
- Base: `Dashboard::diagnostics()` called by a library consumer still performs a cold read on every call.
- Bad: an invalidation clears the entry, then an older cold task writes its stale payload back for another 30 seconds.
- Bad: a custom-date automatic refresh silently switches to full scope and recreates connection/DOM fan-out.

### 6. Tests Required

- Rust tests cover TTL hit/expiry, external deletion, terminal invalidation, generation fencing, single-flight concurrency, API/dashboard sharing, short busy timeout, ETag/304, compression, and stable root HTML.
- Contract tests keep full/core/interactive response shapes unchanged and retain per-section degraded behavior.
- Node tests cover semantic/panel fingerprints, context/formatter reuse, and section-local DOM writes.
- Run representative interactive benchmarks and `just ci` before completion.

### 7. Wrong vs Correct

#### Wrong

```text
invalidate() -> entry = None
old cold task finishes -> entry = stale payload
```

#### Correct

```text
invalidate() -> generation += 1; entry = None
old cold task sees generation mismatch -> discard and recompute
```

## Scenario: Cold home overview query

`Dashboard::home_overview` is a cold read contract, not a cacheable or
pre-warmed projection. The local seeded 10k-event test retains its strict
80 ms budget in both debug and release builds; CI-only tolerance must not be
used as completion evidence.

The loopback-only HTTP route has two additive response modes:

```text
GET /api/home_overview?<QueryFilter fields>
    -> HomeOverviewPayload (unchanged full response)
GET /api/home_overview?compact=true&<QueryFilter fields>
    -> { summary, by_platform }
Dashboard::home_overview_compact(&QueryFilter) -> HomeOverviewSnapshot
```

Only the existing truthy query values accepted by `parse_bool_query` (`1`,
`true`, `yes`, or `on`, case-insensitive) select compact mode. Omitted, false,
or unknown values retain the full response. Compact mode applies the same
source, host, model, project, inclusive date, and timezone filters as the full mode;
its two fields must preserve exact integer, key, and structural semantics from
the full response projection. Floating-point fields are equivalent when their
absolute delta is at most the shared test tolerance `EPSILON = 1e-9`; index
scan ordering may change only floating-point accumulation order within that
tolerance.
Compact mode executes the summary and by-platform SQL aggregates. Full mode
adds the daily series, run state and archive diagnostics. Static snapshots
use the compact query path. The route remains absent from the public read-only router in both
modes, and query failures retain the existing structured 500 response.

The query must preserve the exact event semantics for `QueryFilter` source,
model, project, date bounds, and fixed/local timezone conversion. Session
identity is `source` plus the first non-empty value of `session_id`,
`source_path_hash`, or `event_key`. A session may appear on multiple local
calendar days: it counts once in the summary and once per day/source in the
series. The stable by-platform map always contains `claude`, `codex`,
`antigravity`, and `opencode`, while unknown sources remain compatible in the
map and are omitted from the fixed series fields.

The sections share the event filter and session identity expression. The
summary counts distinct source-qualified sessions, local active dates and
sources. It sums requests, tokens, signed cost and cache-efficiency inputs.
By-platform SQL groups by source and counts distinct session identities inside
each group. Full mode also groups by local date and source for the series.
Keep the stable map entries for every registered source. Use the v20 covering
index for an unfiltered by-platform scan and allow selective predicates to
use their indexes. Capture the actual executed statements and their query
plans when comparing access paths.

Schema v20 adds exactly one compact-query index:

```sql
CREATE INDEX idx_usage_event_home_compact_cover
ON usage_event(
    event_at, source, model, project_hash,
    COALESCE(NULLIF(session_id, ''), NULLIF(source_path_hash, ''), event_key),
    input_tokens, cache_creation_tokens, cache_read_tokens, total_tokens,
    cost_with_cache_usd
);
```

The all-range and date-range compact projection must be covering under this
index. Do not add a second identity-first index or a table-order cost rescan:
the former duplicates about one index footprint without clearing the end-to-end
budget, while the latter violates the 400 ms representative-data budget solely
to recover byte-level floating-point accumulation order.

Archive diagnostics may aggregate `usage_bucket_30m` only for sources with
missing source files; when all files are live, the bucket scan is skipped.
This is a query-path optimization with no schema or migration change, and it
must retain protected-event counts and archive payload fields exactly.

Validation requires the focused 80 ms test to pass three consecutive times in
debug and release, exact cross-day/session/filter integer and structural
coverage, floating-point deltas within `EPSILON = 1e-9`, and a read-only or
online-backup profile for representative databases. No process cache, warm-up
query, delayed work, platform exception, or threshold relaxation is allowed.

| HTTP condition | Required result |
| --- | --- |
| `compact=true` with any stable `QueryFilter` fields | Exactly `summary` and `by_platform`; integer/key/structure exact and `f64` delta ≤ `1e-9` versus the full projection |
| `compact` omitted, false, or unknown | Existing full payload and byte/shape semantics |
| `compact=true` on the public read-only listener | 404; the loopback-only route is not mounted |
| SQLite/query failure in either mode | Existing structured `internal_error` response |

Tests must compare compact and full projections through both the query API and
the real loopback HTTP boundary, cover combined source/model/project/date/IANA
filters, assert the default full-only keys remain present, assert the compact
response has only two keys, verify the browser requests `compact=true`, and
verify schema v20 upgrades/fresh installs plus the covering plans.

## Scenario: Browser IANA timezone queries

### 1. Scope / Trigger

- Apply this contract when a Dashboard HTTP query, browser request builder, or
  date-grouped query changes timezone handling.
- This is additive to the existing UTC, local, and fixed-offset behavior.

### 2. Signatures

```text
GET /api/<dashboard-endpoint>?timezone=<IANA name|UTC|local|fixed offset>
ReportTimezone::Iana(chrono_tz::Tz)
buildFilterQuery(state, options) -> query string
```

### 3. Contracts

- HTTP parsing order is UTC/`Z`, `local`, fixed offset, IANA name, then the
  legacy `Local` fallback for an unknown or omitted value.
- Live browser requests add
  `Intl.DateTimeFormat().resolvedOptions().timeZone` unless `filters.timezone`
  already supplies a value. Static snapshots do not require a live timezone.
- IANA date bounds, labels, heatmaps, and daily groupings use the historical
  offset for each instant, including daylight-saving transitions.
- Resolve presets from today's date in the requested timezone. The existing
  `1d` spans yesterday through today. Compare inclusive start and exclusive
  end as UTC instants. Bound the stored timestamp with an indexed wall-time
  range and normalize records near either edge, including nonzero offsets
  and fractional seconds. The same boundaries apply to period drills.
- If local midnight falls inside a UTC half-hour bucket, use the indexed
  event timestamps for selection and local grouping. Preserve bucket identity
  where the public result counts buckets.
- `Local` first resolves the system IANA timezone through `iana_time_zone`
  and `chrono_tz`. When either resolution step fails, use the current fixed
  local offset. A successful IANA resolution uses the offset for the queried
  date; it must not reuse today's offset for every historical date.
- Heatmap zero-fill windows end at an explicit `QueryFilter.until`; only an
  unbounded request ends at the current local date. This keeps historical
  custom ranges aligned with their rendered calendar cells.
- Existing exports from `data/fetch.js` and existing UTC/local/fixed-offset SQL
  behavior remain unchanged.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Canonical IANA name | Use `ResolvedZone::Iana` with historical DST rules |
| Explicit browser timezone filter | Preserve it instead of auto-detecting |
| `UTC`, `Z`, `local`, or fixed offset | Preserve the existing parse path |
| Unknown or omitted HTTP value | Fall back to `Local` without a request error |
| System IANA timezone resolves | `Local` applies historical DST boundaries |
| System IANA resolution fails | `Local` uses the current fixed-offset fallback |
| Browser cannot resolve a timezone | Omit the automatic parameter |
| 329 ms after the starting midnight | Count the event on the selected day |
| 329 ms after the exclusive upper midnight | Exclude it from the preceding day |
| Kathmandu midnight at 18:15 UTC | Compact summary, core sources and daily heatmaps agree with the raw events |

### 5. Good/Base/Bad Cases

- Good: `timezone=America/New_York` groups winter and summer instants with the
  offsets active on those dates.
- Base: `timezone=UTC+8` produces the same date bounds as before.
- Bad: treating an IANA zone as one current fixed offset, or replacing an
  explicit timezone with the browser default.

### 6. Tests Required

- Rust parser tests cover Shanghai, New York, UTC/`Z`, local, fixed offset, and
  unknown-name fallback.
- At least one HTTP date-grouping endpoint proves a no-DST boundary and a DST
  boundary.
- Tests that expect UTC date labels or date filters must send `timezone=UTC`.
  Do not depend on the host's default zone for UTC fixtures. Keep explicit
  IANA coverage for both 23-hour and 25-hour SQL date ranges.
- Local-zone tests follow the actual system IANA resolution or the documented
  fixed-offset fallback. Do not change the process timezone during tests.
- Node request tests prove automatic IANA propagation and explicit override.
- Compare seconds, fractional seconds, `Z`, `+00:00` and nonzero offsets against UTC
  instants at both bounds. Exercise open bounds, browser/host dates on
  different days, and the New York DST transitions. Check SQLite range
  index selection for both half-hour buckets and Kathmandu event reads.
- Run `just ci` before completion.

### 7. Wrong vs Correct

#### Wrong

```text
IANA name -> current numeric offset -> all historical dates
```

#### Correct

```text
IANA name -> ReportTimezone::Iana -> ResolvedZone::Iana -> per-instant offset
```

## Scenario: Session analytics dashboard reads

### 1. Scope / Trigger

- Apply this contract when changing Top Sessions, the 7x24 hour grid, Logs
  session/detail filtering, analytics CSV export, or their browser loading
  lifecycle.

### 2. Signatures

```text
GET /api/statistics/sessions?<QueryFilter>
GET /api/sessions?sort=<tokens|duration|cost>&limit=<1..50>&include_pricing=<bool>&<QueryFilter>
GET /api/hour_of_week?<QueryFilter>
GET /api/logs?session=<id|canonical id|label>&event_key=<exact key>
Dashboard::top_sessions(&TopSessionsQuery) -> Vec<TopSessionRow>
Dashboard::hour_of_week(&QueryFilter) -> HourOfWeekPayload
```

### 3. Contracts

- Top Sessions applies the complete `QueryFilter`, clamps the limit to 50,
  sorts on the server, and uses canonical session id as the stable tiebreaker.
- Duration means active minutes: truncate each adjacent-event gap to whole minutes,
  then sum the values from 1 through 30. Duration ranking must compute every filtered candidate
  before truncation; a span-ranked `3 * limit` preselection is not exact.
- The modern duration ranking reads one filtered `usage_event` projection.
  SQLite sorts by Unicode-trimmed report identity and UTC nanosecond instant.
  The v24 identity can supply a row's key only when its trim is equivalent.
  Preserve scan order for equal instants, including different offset spellings.
  Rust consumes this stream once, sums whole-minute gaps, checks integer sums
  even outside the limit and accumulates priced costs in order with compensation.
  It retains the current session and at most 50 winners. Token/cost rankings
  group and limit in SQLite and read timestamps for selected identities in one
  bounded enrichment query.
- The legacy projection retains the `session_identity_sql` fallback chain,
  SQLite cost sums and its original duration projection. Its serialized rows
  must match the pre-v24 legacy oracle byte for byte.
- Schema v24 owns exactly one Top Sessions index:
  `idx_usage_event_top_sessions_cover(<canonical identity expression>,
  event_at, session_label, project_label, source, total_tokens, output_tokens,
  reasoning_output_tokens, cost_with_cache_usd, model, project_hash, host_id)`.
  A normalized parity test binds its first expression to
  `session_identity_sql("")`.
- Without date bounds, force the v24 index for legacy projections, token/cost
  rankings and any source, model, project or host filter. The unfiltered modern
  duration ranking alone scans the table once: the index lacks the original
  `session_id` and `pricing_status`. For equal report identities and instants,
  sort by the full v24 index key followed by rowid to preserve accumulation order.
  With a date boundary, leave the event-time index choice to the planner.
- `hour_of_week` returns a zero-filled 7x24 grid. Each source bucket is
  converted through `ResolvedZone` before folding, so DST fallback instants may
  contribute to the same local cell.
- Logs `session` accepts an exact source session id, an exact canonical session
  id, or a case-insensitive label substring. `event_key` selects zero-or-one
  record detail mode, includes raw JSON when available, and ignores cursor,
  page size, total counting, and the page-wide raw flag.
- Top Sessions and hour grid participate in the shared generation-guarded
  secondary lifecycle. Logs additionally fences responses by filter signature;
  reset clears loading state before the replacement request starts.
- `/api/sessions` exposes the complete semaphore-plus-query pipeline as the
  standard `Server-Timing: sessions-query;dur=<milliseconds>` response header.
  The default JSON shape remains compatible. Modern clients opt into priced-record coverage. The on-screen ranking, summaries and exact record filters use Unicode-trimmed report identities. CSV and the v24 expression index keep their original projection.
- CSV export uses the six visible summary metrics, localized labels, UTF-8 BOM,
  and prefixes cells matching `^[=+\\-@\\t\\r\\n]` with a single quote before
  standard CSV quoting.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Equal primary sort values | Canonical session id ascending decides order |
| Long idle spans outrank active span in rough order | Exact active-duration order still wins |
| Pre-v24 scan and v24 covering scan visit costs in different order | Complete serialized rows remain byte-identical |
| Unbounded source/host filter prefers an older non-covering index | Force the exact v24 covering index |
| Same-instant aliases arrive in rowid order instead of v24 order | `ranked_duration_preserves_cost_for_same_instant_aliases` returns 0.125, not 1.125 |
| `since` or `until` is present | Do not force the unbounded covering index; retain event-time planner freedom |
| v24 index creation fails after replacing a drifted same-name index | Transaction restores schema v23 and the previous index definition |
| DST fallback repeats a local hour | Both UTC buckets fold into the same local cell |
| Logs detail URL retains pagination parameters | Return at most one record and no next cursor/total |
| Global filters change while Logs is loading | Stale response is discarded and replacement load proceeds |
| Old snapshot omits new keys | New panels render an empty/degraded state without throwing |
| CSV cell starts with a formula trigger | Export it as inert text |

### 5. Good/Base/Bad Cases

- Good: a canonical Top Session row opens Logs and the server returns only that
  session while a rapid range change discards the older response.
- Base: token and cost rankings aggregate filtered events and return at most the
  requested limit with stable ordering.
- Bad: select `3 * limit` sessions by wall-clock span and then call that result
  the active-duration Top N, or issue an unguarded panel-specific fetch.

### 6. Tests Required

- Rust integration tests cover empty data, all filters, all three sorts and
  equal-value tiebreaks, limit clamping, an idle-span duration counterexample,
  canonical Top-to-Logs matching, detail-mode precedence, UTC/IANA folding,
  and a DST fallback repeated hour.
- Real TCP tests prove `/api/sessions` and `/api/hour_of_week` work on loopback
  and remain absent from the public router.
- Node tests cover generation/filter-signature stale rejection, sorting reload,
  old snapshots, the six localized CSV metrics, BOM, quoting, and formula
  injection protection.
- Trace `Dashboard::ranked_sessions` in
  `modern_duration_reads_one_filtered_event_projection_and_ranks_whole_minute_gaps`.
  Both ordinary IDs and a last group ending in U+3000 must use exactly one
  event projection. Check identity merges, nanoseconds, compensation and
  overflow in `tests/query/top_sessions.rs`. See
  [the #103 measurements and restore checks](../../../../docs/reports/spec-97/103.md).
- Tests also cover a single modern duration event projection, grouped and limited token/cost ranking, pre-v24 serialized oracle
  parity, bounded-heap/full-sort equivalence, v24 fresh/v23/drift/already-exists/
  rollback paths, and exact unbounded/bounded query plans.
- Accepting a Top Sessions index requires a representative size delta at most
  15% and a fixed alternating seven-round, 4,000-event `SyncRunWriter` median
  regression at most 10%.
- Representative warm timings use one warm-up plus five sequential samples and
  remain within 400 ms per interactive endpoint, 128 KiB per response, and
  30 ms per Logs page. Cold/first-touch stays `UNVERIFIED` without a real reboot
  protocol.
- Run `node scripts/benchmark-top-sessions.mjs` against a loopback server with
  explicit schema version, binary SHA-256, commit, and representative source,
  model, project-hash, and host-id arguments. The harness must emit exactly the
  24 range/filter/sort cases after one warm-up, retain five per-sample
  status/support/wall/query/payload records, and reject output keys that could
  expose the URL, response rows, or private filter values. Run its Node tests
  and `just ci` before archive.

### 7. Wrong vs Correct

#### Wrong

```text
ORDER BY wall_clock_span DESC LIMIT 3 * N -> calculate active minutes -> LIMIT N
```

#### Correct

```text
one filtered event projection -> canonical accumulator
-> exact metrics -> bounded stable Top K -> finish selected rows
```

Also wrong: force the all-range covering index on a bounded date query, accept
an index from plan evidence alone, or treat deleting a v24 index as a schema
rollback.

## Scenario: Composite dashboard SQLite snapshot version

### 1. Scope / Trigger

- Apply this contract when changing `Dashboard::snapshot`, `core_snapshot`,
  `interactive_snapshot`, their `*_with_diagnostics` variants, or the private
  `with_read_snapshot` boundary.
- Applicable tools: Claude Code, Codex, Grok Build, Kimi Code, OMP.

### 2. Signatures

```text
Dashboard::snapshot(&QueryFilter) -> Result<DashboardSnapshot>
Dashboard::core_snapshot(&QueryFilter) -> Result<DashboardCoreSnapshot>
Dashboard::core_snapshot_with_diagnostics(&QueryFilter, &DiagnosticsPayload)
Dashboard::interactive_snapshot(&QueryFilter, window)
    -> Result<DashboardInteractiveSnapshot>
Dashboard::interactive_snapshot_with_diagnostics(
    &QueryFilter, window, &DiagnosticsPayload)
private with_read_snapshot
```

### 3. Contracts

- Overview, grouping, and trends in one composite snapshot come from one SQLite
  read version. A concurrent commit between two database sections of that
  snapshot must not split versions.
- `with_read_snapshot` starts `BEGIN DEFERRED` only when `conn.is_autocommit()`
  is true. Nested snapshot entries reuse the open read transaction. Do not
  `BEGIN` in `Dashboard::open`. Do not nest `BEGIN`.
- The transaction wraps database metric reads only. Network quota and external
  file scans stay outside. `snapshot`, `core_snapshot`, and
  `interactive_snapshot` load diagnostics, including `Path::exists` file stats,
  before entering the metrics transaction. Independent `Dashboard::diagnostics`,
  `Dashboard::health`, and `/api/diagnostics` calls must not claim they share
  that snapshot version.
- Keep the single Dashboard connection. Do not open a second connection for the
  snapshot.
- On query error or SQLite interrupt, the read transaction ends. The next query
  on the same connection or request supervisor path must succeed.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Concurrent writer commits between overview and grouping/trends | Current snapshot overview, grouping, and trends stay on the old version; the next snapshot sees the new version |
| Nested `core_snapshot_with_diagnostics` inside `snapshot` | Reuse the outer read transaction; do not nest `BEGIN` |
| Query error or `OperationInterrupted` during a snapshot section | End the read transaction; the next query on that connection succeeds |
| Independent health/diagnostics endpoint | Autocommit cold read; do not claim the composite snapshot version |
| No concurrent writer | Composite snapshot fields match the previous result and still use one connection |

### 5. Good/Base/Bad Cases

- Good: a writer commits a new event at a test barrier between overview and
  grouping; the current snapshot totals stay aligned; the next snapshot includes
  the event.
- Base: two snapshots with no writer return the same overview, grouping, and
  trend totals on the original Dashboard connection.
- Bad: starting a long transaction in `Dashboard::open`, opening a second
  snapshot connection, wrapping file-scan diagnostics or network quota inside
  the metrics transaction, or using `sleep` to race the writer.

### 6. Tests Required

- Barrier tests drive shipped `Dashboard::snapshot`, `core_snapshot`, and
  `interactive_snapshot`. Another connection commits a new event between two
  database sections with no sleep. Overview, grouping, and trends stay on the
  old version; the next snapshot sees the new version.
- Query error and SQLite interrupt tests end the read transaction and prove a
  following query on the same Dashboard succeeds. Existing cancel/timeout
  regressions remain passing.
- With no concurrent writer, consecutive composite snapshots match and
  `Store::open_connection_count()` stays at one after `Dashboard::open`.

### 7. Wrong vs Correct

#### Wrong

```text
snapshot -> SELECT overview -> writer COMMIT -> SELECT grouping/trends
```

Later sections can observe a newer SQLite version than overview.

#### Correct

```text
diagnostics/file scans
BEGIN DEFERRED
SELECT overview -> writer COMMIT -> SELECT grouping/trends
ROLLBACK
```

All database metric sections observe the version established by the first
read. Diagnostics loaded before `BEGIN` remain outside that version.

## Query Vertical Module Ownership

### Scenario: Keep the Dashboard facade shallow and feature ownership canonical

- `query/mod.rs` owns module declarations, compatibility re-exports,
  `Dashboard` construction, and only genuinely cross-feature scalar/filter
  helpers. Its production section must remain at or below 1,200 lines.
- Overview/time-series, ranked breakdowns/context, activity, tools, optimize,
  model comparison, diagnostics/sync center, and snapshot composition each own
  their DTOs, SQL, feature-local helpers, and implementation methods in the
  correspondingly named module. Each extracted feature module must remain at or
  below 1,000 production lines.
- Public paths remain compatibility re-exports from `query/mod.rs`; a re-export
  never duplicates an implementation or creates a second DTO definition.
- Only `snapshot.rs` owns full/core/interactive composition and the private
  `with_read_snapshot` boundary. Feature modules may share the single
  `Dashboard` connection through the facade, but must not own another
  connection, clone the store into a query service, or depend on `commands`,
  `web`, or `tui`. Independent health/diagnostics endpoints do not share the
  composite snapshot read version.
- Cross-feature helpers stay at the narrowest common ancestor. Feature-local
  helpers must move with their owner instead of accumulating in `query/mod.rs`
  or a generic `common`/`service` module.
- Compatibility and cross-feature regression tests may remain in the logical
  `query::tests` module, but their source is partitioned by feature with
  `include!` so test leaf names and discovery remain stable.

Required checks:

- The architecture target rejects query-to-commands/web/tui dependencies,
  wrong DTO/method ownership, and duplicate canonical definitions with positive
  and negative fixtures.
- Before/after test leaf count and sorted-name hash are identical except for
  explicitly added architecture or measurement fixtures.
- A fixed dashboard fixture records full/core/interactive statement counts and
  normalized payload hashes before and after a mechanical move; both must be
  byte-identical. Structural moves do not authorize SQL or payload changes.
