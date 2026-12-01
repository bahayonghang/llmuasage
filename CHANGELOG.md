# Changelog

## 2.0.1 - Unreleased

### Added

- Automatically refresh public pricing catalogs from LiteLLM and models.dev on `llmusage sync` before parsing logs. Caches per source beside the database with a 1-hour TTL, preserving user overlays and falling back to previous successful caches or the embedded catalog on network errors.
- Support request-scoped long-context tiers and exact model matching for new models such as `claude-sonnet-5-5`, `claude-haiku-5-5`, and `gpt-6.1-sol`.

### Changed

- Declare the public Rust API changes since v1.2.0 through the 2.0 major version. Changes cover source identity, host-scoped storage and queries, source-reported cost, parser and command entry points, and subscription cache provenance. See the [English migration guide](docs/reference/migration-v2.md) or [中文迁移说明](docs/zh/reference/migration-v2.md).
- Synchronize CLI, desktop, Tauri, and documentation version metadata. This version preparation does not change SQLite schema, accounting, or remote wire versions.

### Fixed

- Persist source-level sync blockers separately from malformed records. Show bounded issue samples with safe locations and omitted counts. Preserve history and accounting guards when a source is blocked.
- Keep sync warnings and worker-lock progress on complete output lines.
- Stop Antigravity usage decoding when coverage checks block every selected product. Distinguish missing tracked paths from existing paths outside discovery and access failures, while preserving imported history.
- Reduce repeated event scans during multi-path replay by selecting an existing index with bounded row probes. Keep the original query plan for a single distinct path. Preserve host isolation, transaction order, accounting, and the existing database schema.
- Align Local timezone regression tests with system IANA daylight-saving rules, and make UTC dashboard fixtures request UTC explicitly.
- Recover Pi / Oh My Pi / Cindy assistant usage from records larger than the 4 MiB JSONL limit when `usage` sits inside the bounded prefix (Oh My Pi appends a large `providerPayload` after it). Oversized non-assistant records now count as skipped instead of oversized faults. Backfill existing history with `llmusage sync --rebuild --source omp`.
- Show why an Antigravity database failed with `metadata_unreadable`: the sync warning and `llmusage logs --level warn` now carry a closed reason and the full cause. Retry SQLite busy/locked reads before blocking the product group. Treat a trajectory product enum of `0` (unspecified, written by some Antigravity CLI databases) as absent metadata instead of a conflict, so those databases no longer freeze both Antigravity products.
- Make pricing refresh more reliable: request gzip, use a 10 s connect / 60 s total budget with one retry, fetch LiteLLM and models.dev concurrently, and report the underlying network cause. A failed refresh that keeps a cached copy now says so with the cache age instead of claiming a fallback catalog.

## 1.4.0 - 2026-09-26

### Added

- Add Antigravity IDE token collection (`antigravity_ide`) next to the corrected Antigravity CLI accounting. `ModelUsageStats` now covers all six token channels, deduplicates `steps` and retry rows by identity, and keeps hook-era history queryable (ADR 0017).
- Add the Tauri desktop app: Tauri process and facade commands, the core dashboard shell with filter mapping, secondary panels and the six-card `home_overview`, the log CSV preference and quota pages, unsigned Windows NSIS bundling, and the `just tdev` and `just tinstall` recipes.
- Add a dashboard development server that prefers port `43173`, skips occupied or refused ports, and passes the selected address to Tauri (`desktop/scripts/dev.mjs`).
- Add static pricing and context-window coverage for GPT-6 Astra, Claude Fable 5.1, and Claude Mythos 5.1.
- Add a separate `omp` source with full usage accounting, and account Grok Build usage from `turn_completed.usage`.
- Add report and sync failures to `run_log`, and add independent dashboard runtime status and event-log blocks.

### Changed

- Raise the crate version from `1.3.0` to `1.4.0`. The Tauri app version, `tauri.conf.json`, and both lockfiles move with it.
- Schema v24 (`optimize_top_sessions_identity_order`) adds the identity-ordered covering index behind the session ranking queries. Older binaries refuse the newer database with `SchemaTooNew`.
- Bump the embedded catalog identity from `static-v2` to `static-v3` so unpinned databases reprice on the next sync.
- Ordinary `sync` keeps legacy token-accounting history, skips writing that source, and warns. Repair stays `sync --rebuild --source <source>`.
- Remote shard writes verify the source accounting version before commit, so a matching wire version cannot mix different token semantics.
- Cache provenance follows the real cache branch: `cache_hit` matches `fetched_at` and cache-hit evidence, not mtime.
- Composite snapshots read one SQLite schema version, the dashboard and CLI reports share one query path, and `store` no longer depends on `query`.
- Bound Codex tracer ingestion and make it incremental; move report period aggregation and project filtering into SQL.
- Discover dashboard JS tests by directory so every `scripts/tests/*.test.mjs` file runs, and run the desktop Node launcher tests in the same gate.
- Use the repository's own `v1.2.0` tag as the semver baseline.
- Update Trellis to `0.7.0-beta.4` and keep plan reviews under `.trellis/reviews/`.

### Fixed

- A failed Antigravity conversation open no longer clears already imported usage.
- `status` no longer takes the `run_log` lock; tracer refresh methods and query limits are bounded.
- Loopback write routes validate `Origin`, and redirects, bind filtering, and export paths are constrained.
- `reset` clears `source_file` and rebuilds atomically.
- OpenCode opens read-only and commits its cursor atomically.
- SSH targets that could be read as options are rejected.
- Dashboard sync status and sidebar information are corrected, and the trend source table shows the full window share.

### Security

- Upgrade Rust dependencies (reqwest 0.13, tower-http 0.7.1) and cover the nanoid and postcss advisories.

### Tests

- Reorganize the suite into the eight explicit Cargo targets and add regression coverage for transaction, permission, and parameter-validation risks.


## 1.3.0 - 2026-08-21

### Added

- Add SSH remote-host import: remote `llmusage` parses local artifacts, returns normalized shards over SSH, and the operator machine commits them with a `host` dimension.

### Changed

- Raise the crate version from `1.2.0` to `1.3.0`.
- Schema v23 prefixes `event_key` with `host_id` (local rows use `local:`). Old binaries hit `SchemaTooNew`.
- Reports, CLI `--host`, and the dashboard host panel treat host as a dimension parallel to source.

### Added

- Add passive parsers for ZCode (`zcode`), Antigravity CLI (`antigravity`), and DeepSeek Harness (`deepseek_harness`).

### Changed

- Raise the crate version from `1.1.2` to `1.2.0`.
- Flip Antigravity from `historical_only` to a parser-backed source. Hook-era rows stay queryable, and rebuilds that would delete unattributed history are refused.

### Fixed

- Replace the stale `main` required check `Rust and docs` with a stable `CI gate` job that depends on every current CI job.

### Changed

- Harden CI: unify the Rust and dashboard-JS gates, run tests with `--all-features`, add build caching and cancel-in-progress, and add a `cargo audit` security job.
- Declare the verified minimum supported Rust version (`rust-version = "1.95"`) and enable GitHub branch protection on `main`.

## 1.0.0 - 2026-07-21

### Added

- Add structured sync progress, completion summaries, and statistics tables for long-running imports.
- Add asynchronous TUI panel loading, row selection, sorting, and visible background activity feedback.
- Add expanded TUI themes and terminal compatibility behavior.

### Changed

- Move TUI-triggered sync work to a background task so rendering and input stay responsive.
- Reduce idle redraws, visible-row construction, time-window scans, and Blocks query work.
- Unify TUI theme slots and formatting across panels.

### Fixed

- Bound first-visit render-thread work with reproducible performance coverage.

## 0.9.0 - 2026-07-06

### Added

- Add provider-label attribution for sync events and 30-minute buckets, including `--provider-map` support for activation windows.
- Add Codex Tracer ingestion, a local dashboard, and documentation for inspecting fine-grained Codex call activity.
- Add local source-status, structured runtime logs, Cost Explorer slices, sync command center surfaces, and richer TUI token/stat panels.
- Add Claude Fable 5 and Claude Mythos 5 static pricing and context-window coverage.
- Add GitHub Actions CI for release version references, Rust checks, tests, docs, and reproducible docs installs.

### Changed

- Cut over ambiguous Gemini source handling to Google Antigravity source identifiers and hooks.
- Refresh browser dashboard layout, compact numeric rendering, quick ranges, accessibility behavior, and docs screenshots.
- Introduce Trellis project workflow metadata and repo-specific coding/spec guidance.
- Bump crate metadata and lockfile to `0.9.0`.

### Fixed

- Restore the `source-status` command surface and harden OpenCode path discovery in tests.
- Stabilize source-file archive/rebuild behavior, task cancellation consistency, and bucket-based daily/monthly reports.
- Fix public version references and rustdoc warnings required by the release checklist.

## 0.5.3 - 2026-05-10

### Fixed

- Add `SourceSyncStats.absent` as a typed sync-contract flag for optional local sources that are missing without failing sync.
- Mark missing OpenCode `opencode.db` as `absent = true` while preserving the existing `last_error` message and successful skipped-source summary semantics.

## 0.5.1 - 2026-05-09

### Fixed

- Persist cost/pricing metadata during normal sync writes instead of leaving new `usage_event` and `usage_bucket_30m` rows at zero/unpriced until a manual refresh.
- Recompute bucket cost/pricing in `doctor --refresh-pricing <file>` alongside per-event rows, persist the local snapshot as `~/.llmusage/pricing/<catalog-version>.json`, and keep later sync writes on that active local catalog.
- Make report commands and dashboard cost breakdowns read persisted cost columns instead of recomputing static-v1 costs at query time.
- Expose ccr-ui adapter fields on dashboard/log payloads: `total_cost_usd`, `cache_efficiency`, daily cost, model dual-cost/pricing metadata, project cost/path surrogate, log `id`, `recorded_at`, event cost/pricing, and nested log token data.
- Add `/api/trends_daily` for the full per-day trend series while retaining the legacy `/api/trends?window=` route.
- Accept optional `parallelism` in `SyncOptions` for embedded/API import jobs while preserving the existing string `source` field.

### Local-only boundary

- Pricing remains local-only: no remote pricing fetch, no upload queue, and no raw local path exposure were added. `project_path` is a display-safe project reference/label surrogate.

## 0.5.0 - 2026-05-08

### Added

- Added an explicit SQLite migration runner with automatic `llmusage.db.pre-0.5.0` backups for v0 databases. The 0.5.0 schema advances to v10 with real migrations for cache split, cost metadata, project/event counts, `source_file`, recent/history sync status, raw archive, worker lock metadata, Gemini registration, and `pricing_catalog_version`.
- Added `--home <PATH>`, `LLMUSAGE_HOME`, `AppPaths::with_root`, and `AppPaths::with_cli_home` so CLI and embedded adapters can run against isolated local roots.
- Added Gemini support: `SourceKind::Gemini`, a Gemini parser for local `~/.gemini/tmp/*/chats/session-*.json` files, and Gemini `SessionEnd` hook installation/probe/uninstall.
- Added the ccr-ui read surface: `Dashboard::overview`, `home_overview`, `heatmap`, `logs`, archive diagnostics, source-file forget, and HTTP routes for the same local data.
- Added in-process import jobs through `JobRegistry`, including progress snapshots, cancellation, recent/history completion metadata, and `sync --json-events` support.
- Added local pricing catalogs: embedded `pricing/static-v1.json`, local snapshot loading, `doctor --refresh-pricing <file>`, and persisted `meta('pricing_catalog_version')`.
- Added `LlmusageError` as the public non-exhaustive error surface for downstream adapters.
- Added `testing::Fixture` behind the `testing` feature for downstream integration tests.
- Added ADRs 0004-0007 covering migrations, job registry, source-file state, and error surface.

### Changed

- Switched report command JSON (`daily`, `monthly`, `session`, `blocks`) and web/export derived keys to snake_case. See the JSON naming migration below.
- Reworked sync writes around `SyncShard` and `commit_shard`, preserving incremental cursors while reducing full-source buffering.
- Renamed the worker table from `worker_lease` to `worker_lock`; CLI/library sync waited on a holder-aware lock while the former real-time hook worker remained non-blocking.
- Report commands remain read-only and no longer imply sync. Run `llmusage sync` or `llmusage sync --rebuild` when local source data or upgrade-derived metadata needs refreshing.

### Local-only boundary

- No upload queue, no login, no device token, and no remote pricing fetch were added.
- `doctor --refresh-pricing <file>` reads only a local JSON file and writes local SQLite cost metadata.
- `diagnostics --forget-file` only mutates local source-file/cursor state.

### Migration notes

- Existing v0/v1 databases are backed up before migration and then upgraded to schema v10.
- JSON consumers should update camelCase report-field lookups to snake_case.
- If session/source-file/archive metadata is missing after upgrade, run `llmusage sync --rebuild` to repopulate it from local sources.

### 0.5.0 JSON naming migration- Switched report command JSON (`daily`, `monthly`, `session`, `blocks`) from camelCase to snake_case to match HTTP API, static export snapshots, and SQLite field names.

- 0.4.x → 0.5.0 field map for jq/scripts:
  - `totalTokens` → `total_tokens`
  - `inputTokens` → `input_tokens`
  - `cacheReadTokens` / `cachedInputTokens` → `cache_read_tokens`
  - `cacheCreationTokens` → `cache_creation_tokens`
  - `outputTokens` → `output_tokens`
  - `reasoningOutputTokens` → `reasoning_output_tokens`
  - `estimatedCostUsd` → `estimated_cost_usd`
  - `projectHash` / `projectLabel` / `projectRef` → `project_hash` / `project_label` / `project_ref`
  - `sessionId` / `sessionLabel` → `session_id` / `session_label`
  - `firstActivityAt` / `lastActivityAt` → `first_activity_at` / `last_activity_at`
  - `blockId` / `startAt` / `endAt` / `isActive` → `block_id` / `start_at` / `end_at` / `is_active`
  - `durationMinutes` / `burnRateTokensPerHour` / `projectedTotalTokens` → `duration_minutes` / `burn_rate_tokens_per_hour` / `projected_total_tokens`
  - `tokenLimit` / `tokenLimitPercent` → `token_limit` / `token_limit_percent`
  - `modelsUsed` / `modelBreakdowns` → `models_used` / `model_breakdowns`
