use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, warn};

use crate::{
    domain::{
        pricing::{self, CostBreakdown, PRICING_MIXED, PRICING_UNPRICED, PricingStatus},
        pricing_catalog::PricingCatalog,
    },
    models::{
        InsertedUsage, ParseIssues, SourceKind, UsageEvent, UsageTokens, UsageToolCall, UsageTurn,
    },
    paths::AppPaths,
};

mod connection;
mod cursor;
mod emit;
mod host;
mod integration;
mod lock;
mod migrations;
mod pricing_catalog;
mod run_log;
mod schema;
mod source_file;
pub(crate) mod sqlite_functions;
mod sync_status;
mod sync_writer;
mod usage_revision;
#[cfg(test)]
pub(crate) use sync_writer::profiling as writer_test_support;
pub(crate) use usage_revision::{DatabaseFence, database_file_key, read_usage_revision};
pub use usage_revision::{UsageRevisionObserver, UsageRuntimeObservation};

pub use cursor::CursorStore;
pub use host::{Host, HostStore, LOCAL_HOST_ID};
pub use integration::IntegrationStateStore;
pub use migrations::{
    MigrationProgress, MigrationProgressEvent, latest_schema_version, read_schema_version,
};
pub use pricing_catalog::{
    CatalogApplyResult, CatalogLayerStatus, CatalogResetResult, PricingCatalogStatus,
};
pub use run_log::RunLog;
pub(crate) use run_log::USAGE_IMPORT_COMMANDS;
#[doc(hidden)]
pub use schema::{RebuildResetFailpointGuard, set_rebuild_reset_failpoint};
pub use schema::{TOKEN_ACCOUNTING_VERSION, expected_token_accounting_version};
pub(crate) use source_file::StoredGrokTurn;
pub use source_file::{LossyRebuildRisk, SourceFileStateCounts, SourceFileStore};
pub use sync_status::SyncStatusStore;
#[doc(hidden)]
pub use sync_writer::{AfterCommitShardGuard, set_after_commit_shard_hook};

const WORKER_LOCK_NAME: &str = "sync-worker";
const WORKER_LOCK_LEASE_MINUTES: i64 = 30;

/// Incremental cursor for file-backed JSONL sources.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileCursor {
    /// Stable cursor key, usually the raw file path.
    pub cursor_key: String,
    /// Original file path for diagnostics.
    pub file_path: String,
    /// Head/tail-aware file fingerprint used to detect replace vs append.
    pub file_fingerprint: String,
    /// Last observed file size in bytes.
    pub file_size: u64,
    /// Last observed file mtime in nanoseconds since epoch.
    pub file_mtime_ns: i64,
    /// Signature of the tail window near the stored offset.
    pub tail_signature: String,
    /// Next byte offset to resume incremental parsing from.
    pub offset: u64,
    /// Last cumulative token snapshot used to derive Codex deltas.
    pub last_total: Option<UsageTokens>,
    /// Last model observed in the source file.
    pub last_model: Option<String>,
    /// Last cursor refresh time in RFC 3339 format.
    pub updated_at: String,
}

impl FileCursor {
    /// Compares only the persisted material fields used for replay decisions.
    pub fn materially_eq(&self, other: &Self) -> bool {
        self.cursor_key == other.cursor_key
            && self.file_path == other.file_path
            && self.file_fingerprint == other.file_fingerprint
            && self.file_size == other.file_size
            && self.file_mtime_ns == other.file_mtime_ns
            && self.tail_signature == other.tail_signature
            && self.offset == other.offset
            && self.last_total == other.last_total
            && self.last_model == other.last_model
    }
}

/// Incremental cursor for the OpenCode SQLite source.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OpencodeCursor {
    /// Persisted DB identity fingerprint used to detect replacement/rotation.
    pub inode: u64,
    /// Highest processed message visibility time: legacy `time_created` or
    /// v2 JSON `time.completed` (epoch milliseconds).
    pub last_time_created: i64,
    /// Message ids already consumed at the high-water timestamp.
    pub last_processed_ids: Vec<String>,
    /// Highest OpenCode `part.rowid` fully scanned for behavior facts.
    #[serde(default)]
    pub last_part_rowid: i64,
    /// Last observed SQLite status such as `ok` or `missing-db`.
    pub sqlite_status: String,
    /// Last cursor refresh time in RFC 3339 format.
    pub updated_at: String,
}

/// Incremental cursor for the ZCode SQLite `model_usage` source.
///
/// The watermark anchors on `completed_at` (visibility semantics): only
/// completed rows are visible to the parser, and anchoring on `started_at`
/// would permanently miss requests that start before but finish after the
/// watermark advances. `last_processed_ids` holds the ids of the rows sharing
/// the high-water `completed_at` so pagination is idempotent.
///
/// Skip diagnostics use a parallel watermark so unfinished `error`/`cancelled`
/// rows are reported once without being written into the completed anchor.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ZcodeCursor {
    /// Highest `completed_at` (epoch ms) fully processed so far.
    pub last_completed_at: i64,
    /// Row ids already consumed at the high-water `completed_at`.
    pub last_processed_ids: Vec<String>,
    /// Highest unfinished `completed_at` already counted as skipped.
    pub last_skipped_at: i64,
    /// Unfinished row ids already counted at the high-water `last_skipped_at`.
    pub last_skipped_ids: Vec<String>,
    /// Last observed SQLite status such as `ok` or `missing-db`.
    pub sqlite_status: String,
    /// Last cursor refresh time in RFC 3339 format.
    pub updated_at: String,
}

/// Historical cleanup audit state for one legacy integration surface.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationState {
    /// Source id, or an explicit shared-artifact audit key such as
    /// `legacy_hook_wrappers`.
    pub source: String,
    /// Action family that wrote the record (`legacy-cleanup`).
    pub install_type: String,
    /// Current state (`restored` or `error`).
    pub status: String,
    /// Optional config path touched by the integration.
    pub config_path: Option<String>,
    /// Optional backup path created before mutation.
    pub backup_path: Option<String>,
    /// Optional JSON-encoded extra details for diagnostics.
    pub details_json: Option<String>,
    /// Last update time in RFC 3339 format.
    pub updated_at: String,
}

/// One CLI command execution recorded in `run_log`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    /// Monotonic autoincrement id.
    pub id: i64,
    /// Command label such as `sync`, `init`, or `export html`.
    pub command: String,
    /// Lifecycle status such as `running`, `success`, `failed`, or `aborted`.
    pub status: String,
    /// Optional human-readable success summary.
    pub summary: Option<String>,
    /// Optional failure or recovery detail.
    pub error: Option<String>,
    /// Start time in RFC 3339 format.
    pub started_at: String,
    /// Finish time when the command has closed.
    pub finished_at: Option<String>,
}

impl RunRecord {
    /// Returns whether this run should surface as a recent failure in health/doctor views.
    pub fn counts_as_failure(&self) -> bool {
        self.status != "success" && self.status != "running" && self.status != "cancelled"
    }
}

/// Latest sync metrics persisted per source for status and diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSyncStatus {
    /// Source that produced the metrics.
    pub source: String,
    /// Number of candidate files/DBs inspected.
    pub files_processed: i64,
    /// Number of changed files requiring parse work.
    pub changed_files: i64,
    /// Bytes scanned while parsing the source.
    pub bytes_scanned: i64,
    /// Normalized events observed before dedupe.
    pub events_seen: i64,
    /// Events replayed because a file had to be rebuilt.
    pub events_replayed: i64,
    /// Newly inserted events after SQLite dedupe.
    pub events_inserted: i64,
    /// Total imported events currently stored for this source after the run.
    #[serde(default)]
    pub stored_events: i64,
    /// Parser-owned token accounting contract recorded for this source.
    #[serde(default)]
    pub token_accounting_version: Option<u32>,
    /// True when stored rows require an explicit guarded source rebuild.
    #[serde(default)]
    pub legacy_token_accounting: bool,
    /// Actionable warning for read-only legacy results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_accounting_warning: Option<String>,
    /// Parser wall-clock time in milliseconds.
    pub parse_ms: i64,
    /// SQLite write wall-clock time in milliseconds.
    pub write_ms: i64,
    /// Time spent waiting on the global worker lock in milliseconds.
    pub lock_wait_ms: i64,
    /// Privacy-safe parse-issue diagnostics from the latest run.
    #[serde(default)]
    pub parse_issues: ParseIssues,
    /// Last update time in RFC 3339 format.
    pub updated_at: String,
}

/// Caller family recorded on the global sync worker lock row.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HolderKind {
    /// Interactive/manual CLI command such as `llmusage sync`.
    Cli,
    /// Library, desktop or HTTP job caller.
    Library,
    /// Historical tool-hook value retained for persisted worker-lock rows.
    Hook,
}

impl HolderKind {
    /// Stable lowercase identifier persisted to SQLite and rendered in status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Library => "library",
            Self::Hook => "hook",
        }
    }
}

impl std::fmt::Display for HolderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Metadata for the current global sync worker lock holder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerLockMeta {
    /// Process id that acquired the lock.
    pub holder_pid: i64,
    /// Caller family that acquired the lock.
    pub holder_kind: String,
    /// RFC 3339 acquisition timestamp.
    pub acquired_at: String,
    /// RFC 3339 lease expiry timestamp.
    pub lease_expires_at: String,
    /// Last refresh timestamp.
    pub updated_at: String,
}

impl WorkerLockMeta {
    /// Compact identity string used by `LlmusageError::LockBusy`.
    pub fn holder_identity(&self) -> String {
        format!(
            "{}:{}@{}",
            self.holder_kind, self.holder_pid, self.acquired_at
        )
    }
}

/// Guard object that owns the global sync worker lock until drop.
pub struct WorkerLock {
    store: Store,
    lock_name: String,
    owner_id: String,
    /// Fencing generation captured at acquisition time (CONC-001).
    /// Heartbeat refreshes match on both `owner_id` and `generation`; a stale
    /// holder that lost its lease to a new owner gets 0 rows affected and can
    /// detect the theft immediately.
    pub(crate) generation: u32,
    permit: WritePermit,
    meta: WorkerLockMeta,
}

/// RAII guard that keeps a held [`WorkerLock`] lease fresh until dropped.
#[must_use]
pub struct WorkerLockHeartbeat {
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Unforgeable capability proving that this store clone owns the current
/// worker-lock generation. Fields stay private so callers cannot manufacture
/// a permit from persisted lock metadata.
#[derive(Debug, Clone)]
pub(crate) struct WritePermit {
    lock_name: String,
    owner_id: String,
    generation: u32,
    lost: Arc<AtomicBool>,
}

impl WritePermit {
    fn mark_lost(&self) {
        self.lost.store(true, Ordering::Release);
    }

    fn ensure_not_lost(&self) -> crate::error::Result<()> {
        if self.lost.load(Ordering::Acquire) {
            return Err(crate::error::LlmusageError::LockLost);
        }
        Ok(())
    }
}

/// Keeps an implicitly acquired operation lock alive for compatibility APIs
/// such as `Store::bootstrap()` and standalone mutation calls.
pub(crate) struct WriteOperation {
    pub(crate) store: Store,
    _heartbeat: Option<WorkerLockHeartbeat>,
    _lock: Option<WorkerLock>,
}

/// Main SQLite-backed store façade used across commands, parsers, and queries.
#[derive(Debug, Clone)]
pub struct Store {
    /// Runtime paths that locate the DB, wrappers, backups, and exports.
    pub paths: AppPaths,
    write_permit: Option<WritePermit>,
    /// When true, parser inventory/cursor reads return empty and writes no-op
    /// without opening SQLite or taking the worker lock (`sync --emit-shards`).
    emit_only: bool,
}

impl Store {
    pub(crate) fn write_permit(&self) -> crate::error::Result<&WritePermit> {
        let permit = self
            .write_permit
            .as_ref()
            .ok_or(crate::error::LlmusageError::LockLost)?;
        permit.ensure_not_lost()?;
        Ok(permit)
    }

    pub(crate) fn emit_only(&self) -> bool {
        self.emit_only
    }

    /// Borrowed view onto the `source_cursor` surface.
    pub fn cursors(&self) -> CursorStore<'_> {
        CursorStore::new(self)
    }

    /// Borrowed view onto the `host` surface.
    pub fn hosts(&self) -> HostStore<'_> {
        HostStore::new(self)
    }

    /// Borrowed view onto the `integration_install` surface.
    pub fn integration_state(&self) -> IntegrationStateStore<'_> {
        IntegrationStateStore::new(self)
    }

    /// Borrowed view onto the `run_log` surface.
    pub fn run_log(&self) -> RunLog<'_> {
        RunLog::new(self)
    }

    /// Borrowed view onto the `source_sync_status` surface.
    pub fn sync_status(&self) -> SyncStatusStore<'_> {
        SyncStatusStore::new(self)
    }

    /// Recomputes and persists per-event cost columns from the active pricing
    /// catalog (D6/F1.3). Returns the number of `usage_event` rows updated.
    /// Preserves the current catalog activation metadata while recalculating.
    pub fn recompute_costs(&self) -> crate::error::Result<usize> {
        let catalog = self.active_pricing_catalog()?;
        let activation = pricing_catalog::PricingMetaChange::preserve();
        Ok(self
            .recompute_costs_with_meta_and_progress(&catalog, &activation, None)?
            .updated_events)
    }

    /// Recomputes costs against a caller-supplied catalog, persisting custom
    /// catalog data before the final activation metadata switch.
    ///
    /// Uses paged processing to avoid loading the entire `usage_event` table
    /// into memory. Each page of events is updated within a savepoint so a
    /// crash mid-run leaves the database in a consistent (partially updated)
    /// state. The final bucket reconciliation and catalog version write happen
    /// in a single closing transaction.
    pub fn recompute_costs_with(&self, catalog: &PricingCatalog) -> crate::error::Result<usize> {
        let activation = pricing_catalog::PricingMetaChange::for_catalog(self, catalog)?;
        Ok(self
            .recompute_costs_with_meta_and_progress(catalog, &activation, None)?
            .updated_events)
    }

    fn recompute_costs_with_meta(
        &self,
        catalog: &PricingCatalog,
        activation: &pricing_catalog::PricingMetaChange,
    ) -> crate::error::Result<usize> {
        Ok(self
            .recompute_costs_with_meta_and_progress(catalog, activation, None)?
            .updated_events)
    }

    fn recompute_costs_with_meta_and_progress(
        &self,
        catalog: &PricingCatalog,
        activation: &pricing_catalog::PricingMetaChange,
        progress_sink: Option<BootstrapProgressSink<'_>>,
    ) -> crate::error::Result<PricingRecomputeSummary> {
        let operation = self.write_operation(HolderKind::Library)?;
        operation
            .store
            .recompute_costs_fenced(catalog, activation, progress_sink)
    }

    fn recompute_costs_fenced(
        &self,
        catalog: &PricingCatalog,
        activation: &pricing_catalog::PricingMetaChange,
        progress_sink: Option<BootstrapProgressSink<'_>>,
    ) -> crate::error::Result<PricingRecomputeSummary> {
        const PAGE_SIZE: usize = 5000;

        let mut conn = self.open_connection()?;
        let from_version = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'pricing_catalog_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .unwrap_or_else(|| "unknown".to_string());
        let total_events = conn.query_row("SELECT COUNT(*) FROM usage_event", [], |row| {
            row.get::<_, i64>(0)
        })? as usize;
        let mut progress = PricingRecomputeProgress::new(
            progress_sink,
            from_version,
            catalog.version.clone(),
            total_events,
        );
        progress.started();

        // DATA-002: write a durable in-progress marker before the first page
        // commit. If the process crashes mid-recompute, bootstrap detects this
        // marker and re-runs the recompute to restore a consistent state.
        {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            self.validate_write_transaction(&tx)?;
            tx.execute(
                r#"
            INSERT INTO meta(key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value
            "#,
                rusqlite::params![
                    pricing_catalog::META_RECOMPUTE_IN_PROGRESS,
                    pricing_catalog::in_progress_marker_value(catalog, activation)?,
                ],
            )?;
            self.validate_write_transaction(&tx)?;
            tx.commit()?;
        }

        // Pass 1: page through usage_event rows and update cost columns.
        // We use event_key as a cursor for keyset pagination (it's the PK).
        let mut updated = 0usize;
        let mut processed = 0usize;
        let mut last_event_key = String::new();
        let mut buckets: HashMap<BucketKey, PricingRollup> = HashMap::new();

        let event_result: crate::error::Result<()> = (|| {
            loop {
                let tx =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                self.validate_write_transaction(&tx)?;
                let page: Vec<PricingRecomputeRow> = {
                    let mut stmt = tx.prepare(
                        r#"
                    SELECT event_key, source, COALESCE(provider_label, ''), model, hour_start,
                           COALESCE(project_hash, ''), host_id,
                           COALESCE(input_tokens, 0),
                           COALESCE(cache_read_tokens, 0),
                           COALESCE(cache_creation_tokens, 0),
                           COALESCE(output_tokens, 0),
                           COALESCE(reasoning_output_tokens, 0),
                           COALESCE(pricing_status, 'unpriced'),
                           COALESCE(cost_with_cache_usd, 0),
                           COALESCE(cost_without_cache_usd, 0),
                           pricing_source,
                           pricing_rate
                    FROM usage_event
                    WHERE event_key > ?1
                    ORDER BY event_key ASC
                    LIMIT ?2
                    "#,
                    )?;
                    let mapped =
                        stmt.query_map(params![&last_event_key, PAGE_SIZE as i64], |row| {
                            Ok(PricingRecomputeRow {
                                event_key: row.get(0)?,
                                source: row.get(1)?,
                                provider_label: row.get(2)?,
                                model: row.get(3)?,
                                hour_start: row.get(4)?,
                                project_hash: row.get(5)?,
                                host_id: row.get(6)?,
                                input_tokens: row.get(7)?,
                                cache_read_tokens: row.get(8)?,
                                cache_creation_tokens: row.get(9)?,
                                output_tokens: row.get(10)?,
                                reasoning_output_tokens: row.get(11)?,
                                pricing_status: row.get(12)?,
                                cost_with_cache_usd: row.get(13)?,
                                cost_without_cache_usd: row.get(14)?,
                                pricing_source: row.get(15)?,
                                pricing_rate: row.get(16)?,
                            })
                        })?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                };

                if page.is_empty() {
                    tx.commit()?;
                    break;
                }

                {
                    let mut update_stmt = tx.prepare(
                        r#"
                    UPDATE usage_event
                    SET cost_with_cache_usd = ?2,
                        cost_without_cache_usd = ?3,
                        pricing_status = ?4,
                        pricing_source = ?5,
                        pricing_rate = ?6
                    WHERE event_key = ?1
                    "#,
                    )?;
                    for row in &page {
                        let persisted_status = PricingStatus::from_stored(&row.pricing_status);
                        let breakdown = if persisted_status == PricingStatus::SourceReported {
                            CostBreakdown {
                                cost_with_cache_usd: row.cost_with_cache_usd,
                                cost_without_cache_usd: row.cost_without_cache_usd,
                                pricing_status: persisted_status,
                                pricing_source: row.pricing_source.clone(),
                                pricing_rate: row.pricing_rate.clone(),
                            }
                        } else {
                            let breakdown = pricing::compute_cost_with(
                                catalog,
                                &row.source,
                                &row.model,
                                pricing::CostTokens {
                                    input: row.input_tokens,
                                    cache_read: row.cache_read_tokens,
                                    cache_creation: row.cache_creation_tokens,
                                    output: row.output_tokens,
                                    reasoning_output: row.reasoning_output_tokens,
                                },
                            );
                            update_stmt.execute(params![
                                row.event_key,
                                breakdown.cost_with_cache_usd,
                                breakdown.cost_without_cache_usd,
                                breakdown.pricing_status.as_str(),
                                breakdown.pricing_source,
                                breakdown.pricing_rate,
                            ])?;
                            updated += 1;
                            breakdown
                        };
                        buckets
                            .entry(BucketKey {
                                host_id: row.host_id.clone(),
                                source: row.source.clone(),
                                provider_label: row.provider_label.clone(),
                                model: row.model.clone(),
                                hour_start: row.hour_start.clone(),
                                project_hash: row.project_hash.clone(),
                            })
                            .or_default()
                            .add(&breakdown);
                        processed += 1;
                    }
                }

                last_event_key = page.last().unwrap().event_key.clone();
                self.validate_write_transaction(&tx)?;
                tx.commit()?;
                progress.page_committed(processed);
            }
            Ok(())
        })();
        if let Err(err) = event_result {
            progress.failed("events", updated, buckets.len(), &err);
            return Err(err);
        }

        // Pass 2: reconcile bucket pricing and write catalog version atomically.
        let bucket_count = buckets.len();
        progress.bucket_reconcile_started(bucket_count);
        let reconcile_result: crate::error::Result<usize> = (|| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            self.validate_write_transaction(&tx)?;
            let deleted_orphan_buckets = reconcile_pricing_buckets(&tx, &buckets)?;
            for key in &activation.deletes {
                tx.execute("DELETE FROM meta WHERE key = ?1", [key])?;
            }
            for (key, value) in &activation.upserts {
                tx.execute(
                    r#"
                    INSERT INTO meta(key, value)
                    VALUES (?1, ?2)
                    ON CONFLICT(key) DO UPDATE SET value = excluded.value
                    "#,
                    params![key, value],
                )?;
            }
            // DATA-002: clear the in-progress marker atomically with the
            // catalog version switch. If the process crashes before this
            // commit, the marker survives and bootstrap re-runs the recompute.
            tx.execute(
                "DELETE FROM meta WHERE key = ?1",
                [pricing_catalog::META_RECOMPUTE_IN_PROGRESS],
            )?;
            self.validate_write_transaction(&tx)?;
            tx.commit()?;
            Ok(deleted_orphan_buckets)
        })();
        let deleted_orphan_buckets = match reconcile_result {
            Ok(deleted) => deleted,
            Err(err) => {
                progress.failed("bucket_reconcile", updated, bucket_count, &err);
                return Err(err);
            }
        };
        let summary = PricingRecomputeSummary {
            updated_events: updated,
            bucket_count,
            deleted_orphan_buckets,
            elapsed_ms: progress.elapsed_ms(),
        };
        progress.finished(&summary);
        Ok(summary)
    }
}

fn reconcile_pricing_buckets(
    tx: &Transaction<'_>,
    buckets: &HashMap<BucketKey, PricingRollup>,
) -> crate::error::Result<usize> {
    let persisted_keys = {
        let mut stmt = tx.prepare(
            r#"
            SELECT host_id, source, provider_label, model, hour_start, project_hash
            FROM usage_bucket_30m
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(BucketKey {
                host_id: row.get(0)?,
                source: row.get(1)?,
                provider_label: row.get(2)?,
                model: row.get(3)?,
                hour_start: row.get(4)?,
                project_hash: row.get(5)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut update_bucket = tx.prepare(
        r#"
        UPDATE usage_bucket_30m
        SET cost_with_cache_usd = ?7,
            cost_without_cache_usd = ?8,
            pricing_status = ?9,
            pricing_source = ?10,
            pricing_rate = ?11
        WHERE host_id = ?1
          AND source = ?2
          AND provider_label = ?3
          AND model = ?4
          AND hour_start = ?5
          AND project_hash = ?6
        "#,
    )?;
    for (key, pricing) in buckets {
        update_bucket.execute(params![
            &key.host_id,
            &key.source,
            &key.provider_label,
            &key.model,
            &key.hour_start,
            &key.project_hash,
            pricing.cost_with_cache_usd(),
            pricing.cost_without_cache_usd(),
            pricing.pricing_status(),
            pricing.pricing_source(),
            pricing.pricing_rate(),
        ])?;
    }

    let mut delete_bucket = tx.prepare(
        r#"
        DELETE FROM usage_bucket_30m
        WHERE host_id = ?1
          AND source = ?2
          AND provider_label = ?3
          AND model = ?4
          AND hour_start = ?5
          AND project_hash = ?6
        "#,
    )?;
    let mut deleted = 0usize;
    for key in persisted_keys {
        if !buckets.contains_key(&key) {
            deleted += delete_bucket.execute(params![
                &key.host_id,
                &key.source,
                &key.provider_label,
                &key.model,
                &key.hour_start,
                &key.project_hash,
            ])?;
        }
    }
    Ok(deleted)
}

/// Single-connection writer used by sync to batch event/cursor updates transactionally.
pub struct SyncRunWriter {
    store: Store,
    conn: Option<Connection>,
    permit: Option<WritePermit>,
    run_started_at: String,
    raw_archive_enabled: bool,
    pricing_catalog: PricingCatalog,
    provider_index: Option<crate::domain::provider_map::ProviderIndex>,
    // Ordinary engine imports only, never arbitrary Store or remote shards.
    pub(crate) resume_candidates: Vec<SourceKind>,
    pub(crate) local_input_guard:
        Option<Box<dyn Fn(SourceKind) -> crate::error::Result<()> + Send>>,
    collect_sink: Option<Box<dyn FnMut(SyncShard) -> crate::error::Result<()> + Send>>,
}

impl SyncRunWriter {
    /// Returns the RFC 3339 timestamp captured when this writer was started.
    ///
    /// Used by the `source_file` state machine: every shard commit stamps
    /// `last_seen_at = run_started_at` so a single later
    /// `update_missing_with_conn(source, run_started_at)` call can flip stale
    /// `live` rows to `missing` without race conditions across parsers.
    pub fn run_started_at(&self) -> &str {
        &self.run_started_at
    }

    /// Returns whether this writer captures raw archive payloads at commit
    /// time. The flag is snapshotted from `meta('raw_archive_enabled')` once
    /// at [`Store::begin_sync_run`]; mid-run toggles only take effect on the
    /// next sync run, so a single sync either persists every raw record or
    /// none.
    pub fn raw_archive_enabled(&self) -> bool {
        self.raw_archive_enabled
    }
}

/// Atomic per-shard payload committed by [`SyncRunWriter::commit_shard`].
///
/// Bundles the implicit reset → write_event → write_cursor protocol that every
/// file-backed parser used to inline. Parsers produce one shard per chunk of
/// candidate files; the writer enforces ordering and chunking. Streaming
/// sources (OpenCode/ZCode) submit shards with empty `reset_path_hashes` and
/// file `cursors`, and persist their SQLite high-water on
/// [`SyncShard::opencode_cursor`] / [`SyncShard::zcode_cursor`] in the same
/// Immediate transaction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncShard {
    /// Source the shard belongs to. Used by reset/cursor SQL keys.
    pub source: SourceKind,
    /// Host that owns this shard. Parser output uses [`SyncShard::new`] which
    /// fills `"local"`. Remote import constructs shards with
    /// [`SyncShard::new_for_host`].
    #[serde(default = "default_sync_shard_host_id")]
    pub host_id: String,
    /// When true, `commit_shard` must not rewrite keys again. Remote import
    /// sets this after applying the host prefix itself.
    #[serde(default)]
    pub host_prefix_applied: bool,
    /// Path hashes whose existing events must be cleared before re-inserting.
    #[serde(default)]
    pub reset_path_hashes: Vec<String>,
    /// Normalized usage events to upsert in chunked transactions.
    #[serde(default)]
    pub events: Vec<UsageEvent>,
    /// File cursors to persist after events land. Empty for streaming sources.
    #[serde(default)]
    pub cursors: Vec<FileCursor>,
    /// File paths observed during the parser pass, regardless of whether they
    /// produced new events. The writer marks each one `state='live'` in the
    /// `source_file` table so the driver can later flip unseen files to
    /// `missing`. Empty for streaming sources without per-file identity.
    #[serde(default)]
    pub seen_file_paths: Vec<String>,
    /// Optional raw payloads keyed by `event_key`. Only consumed when
    /// `Store::raw_archive_enabled` is true; otherwise dropped silently
    /// (D11 / F1.5). Parsers that never serialize raw rows leave this empty.
    /// Skipped on the wire so prompt text never leaves the machine that parsed it.
    #[serde(skip)]
    pub raw_records: Vec<RawRecord>,
    /// Normalized turn-level behavior facts. Parsers can leave this empty until
    /// they support behavior extraction; the writer keeps this independent from
    /// `usage_event`/`usage_bucket_30m` so existing cost dashboards stay stable.
    #[serde(default)]
    pub turns: Vec<UsageTurn>,
    /// Normalized tool/action facts. These power Activity/Tools/Optimize/Compare
    /// views without requiring raw archive to be enabled.
    #[serde(default)]
    pub tool_calls: Vec<UsageToolCall>,
    /// OpenCode SQLite high-water committed with this shard. `None` for
    /// file-backed sources and for bounded OpenCode runs that must not advance
    /// the full-history cursor.
    #[serde(default)]
    pub opencode_cursor: Option<Box<OpencodeCursor>>,
    /// ZCode SQLite high-water committed with this shard. `None` for other
    /// sources and for bounded ZCode runs that must not advance either
    /// watermark.
    #[serde(default)]
    pub zcode_cursor: Option<Box<ZcodeCursor>>,
}

fn default_sync_shard_host_id() -> String {
    LOCAL_HOST_ID.to_string()
}

impl SyncShard {
    /// Builds an empty shard scoped to the local host. Caller fills the vecs.
    pub fn new(source: SourceKind) -> Self {
        Self::new_for_host(source, LOCAL_HOST_ID)
    }

    /// Builds an empty shard scoped to one source on one host.
    pub fn new_for_host(source: SourceKind, host_id: impl Into<String>) -> Self {
        Self {
            source,
            host_id: host_id.into(),
            host_prefix_applied: false,
            reset_path_hashes: Vec::new(),
            events: Vec::new(),
            cursors: Vec::new(),
            seen_file_paths: Vec::new(),
            raw_records: Vec::new(),
            turns: Vec::new(),
            tool_calls: Vec::new(),
            opencode_cursor: None,
            zcode_cursor: None,
        }
    }
}

/// Candidate source files observed by a parser during one sync run.
///
/// File-backed parsers enumerate every existing candidate file before deciding
/// which files changed enough to parse. The sync driver uses this all-candidate
/// set for the `source_file` missing sweep so unchanged-but-present files are
/// not mistaken for deleted history.
#[derive(Debug, Clone)]
pub struct SourceFileInventory {
    /// Source this inventory belongs to.
    pub source: SourceKind,
    /// Absolute candidate file paths observed on disk in this run.
    pub file_paths: Vec<String>,
}

/// One opt-in raw archive entry written to `usage_event_raw`.
///
/// `event_key` matches `usage_event.event_key` 1:1 so consumers can join back
/// to the normalized row. `raw_json` is the parser-specific serialization of
/// the upstream record (e.g. an OpenCode SQLite row rendered as JSON).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawRecord {
    /// Same `event_key` value as the corresponding `usage_event` row.
    pub event_key: String,
    /// JSON-encoded payload describing the upstream row. Parser-specific
    /// shape; consumers should treat it as opaque text.
    pub raw_json: String,
}

/// Options controlling one [`Store::bootstrap_with`] call.
///
/// Currently exposes only the raw archive opt-in (D11 / F1.5). The struct is
/// `#[non_exhaustive]` so adding new bootstrap-time toggles in 0.5.x patches
/// stays SemVer-additive.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct BootstrapOptions {
    /// When `Some(true)` / `Some(false)`, persist the corresponding
    /// `meta('raw_archive_enabled', …)` value during bootstrap. `None` keeps
    /// whatever value the meta row already holds (or the migration-installed
    /// default `'0'` on a freshly created database).
    pub enable_raw_archive: Option<bool>,
}

impl BootstrapOptions {
    /// Toggles the raw archive flag during bootstrap.
    pub fn with_raw_archive(mut self, enabled: bool) -> Self {
        self.enable_raw_archive = Some(enabled);
        self
    }
}

/// Internal progress envelope for schema migration and embedded pricing work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BootstrapProgressEvent {
    Migration(MigrationProgressEvent),
    PricingUpgradeStarted {
        from_version: String,
        to_version: String,
        total_events: usize,
    },
    PricingUpgradeProgress {
        from_version: String,
        to_version: String,
        processed_events: usize,
        total_events: usize,
        elapsed_ms: u64,
    },
    PricingBucketReconcileStarted {
        to_version: String,
        bucket_count: usize,
    },
    PricingUpgradeFinished {
        from_version: String,
        to_version: String,
        updated_events: usize,
        bucket_count: usize,
        deleted_orphan_buckets: usize,
        elapsed_ms: u64,
    },
}

pub(crate) type BootstrapProgressSink<'a> = &'a mut dyn FnMut(BootstrapProgressEvent);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PricingRecomputeSummary {
    updated_events: usize,
    bucket_count: usize,
    deleted_orphan_buckets: usize,
    elapsed_ms: u64,
}

struct PricingRecomputeProgress<'a> {
    sink: Option<BootstrapProgressSink<'a>>,
    from_version: String,
    to_version: String,
    total_events: usize,
    started_at: Instant,
    last_emitted_at: Instant,
    last_emitted_events: usize,
    slow_warning_emitted: bool,
}

impl<'a> PricingRecomputeProgress<'a> {
    const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
    const PROGRESS_EVENT_INTERVAL: usize = 25_000;
    const SLOW_WARNING_AFTER: Duration = Duration::from_secs(30);

    fn new(
        sink: Option<BootstrapProgressSink<'a>>,
        from_version: String,
        to_version: String,
        total_events: usize,
    ) -> Self {
        let now = Instant::now();
        Self {
            sink,
            from_version,
            to_version,
            total_events,
            started_at: now,
            last_emitted_at: now,
            last_emitted_events: 0,
            slow_warning_emitted: false,
        }
    }

    fn started(&mut self) {
        info!(event_code = "store.mod.01", operation = "pricing_recompute",
            phase = "started",
            from_version = %self.from_version,
            to_version = %self.to_version,
            total_events = self.total_events,
            "开始重算定价目录"
        );
        self.emit(BootstrapProgressEvent::PricingUpgradeStarted {
            from_version: self.from_version.clone(),
            to_version: self.to_version.clone(),
            total_events: self.total_events,
        });
    }

    fn page_committed(&mut self, processed_events: usize) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.started_at);
        if self.take_slow_warning(elapsed) {
            warn!(event_code = "store.mod.02", operation = "pricing_recompute",
                phase = "events",
                from_version = %self.from_version,
                to_version = %self.to_version,
                processed_events,
                total_events = self.total_events,
                elapsed_ms = elapsed.as_millis().min(u64::MAX as u128) as u64,
                "定价重算仍在进行"
            );
        }
        if now.duration_since(self.last_emitted_at) < Self::PROGRESS_INTERVAL
            && processed_events.saturating_sub(self.last_emitted_events)
                < Self::PROGRESS_EVENT_INTERVAL
            && processed_events != self.total_events
        {
            return;
        }

        let elapsed_ms = elapsed.as_millis().min(u64::MAX as u128) as u64;
        debug!(event_code = "store.mod.03", operation = "pricing_recompute",
            phase = "events",
            from_version = %self.from_version,
            to_version = %self.to_version,
            processed_events,
            total_events = self.total_events,
            elapsed_ms,
            "定价重算页已提交"
        );
        self.emit(BootstrapProgressEvent::PricingUpgradeProgress {
            from_version: self.from_version.clone(),
            to_version: self.to_version.clone(),
            processed_events,
            total_events: self.total_events,
            elapsed_ms,
        });
        self.last_emitted_at = now;
        self.last_emitted_events = processed_events;
    }

    fn bucket_reconcile_started(&mut self, bucket_count: usize) {
        info!(event_code = "store.mod.04", operation = "pricing_recompute",
            phase = "bucket_reconcile",
            from_version = %self.from_version,
            to_version = %self.to_version,
            processed_events = self.total_events,
            total_events = self.total_events,
            bucket_count,
            elapsed_ms = self.elapsed_ms(),
            "开始对账定价汇总桶"
        );
        self.emit(BootstrapProgressEvent::PricingBucketReconcileStarted {
            to_version: self.to_version.clone(),
            bucket_count,
        });
    }

    fn finished(&mut self, summary: &PricingRecomputeSummary) {
        let elapsed = self.started_at.elapsed();
        if self.take_slow_warning(elapsed) {
            warn!(event_code = "store.mod.05", operation = "pricing_recompute",
                phase = "bucket_reconcile",
                from_version = %self.from_version,
                to_version = %self.to_version,
                processed_events = summary.updated_events,
                total_events = self.total_events,
                bucket_count = summary.bucket_count,
                elapsed_ms = summary.elapsed_ms,
                "定价汇总桶对账耗时超过预期"
            );
        }
        info!(event_code = "store.mod.06", operation = "pricing_recompute",
            phase = "finished",
            from_version = %self.from_version,
            to_version = %self.to_version,
            processed_events = summary.updated_events,
            total_events = self.total_events,
            bucket_count = summary.bucket_count,
            deleted_orphan_buckets = summary.deleted_orphan_buckets,
            elapsed_ms = summary.elapsed_ms,
            "完成定价目录重算"
        );
        self.emit(BootstrapProgressEvent::PricingUpgradeFinished {
            from_version: self.from_version.clone(),
            to_version: self.to_version.clone(),
            updated_events: summary.updated_events,
            bucket_count: summary.bucket_count,
            deleted_orphan_buckets: summary.deleted_orphan_buckets,
            elapsed_ms: summary.elapsed_ms,
        });
    }

    fn failed(
        &self,
        phase: &'static str,
        processed_events: usize,
        bucket_count: usize,
        err: &crate::error::LlmusageError,
    ) {
        error!(event_code = "store.mod.07", operation = "pricing_recompute",
            phase,
            from_version = %self.from_version,
            to_version = %self.to_version,
            processed_events,
            total_events = self.total_events,
            bucket_count,
            elapsed_ms = self.elapsed_ms(),
            error = %err,
            "定价目录重算失败"
        );
    }

    fn elapsed_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    fn take_slow_warning(&mut self, elapsed: Duration) -> bool {
        if self.slow_warning_emitted || elapsed < Self::SLOW_WARNING_AFTER {
            return false;
        }
        self.slow_warning_emitted = true;
        true
    }

    fn emit(&mut self, event: BootstrapProgressEvent) {
        if let Some(sink) = self.sink.as_deref_mut() {
            sink(event);
        }
    }
}

/// Outcome of [`SyncRunWriter::commit_shard`] reported back to the caller.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShardCommitStats {
    /// Newly inserted events after SQLite dedupe.
    pub events_inserted: usize,
    /// Wall-clock milliseconds spent inside the commit (reset + events + cursors).
    pub write_ms: u64,
    /// Number of source files observed and marked live by this shard.
    pub files_seen: usize,
    /// Newly inserted normalized behavior turns.
    pub turns_inserted: usize,
    /// Newly inserted normalized tool/action rows.
    pub tool_calls_inserted: usize,
    /// Tokens and estimated cost of the newly inserted events.
    pub inserted_usage: InsertedUsage,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct BucketKey {
    host_id: String,
    source: String,
    provider_label: String,
    model: String,
    hour_start: String,
    project_hash: String,
}

#[derive(Debug, Clone)]
struct PricingRecomputeRow {
    event_key: String,
    source: String,
    provider_label: String,
    model: String,
    hour_start: String,
    project_hash: String,
    host_id: String,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    output_tokens: i64,
    reasoning_output_tokens: i64,
    pricing_status: String,
    cost_with_cache_usd: f64,
    cost_without_cache_usd: f64,
    pricing_source: Option<String>,
    pricing_rate: Option<String>,
}

#[derive(Debug, Clone)]
struct BucketRollup {
    project_label: Option<String>,
    project_ref: Option<String>,
    tokens: UsageTokens,
    pricing: PricingRollup,
    event_count: i64,
}

#[derive(Debug, Clone, Default)]
pub(super) struct PricingRollup {
    cost_with_cache_usd: f64,
    cost_without_cache_usd: f64,
    pricing_status: MetadataRollup,
    pricing_source: MetadataRollup,
    pricing_rate: MetadataRollup,
}

#[derive(Debug, Clone, Default)]
struct MetadataRollup {
    seen: bool,
    mixed: bool,
    value: Option<String>,
}

impl PricingRollup {
    pub(super) fn add(&mut self, cost: &CostBreakdown) {
        self.cost_with_cache_usd += cost.cost_with_cache_usd;
        self.cost_without_cache_usd += cost.cost_without_cache_usd;
        self.pricing_status.add(Some(cost.pricing_status.as_str()));
        self.pricing_source.add(cost.pricing_source.as_deref());
        self.pricing_rate.add(cost.pricing_rate.as_deref());
    }

    pub(super) fn cost_with_cache_usd(&self) -> f64 {
        self.cost_with_cache_usd
    }

    pub(super) fn cost_without_cache_usd(&self) -> f64 {
        self.cost_without_cache_usd
    }

    pub(super) fn pricing_status(&self) -> String {
        self.pricing_status.value_or_unpriced()
    }

    pub(super) fn pricing_source(&self) -> Option<String> {
        self.pricing_source.value_or_none()
    }

    pub(super) fn pricing_rate(&self) -> Option<String> {
        self.pricing_rate.value_or_none()
    }
}

impl MetadataRollup {
    fn add(&mut self, value: Option<&str>) {
        let value = value.map(str::to_string);
        if !self.seen {
            self.seen = true;
            self.value = value;
            return;
        }
        if self.value != value {
            self.mixed = true;
        }
    }

    fn value_or_unpriced(&self) -> String {
        if self.mixed {
            PRICING_MIXED.to_string()
        } else {
            self.value
                .clone()
                .unwrap_or_else(|| PRICING_UNPRICED.to_string())
        }
    }

    fn value_or_none(&self) -> Option<String> {
        if self.mixed {
            Some(PRICING_MIXED.to_string())
        } else {
            self.value.clone()
        }
    }
}

#[cfg(test)]
mod pricing_reconcile_tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn pricing_bucket_reconcile_does_not_require_usage_event() -> anyhow::Result<()> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().to_path_buf())?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        let mut conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, provider_label, model, hour_start, project_hash,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                event_count, updated_at
            ) VALUES ('codex', '', 'orphan', '2026-07-16T00:00:00Z', '',
                      0, 0, 0, 0, 0, 0, 0, '2026-07-16T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute_batch("DROP TABLE usage_event;")?;

        let tx = conn.transaction()?;
        let deleted = reconcile_pricing_buckets(&tx, &HashMap::new())?;
        tx.commit()?;

        assert_eq!(deleted, 1);
        Ok(())
    }

    #[test]
    fn pricing_slow_warning_threshold_is_one_shot() {
        let mut progress = PricingRecomputeProgress::new(
            None,
            "static-v1".to_string(),
            "static-v2".to_string(),
            100,
        );

        assert!(!progress.take_slow_warning(Duration::from_secs(29)));
        assert!(progress.take_slow_warning(Duration::from_secs(30)));
        assert!(!progress.take_slow_warning(Duration::from_secs(31)));
    }
}
