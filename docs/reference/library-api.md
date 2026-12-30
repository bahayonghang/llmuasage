# Library API

The crate exposes a small adapter surface for local desktop integrations and tests. It is still local-first: adapters read or mutate the same local SQLite runtime that the CLI uses.

## Stability contract

The 2.0 major version declares public API changes since v1.2.0. See the
[2.0 migration guide](./migration-v2) before updating downstream crates.

Prefer the root façade for embedding:

```rust
use llmusage::{
    AppPaths, Dashboard, JobRegistry, QueryFilter, ReportTimezone, Result, SourceKind, Store,
    JobStartError, SyncOptions, SyncRequestErrorCode, ValidatedSyncRequest,
};
```

The compatible stable set is:

- Runtime/store: `AppPaths`, `Store`, `BootstrapOptions`, `HolderKind`, `WorkerLock`
- Query: `Dashboard`, `QueryFilter`, `ReportTimezone`, dashboard payloads, Explorer payload/query types, logs payload/query types
- Sync jobs: `JobRegistry`, `SyncOptions`, `ValidatedSyncRequest`, `SyncRequestErrorCode`, `JobStartError`, `JobSnapshot`, `JobStatus`, `JobEvent`
- Domain/error: `SourceKind`, `LlmusageError`, `Result`
- Test helpers when `features = ["testing"]`: `Fixture`, `SeedEvent`

Broad modules such as `commands`, `parsers`, `integrations`, `runtime`, `web`, and `tui` remain public implementation namespaces. Prefer the adapter API above. Removing public items requires an appropriate major-version boundary.

## Open a store

```rust
use llmusage::{AppPaths, Result, Store};

fn open_store(root: std::path::PathBuf) -> Result<Store> {
    let paths = AppPaths::with_root(root)?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    Ok(store)
}
```

Path resolution for CLI entrypoints is `--home <PATH>` first, then `LLMUSAGE_HOME`, then `~/.llmusage`.

## Dashboard queries

```rust
use llmusage::{
    Dashboard, ExplorerDimension, ExplorerFilters, ExplorerGranularity, ExplorerMetric,
    ExplorerQuery, QueryFilter, Result, Store,
};

fn load_dashboard(store: &Store) -> Result<()> {
    let filter = QueryFilter::default();
    let dashboard = Dashboard::open(store)?;
    let _snapshot = dashboard.snapshot(&filter)?;
    let _activity = dashboard.activity_breakdown(&filter)?;
    let _tools = dashboard.tool_breakdown(&filter)?;
    let _optimize = dashboard.optimize(&filter)?;
    let _compare = dashboard.model_compare(&filter, None, None)?;
    let _explorer = dashboard.explorer(&ExplorerQuery {
        filter,
        granularity: ExplorerGranularity::Day,
        metric: ExplorerMetric::AttributedCostUsd,
        group_by: ExplorerDimension::Session,
        filters: ExplorerFilters {
            tool_name: Some("Read".to_string()),
            ..Default::default()
        },
        limit: 8,
        include_other: true,
    })?;
    Ok(())
}
```

`Dashboard::snapshot(&QueryFilter)` is the stable seam used by the web dashboard and static export. It includes the fixed dashboard sections plus the default Usage analysis payload. Use `Dashboard::explorer(&ExplorerQuery)` for custom usage-analysis queries such as metric/group-by changes, result limits/Other, session filters, tool filters, and token component filters.

For results that match the Windows app, call `Dashboard::explorer_analysis(&ExplorerQuery)`. It returns `llmusage::query::ExplorerAnalysis`. Its `report` field contains the payload, support status and pricing coverage.

`ExplorerAnalysis.counts` has type `Option<ExplorerCounts>`. When present, `total`, `rows` and `series` provide exact `ExplorerCount` values in report order, including fractional Tokens assigned to tools. Use them for labels and comparisons to avoid `f64` rounding. The `Display` implementation shows the full integer part and up to 12 decimal places. A trailing `…` indicates omitted digits. Comparisons still use the exact value.

The analysis counts distinct sessions separately for the full range, each group, the union of groups in Other and each plotted period. A session ID is scoped to its source. The same rule for overlapping groups applies to turns in tool analysis. The existing `explorer` and `explorer_with_coverage` methods retain their original grouped totals.

Behavior and Explorer queries use normalized `usage_turn` and `usage_tool_call` facts when a chosen metric or dimension needs them. They may report explicit `normalized`, `no_data`, `degraded`, or `unsupported` support states instead of pretending missing facts are zero.

During an import, call `Dashboard::open_record_first(&store, &observer, timeout, window)` with the same `store::UsageRevisionObserver` used for the report. The returned `RecordFirstRead` owns a read-only database connection and borrows that observer. Register its `interrupt_handle()` before calling `read(&filter, &scope, page_size)` once. Totals, rows and revision come from the same committed snapshot. On `None` at either step, discard the read and reopen within the original deadline. Existing cursors remain bound to their exact revision. Refresh after sync ends.

## In-process sync jobs

For a confirmation UI, call `llmusage::sync::SyncPreview::load(&store)`. Present its local source names and path counts, UTC window, concurrency, SSH hosts and possible price refresh. For a nonempty, confirmed preview, `preview.start(&jobs, &store)` validates the same inputs again and returns the job ID and event receiver. Reload and show a new preview if the inputs changed. The preview never initiates a network request. Admission also verifies the selected OpenCode database when a directory contains multiple channels.

If the job fails after admission, check `jobs.preview_invalidated(&id)` for that job ID. A changed input path or a removed or replaced SSH registration produces `LlmusageError::StaleSyncPreview`. Refresh the report to show committed work and request a fresh confirmation. The local reason stays with the job in memory. The event stream and serialized snapshot keep their existing formats.

`SharedPolicy::try_load` and `policy.try_save(&changes)` return an error immediately when the required policy lock is busy. The preview uses `try_load`. Interactive editors can call `try_save` to avoid leaving an edit queued after the editor closes. It applies the same conflict checks and atomic replacement as `save`.

`SyncOptions::default()` uses the current runtime’s [shared settings](./sync-policy). Callers can override a single `source`, `recent_days` or `parallelism` for that run. `JobRegistry` pins the policy at admission. A damaged policy produces a failed job before parsing. Read a snapshot with `llmusage::runtime::policy::SharedPolicy::load` and pass only changed `PolicyChange` fields to `save`. Reload and review edits on conflict.

`JobRegistry` provides start/get/cancel for in-process sync jobs. It is not a persistent job queue; restart recovery still comes from SQLite usage/cursor/run-log state.

Use `JobRegistry::try_start` when the caller needs explicit admission and validation errors. CLI, Web, and this public API share `ValidatedSyncRequest`; an unknown source, `recent_days` outside `1..=3650`, or parallelism outside `1..=32` is rejected before a job is created with the stable codes `unknown_source`, `invalid_recent_days`, or `invalid_parallelism`.

```rust
use llmusage::{JobRegistry, JobStartError, Store, SyncOptions, SyncRequestErrorCode};

fn reject_invalid_source(registry: &JobRegistry, store: &Store) {
    let error = registry.try_start(
        store,
        SyncOptions {
            source: Some("not-a-source".to_string()),
            recent_days: Some(30),
            parallelism: Some(4),
            ..Default::default()
        },
    ).expect_err("invalid source must fail before creating a job");

    if let JobStartError::InvalidRequest(error) = error {
        assert_eq!(error.code, SyncRequestErrorCode::UnknownSource);
    }
}
```

CLI and library/dashboard sync share the same `worker_lock`. Use `Store::acquire_worker_lock_with` when embedding custom sync paths.

## Testing fixture

Enable the feature in downstream tests:

```toml
[dev-dependencies]
llmusage = { path = "../llmusage", features = ["testing"] }
```

Then seed isolated data without touching a real user home:

```rust
let fixture = llmusage::testing::Fixture::new()?;
fixture.seed_dashboard(12)?;
let snapshot = llmusage::Dashboard::open(fixture.store())?.snapshot(&Default::default())?;
```
