use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use tracing::info;

use super::WritePermit;
use crate::{
    domain::pricing::PRICING_UNPRICED,
    domain::pricing_catalog::PricingCatalog,
    error::{LlmusageError, Result},
};

/// Migration function signature. Each migration owns one SQLite transaction.
pub type MigrationFn = fn(&Transaction<'_>) -> Result<()>;

/// Progress event emitted around a schema migration step.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct MigrationProgress {
    /// Schema version being applied.
    pub version: u32,
    /// Stable migration name from the migration table.
    pub name: &'static str,
    /// Elapsed wall-clock time for finished events.
    pub elapsed_ms: Option<u64>,
}

/// Callback used by CLI/job callers to mirror migration progress into their UI
/// or NDJSON stream without coupling the store layer to a concrete transport.
pub type MigrationEventSink<'a> = &'a mut dyn FnMut(MigrationProgressEvent);

/// Start/finish envelope for a migration progress callback.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "phase")]
pub enum MigrationProgressEvent {
    /// A migration transaction has started.
    Started(MigrationProgress),
    /// A migration transaction has committed successfully.
    Finished(MigrationProgress),
}

/// Ordered schema migrations applied by [`Store::bootstrap`].
///
/// M0- intentionally contains only v1 baseline. Later sprint phases append real
/// schema/data migrations here; empty placeholder migrations are not allowed.
pub const MIGRATIONS: &[(u32, &str, MigrationFn)] = &[
    (1, "baseline", m_001_baseline),
    (2, "add_cache_split", m_002_add_cache_split),
    (3, "add_cost_breakdown", m_003_add_cost_breakdown),
    (4, "add_event_count_proj", m_004_add_event_count_proj),
    (5, "add_source_file", m_005_add_source_file),
    (6, "add_recent_history", m_006_add_recent_history),
    (7, "add_raw_archive", m_007_add_raw_archive),
    (8, "add_worker_lock_meta", m_008_add_worker_lock_meta),
    (9, "add_antigravity_source", m_009_add_antigravity_source),
    (10, "add_pricing_meta", m_010_add_pricing_meta),
    (11, "add_behavior_facts", m_011_add_behavior_facts),
    (
        12,
        "repair_source_sync_status_history_columns",
        m_012_repair_source_sync_status_history_columns,
    ),
    (
        13,
        "cutover_gemini_source_to_antigravity",
        m_013_cutover_gemini_source_to_antigravity,
    ),
    (14, "add_provider_label", m_014_add_provider_label),
    (
        15,
        "optimize_source_sync_cursors_and_behavior_resets",
        m_015_optimize_source_sync_cursors_and_behavior_resets,
    ),
    (
        16,
        "add_worker_lock_generation",
        m_016_add_worker_lock_generation,
    ),
    (
        17,
        "add_source_sync_parse_issues",
        m_017_add_source_sync_parse_issues,
    ),
    (
        18,
        "optimize_behavior_query_indexes",
        m_018_optimize_behavior_query_indexes,
    ),
    (
        19,
        "optimize_activity_event_cost_projection",
        m_019_optimize_activity_event_cost_projection,
    ),
    (
        20,
        "optimize_home_overview_compact_projection",
        m_020_optimize_home_overview_compact_projection,
    ),
    (
        21,
        "preset_antigravity_token_accounting",
        m_021_preset_antigravity_token_accounting,
    ),
    (
        22,
        "add_zcode_skip_watermark",
        m_022_add_zcode_skip_watermark,
    ),
    (23, "add_host_dimension", m_023_add_host_dimension),
    (
        24,
        "optimize_top_sessions_identity_order",
        m_024_optimize_top_sessions_identity_order,
    ),
    (25, "version_usage_events", m_025_version_usage_events),
];

// A persistent revision follows committed event mutations across processes and read connections.
// The nonce distinguishes newly initialized databases with the same sequence number.
fn m_025_version_usage_events(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "usage_event")? {
        return Ok(());
    }
    tx.execute_batch(
        "CREATE TABLE usage_revision (
        id INTEGER PRIMARY KEY CHECK(id = 1), database_id TEXT NOT NULL, revision INTEGER NOT NULL
    );
    INSERT INTO usage_revision VALUES (1, hex(randomblob(16)), 0);",
    )?;
    // Compare the stored values, including nullable columns, before counting an UPDATE.
    let changed: String = tx.query_row(
        r#"SELECT group_concat(printf('OLD."%w" IS NOT NEW."%w"', name, name), ' OR ')
           FROM pragma_table_info('usage_event')"#,
        [],
        |row| row.get(0),
    )?;
    let update_condition = format!("WHEN {changed}");
    for (operation, condition) in [
        ("INSERT", ""),
        ("UPDATE", update_condition.as_str()),
        ("DELETE", ""),
    ] {
        tx.execute_batch(&format!(
            "CREATE TRIGGER usage_revision_{operation} AFTER {operation} ON usage_event {condition}
            BEGIN UPDATE usage_revision SET revision = revision + 1 WHERE id = 1; END;"
        ))?;
    }
    Ok(())
}

/// Returns the newest schema version known to this binary.
pub fn latest_schema_version() -> u32 {
    MIGRATIONS
        .last()
        .map(|(version, _, _)| *version)
        .unwrap_or(0)
}

/// Reads `meta('schema_version')`.
///
/// Returns `Ok(0)` only when the meta table exists but has no `schema_version`
/// row yet (fresh database before the first migration).  Any stored value that
/// cannot be parsed as a `u32` is a hard error (`SchemaVersionCorrupt`).
pub fn read_schema_version(conn: &Connection) -> Result<u32> {
    let meta_exists = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !meta_exists {
        return Ok(0);
    }
    let raw = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    match raw {
        None => Ok(0),
        Some(ref s) => s
            .parse::<u32>()
            .map_err(|_| LlmusageError::SchemaVersionCorrupt { raw: s.clone() }),
    }
}

/// Persists the current schema version inside an active migration transaction.
pub fn write_schema_version(tx: &Transaction<'_>, version: u32) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        "#,
    )?;
    tx.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES ('schema_version', ?1)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value
        "#,
        [version.to_string()],
    )?;
    Ok(())
}

/// Applies all pending migrations, optionally emitting start/finish callbacks.
#[cfg(test)]
pub fn run_migrations_with_events(
    conn: &mut Connection,
    sink: Option<MigrationEventSink<'_>>,
) -> Result<()> {
    run_migrations_with_events_and_permit(conn, sink, None)
}

pub(crate) fn run_migrations_with_events_and_permit(
    conn: &mut Connection,
    mut sink: Option<MigrationEventSink<'_>>,
    permit: Option<&WritePermit>,
) -> Result<()> {
    let mut current = read_schema_version(conn)?;
    let latest = latest_schema_version();
    if current > latest {
        return Err(LlmusageError::SchemaTooNew {
            db_version: current,
            binary_version: latest,
        });
    }
    for (version, name, migration) in MIGRATIONS {
        if *version <= current {
            continue;
        }

        if let Some(callback) = sink.as_mut() {
            callback(MigrationProgressEvent::Started(MigrationProgress {
                version: *version,
                name,
                elapsed_ms: None,
            }));
        }
        info!(
            event_code = "store.migrations.01",
            version = *version,
            name = *name,
            "开始执行 schema migration"
        );
        let started = Instant::now();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = (|| -> Result<()> {
            if let Some(permit) = permit {
                permit.validate_in_transaction(&tx)?;
            }
            migration(&tx)?;
            write_schema_version(&tx, *version)?;
            if let Some(permit) = permit {
                permit.validate_in_transaction(&tx)?;
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                tx.commit()?;
                let elapsed_ms = elapsed_ms(started);
                if let Some(callback) = sink.as_mut() {
                    callback(MigrationProgressEvent::Finished(MigrationProgress {
                        version: *version,
                        name,
                        elapsed_ms: Some(elapsed_ms),
                    }));
                }
                info!(
                    event_code = "store.migrations.02",
                    version = *version,
                    name = *name,
                    elapsed_ms,
                    "完成 schema migration"
                );
                current = *version;
            }
            Err(source) => {
                return Err(LlmusageError::MigrationFailed {
                    version: *version,
                    name,
                    source: anyhow::Error::new(source),
                });
            }
        }
    }
    Ok(())
}

fn m_001_baseline(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS source_cursor (
            source TEXT NOT NULL,
            cursor_key TEXT NOT NULL,
            file_path TEXT,
            file_fingerprint TEXT,
            file_size INTEGER,
            file_mtime_ns INTEGER,
            tail_signature TEXT,
            inode INTEGER,
            offset INTEGER,
            last_total_json TEXT,
            last_model TEXT,
            last_time_created INTEGER,
            last_processed_ids_json TEXT,
            sqlite_status TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (source, cursor_key)
        );
        CREATE TABLE IF NOT EXISTS usage_event (
            event_key TEXT PRIMARY KEY,
            source TEXT NOT NULL,
            model TEXT NOT NULL,
            event_at TEXT NOT NULL,
            hour_start TEXT NOT NULL,
            input_tokens INTEGER NOT NULL,
            cached_input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            reasoning_output_tokens INTEGER NOT NULL,
            total_tokens INTEGER NOT NULL,
            project_hash TEXT,
            project_label TEXT,
            project_ref TEXT,
            path_hash TEXT,
            session_id TEXT,
            session_label TEXT,
            source_path_hash TEXT,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS usage_bucket_30m (
            source TEXT NOT NULL,
            model TEXT NOT NULL,
            hour_start TEXT NOT NULL,
            project_hash TEXT NOT NULL DEFAULT '',
            project_label TEXT,
            project_ref TEXT,
            input_tokens INTEGER NOT NULL,
            cached_input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            reasoning_output_tokens INTEGER NOT NULL,
            total_tokens INTEGER NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (source, model, hour_start, project_hash)
        );
        CREATE TABLE IF NOT EXISTS project_dim (
            project_hash TEXT PRIMARY KEY,
            project_label TEXT NOT NULL,
            project_ref TEXT,
            repo_root_hash TEXT NOT NULL,
            path_hash TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS integration_install (
            source TEXT PRIMARY KEY,
            install_type TEXT NOT NULL,
            status TEXT NOT NULL,
            config_path TEXT,
            backup_path TEXT,
            details_json TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS run_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            command TEXT NOT NULL,
            status TEXT NOT NULL,
            summary TEXT,
            error TEXT,
            started_at TEXT NOT NULL,
            finished_at TEXT,
            duration_ms INTEGER
        );
        CREATE TABLE IF NOT EXISTS trigger_state (
            source TEXT PRIMARY KEY,
            last_signal_at TEXT NOT NULL,
            trigger TEXT NOT NULL,
            last_worker_started_at TEXT,
            last_worker_finished_at TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS worker_lock (
            lock_name TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL,
            lease_expires_at TEXT NOT NULL,
            holder_pid INTEGER,
            holder_kind TEXT,
            acquired_at TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS source_sync_status (
            source TEXT PRIMARY KEY,
            files_processed INTEGER NOT NULL,
            changed_files INTEGER NOT NULL,
            bytes_scanned INTEGER NOT NULL,
            events_seen INTEGER NOT NULL,
            events_replayed INTEGER NOT NULL,
            events_inserted INTEGER NOT NULL,
            stored_events INTEGER NOT NULL DEFAULT 0,
            parse_ms INTEGER NOT NULL,
            write_ms INTEGER NOT NULL,
            lock_wait_ms INTEGER NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_usage_bucket_30m_hour_start
            ON usage_bucket_30m(hour_start);
        CREATE INDEX IF NOT EXISTS idx_usage_event_source_event_at
            ON usage_event(source, event_at);
        CREATE INDEX IF NOT EXISTS idx_usage_event_source_event_key
            ON usage_event(source, event_key);
        "#,
    )?;
    ensure_column(tx, "source_cursor", "file_fingerprint", "TEXT")?;
    ensure_column(tx, "source_cursor", "file_size", "INTEGER")?;
    ensure_column(tx, "source_cursor", "file_mtime_ns", "INTEGER")?;
    ensure_column(tx, "source_cursor", "tail_signature", "TEXT")?;
    ensure_column(tx, "usage_event", "session_id", "TEXT")?;
    ensure_column(tx, "usage_event", "session_label", "TEXT")?;
    ensure_column(tx, "usage_event", "source_path_hash", "TEXT")?;
    ensure_column(tx, "run_log", "duration_ms", "INTEGER")?;
    tx.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_usage_event_session
            ON usage_event(source, session_id, event_at);
        "#,
    )?;
    Ok(())
}

fn m_002_add_cache_split(tx: &Transaction<'_>) -> Result<()> {
    rename_column_if_exists(
        tx,
        "usage_event",
        "cached_input_tokens",
        "cache_read_tokens",
    )?;
    rename_column_if_exists(
        tx,
        "usage_bucket_30m",
        "cached_input_tokens",
        "cache_read_tokens",
    )?;
    ensure_column(
        tx,
        "usage_event",
        "cache_creation_tokens",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(
        tx,
        "usage_bucket_30m",
        "cache_creation_tokens",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    Ok(())
}

fn m_003_add_cost_breakdown(tx: &Transaction<'_>) -> Result<()> {
    for table in ["usage_event", "usage_bucket_30m"] {
        ensure_column(
            tx,
            table,
            "cost_with_cache_usd",
            "REAL NOT NULL DEFAULT 0.0",
        )?;
        ensure_column(
            tx,
            table,
            "cost_without_cache_usd",
            "REAL NOT NULL DEFAULT 0.0",
        )?;
        ensure_column(
            tx,
            table,
            "pricing_status",
            &format!("TEXT NOT NULL DEFAULT '{PRICING_UNPRICED}'"),
        )?;
        ensure_column(tx, table, "pricing_source", "TEXT")?;
        ensure_column(tx, table, "pricing_rate", "TEXT")?;
    }
    Ok(())
}

fn m_004_add_event_count_proj(tx: &Transaction<'_>) -> Result<()> {
    ensure_column(tx, "usage_event", "project_path", "TEXT")?;
    ensure_column(
        tx,
        "usage_bucket_30m",
        "event_count",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    tx.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_usage_event_source_path_hash
            ON usage_event(source, source_path_hash);
        CREATE TEMP TABLE IF NOT EXISTS temp.llmusage_event_count_backfill (
            source TEXT NOT NULL,
            model TEXT NOT NULL,
            hour_start TEXT NOT NULL,
            project_hash TEXT NOT NULL,
            event_count INTEGER NOT NULL,
            PRIMARY KEY (source, model, hour_start, project_hash)
        ) WITHOUT ROWID;
        DELETE FROM temp.llmusage_event_count_backfill;
        INSERT INTO temp.llmusage_event_count_backfill(
            source, model, hour_start, project_hash, event_count
        )
        SELECT
            source,
            model,
            hour_start,
            COALESCE(project_hash, '') AS project_hash,
            COUNT(*) AS event_count
        FROM usage_event
        GROUP BY source, model, hour_start, COALESCE(project_hash, '');
        UPDATE usage_bucket_30m
        SET event_count = COALESCE((
            SELECT counts.event_count
            FROM temp.llmusage_event_count_backfill counts
            WHERE counts.source = usage_bucket_30m.source
              AND counts.model = usage_bucket_30m.model
              AND counts.hour_start = usage_bucket_30m.hour_start
              AND counts.project_hash = usage_bucket_30m.project_hash
        ), 0)
        WHERE event_count = 0;
        DROP TABLE temp.llmusage_event_count_backfill;
        "#,
    )?;
    Ok(())
}

fn m_005_add_source_file(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS source_file (
            source TEXT NOT NULL,
            file_path TEXT NOT NULL,
            state TEXT NOT NULL,
            last_seen_at TEXT,
            last_state_change_at TEXT NOT NULL,
            PRIMARY KEY (source, file_path)
        );
        CREATE INDEX IF NOT EXISTS idx_source_file_source_state
            ON source_file(source, state);
        "#,
    )?;
    Ok(())
}

fn m_006_add_recent_history(tx: &Transaction<'_>) -> Result<()> {
    ensure_column(tx, "source_sync_status", "recent_completed_at", "TEXT")?;
    ensure_column(tx, "source_sync_status", "history_completed_at", "TEXT")?;
    ensure_column(
        tx,
        "source_sync_status",
        "stored_events",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    Ok(())
}

/// D11 / F1.5: opt-in raw archive surface.
///
/// Creates the `usage_event_raw` side table and seeds the
/// `meta('raw_archive_enabled', '0')` flag so [`Store::raw_archive_enabled`]
/// returns false on freshly bootstrapped databases. Existing rows in the meta
/// table are left untouched, which preserves the user's previous opt-in choice
/// across schema upgrades.
fn m_007_add_raw_archive(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS usage_event_raw (
            event_key TEXT PRIMARY KEY,
            raw_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )?;
    tx.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES ('raw_archive_enabled', '0')
        ON CONFLICT(key) DO NOTHING
        "#,
        [],
    )?;
    Ok(())
}

fn m_008_add_worker_lock_meta(tx: &Transaction<'_>) -> Result<()> {
    if table_exists(tx, "worker_lease")? && !table_exists(tx, "worker_lock")? {
        tx.execute_batch("ALTER TABLE worker_lease RENAME TO worker_lock;")?;
    }
    if !table_exists(tx, "worker_lock")? {
        tx.execute_batch(
            r#"
            CREATE TABLE worker_lock (
                lock_name TEXT PRIMARY KEY,
                owner_id TEXT NOT NULL,
                lease_expires_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            "#,
        )?;
    }
    ensure_column(tx, "worker_lock", "holder_pid", "INTEGER")?;
    ensure_column(tx, "worker_lock", "holder_kind", "TEXT")?;
    ensure_column(tx, "worker_lock", "acquired_at", "TEXT")?;
    if table_exists(tx, "worker_lease")? {
        tx.execute_batch(
            r#"
            INSERT OR IGNORE INTO worker_lock(lock_name, owner_id, lease_expires_at, updated_at)
            SELECT lock_name, owner_id, lease_expires_at, updated_at
            FROM worker_lease;
            DROP TABLE worker_lease;
            "#,
        )?;
    }
    tx.execute_batch(
        r#"
        UPDATE worker_lock
        SET holder_pid = COALESCE(holder_pid, 0),
            holder_kind = COALESCE(holder_kind, 'unknown'),
            acquired_at = COALESCE(acquired_at, updated_at)
        "#,
    )?;
    Ok(())
}

fn m_009_add_antigravity_source(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES ('source.antigravity.enabled', '1')
        ON CONFLICT(key) DO NOTHING
        "#,
        [],
    )?;
    Ok(())
}

fn m_010_add_pricing_meta(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES ('pricing_catalog_version', ?1)
        ON CONFLICT(key) DO NOTHING
        "#,
        [PricingCatalog::embedded().version.as_str()],
    )?;
    Ok(())
}

fn m_013_cutover_gemini_source_to_antigravity(tx: &Transaction<'_>) -> Result<()> {
    for table in [
        "usage_event",
        "usage_bucket_30m",
        "source_cursor",
        "source_file",
        "source_sync_status",
        "integration_install",
        "trigger_state",
        "usage_turn",
        "usage_tool_call",
    ] {
        if table_exists(tx, table)? && table_has_column(tx, table, "source")? {
            tx.execute(
                &format!("UPDATE {table} SET source = 'antigravity' WHERE source = 'gemini'"),
                [],
            )?;
        }
    }

    tx.execute_batch(
        r#"
        INSERT INTO meta(key, value)
        SELECT 'source.antigravity.enabled', value
        FROM meta
        WHERE key = 'source.gemini.enabled'
        ON CONFLICT(key) DO UPDATE SET value = excluded.value;

        INSERT INTO meta(key, value)
        VALUES ('source.antigravity.enabled', '1')
        ON CONFLICT(key) DO NOTHING;

        DELETE FROM meta WHERE key = 'source.gemini.enabled';
        "#,
    )?;
    Ok(())
}

fn m_014_add_provider_label(tx: &Transaction<'_>) -> Result<()> {
    if table_exists(tx, "usage_event")? {
        ensure_column(
            tx,
            "usage_event",
            "provider_label",
            "TEXT NOT NULL DEFAULT ''",
        )?;
    }

    if !table_exists(tx, "usage_bucket_30m")? {
        return Ok(());
    }

    tx.execute_batch(&format!(
        r#"
        CREATE TABLE usage_bucket_30m__v14 (
            source TEXT NOT NULL,
            provider_label TEXT NOT NULL DEFAULT '',
            model TEXT NOT NULL,
            hour_start TEXT NOT NULL,
            project_hash TEXT NOT NULL DEFAULT '',
            project_label TEXT,
            project_ref TEXT,
            input_tokens INTEGER NOT NULL,
            cache_read_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            reasoning_output_tokens INTEGER NOT NULL,
            total_tokens INTEGER NOT NULL,
            updated_at TEXT NOT NULL,
            cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
            cost_with_cache_usd REAL NOT NULL DEFAULT 0.0,
            cost_without_cache_usd REAL NOT NULL DEFAULT 0.0,
            pricing_status TEXT NOT NULL DEFAULT '{PRICING_UNPRICED}',
            pricing_source TEXT,
            pricing_rate TEXT,
            event_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (source, provider_label, model, hour_start, project_hash)
        );
        INSERT INTO usage_bucket_30m__v14 (
            source, provider_label, model, hour_start, project_hash, project_label, project_ref,
            input_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens, total_tokens,
            updated_at, cache_creation_tokens, cost_with_cache_usd, cost_without_cache_usd,
            pricing_status, pricing_source, pricing_rate, event_count
        )
        SELECT
            source, '', model, hour_start, project_hash, project_label, project_ref,
            input_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens, total_tokens,
            updated_at, cache_creation_tokens, cost_with_cache_usd, cost_without_cache_usd,
            pricing_status, pricing_source, pricing_rate, event_count
        FROM usage_bucket_30m;
        DROP TABLE usage_bucket_30m;
        ALTER TABLE usage_bucket_30m__v14 RENAME TO usage_bucket_30m;
        CREATE INDEX IF NOT EXISTS idx_usage_bucket_30m_hour_start
            ON usage_bucket_30m(hour_start);
        "#
    ))?;
    Ok(())
}

fn m_011_add_behavior_facts(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS usage_turn (
            turn_key TEXT PRIMARY KEY,
            source TEXT NOT NULL,
            session_id TEXT,
            source_path_hash TEXT,
            project_hash TEXT,
            primary_model TEXT NOT NULL,
            started_at TEXT NOT NULL,
            category TEXT NOT NULL,
            has_edits INTEGER NOT NULL DEFAULT 0,
            retries INTEGER NOT NULL DEFAULT 0,
            one_shot INTEGER NOT NULL DEFAULT 0,
            call_count INTEGER NOT NULL DEFAULT 0,
            input_tokens INTEGER NOT NULL DEFAULT 0,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0,
            cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
            output_tokens INTEGER NOT NULL DEFAULT 0,
            reasoning_output_tokens INTEGER NOT NULL DEFAULT 0,
            total_tokens INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS usage_tool_call (
            tool_call_key TEXT PRIMARY KEY,
            turn_key TEXT,
            event_key TEXT,
            source TEXT NOT NULL,
            session_id TEXT,
            source_path_hash TEXT,
            project_hash TEXT,
            model TEXT,
            occurred_at TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            tool_kind TEXT NOT NULL,
            mcp_server TEXT,
            mcp_tool TEXT,
            input_fingerprint TEXT,
            safe_preview TEXT,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_usage_turn_source_started
            ON usage_turn(source, started_at);
        CREATE INDEX IF NOT EXISTS idx_usage_turn_category_started
            ON usage_turn(category, started_at);
        CREATE INDEX IF NOT EXISTS idx_usage_turn_model_started
            ON usage_turn(primary_model, started_at);
        CREATE INDEX IF NOT EXISTS idx_usage_turn_event_key_expr
            ON usage_turn(substr(turn_key, 6));
        CREATE INDEX IF NOT EXISTS idx_usage_tool_call_source_occurred
            ON usage_tool_call(source, occurred_at);
        CREATE INDEX IF NOT EXISTS idx_usage_tool_call_kind_name
            ON usage_tool_call(tool_kind, tool_name);
        CREATE INDEX IF NOT EXISTS idx_usage_tool_call_turn
            ON usage_tool_call(turn_key);
        "#,
    )?;
    Ok(())
}

fn m_012_repair_source_sync_status_history_columns(tx: &Transaction<'_>) -> Result<()> {
    ensure_column(tx, "source_sync_status", "recent_completed_at", "TEXT")?;
    ensure_column(tx, "source_sync_status", "history_completed_at", "TEXT")?;
    ensure_column(
        tx,
        "source_sync_status",
        "stored_events",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    Ok(())
}

fn m_015_optimize_source_sync_cursors_and_behavior_resets(tx: &Transaction<'_>) -> Result<()> {
    if table_exists(tx, "source_cursor")? {
        ensure_column(
            tx,
            "source_cursor",
            "last_part_rowid",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if table_exists(tx, "usage_turn")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_turn_source_path_hash
                ON usage_turn(source, source_path_hash);
            "#,
        )?;
    }
    if table_exists(tx, "usage_tool_call")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_tool_call_source_path_hash
                ON usage_tool_call(source, source_path_hash);
            "#,
        )?;
    }
    Ok(())
}

/// Migration v16 — add `generation` column to `worker_lock` for fencing.
///
/// The generation counter is incremented on every new acquisition.  The
/// heartbeat refresh matches on `owner_id AND generation`, so a stale holder
/// whose lease was stolen by a new owner gets 0 rows affected instead of
/// silently succeeding (CONC-001).
fn m_016_add_worker_lock_generation(tx: &Transaction<'_>) -> Result<()> {
    // Drifted databases may not have `worker_lock` yet (it is created by an
    // earlier migration that a partially-applied schema can be missing). The
    // fencing column is only meaningful once the table exists; a later
    // bootstrap creates it with `generation` already in the definition.
    if !table_exists(tx, "worker_lock")? {
        return Ok(());
    }
    ensure_column(
        tx,
        "worker_lock",
        "generation",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    Ok(())
}

/// Migration v17 — persist bounded, privacy-safe JSONL issue diagnostics.
fn m_017_add_source_sync_parse_issues(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "source_sync_status")? {
        return Ok(());
    }
    ensure_column(
        tx,
        "source_sync_status",
        "parse_issues_json",
        "TEXT NOT NULL DEFAULT '{\"malformed_lines\":0,\"oversized_lines\":0,\"samples\":[]}'",
    )?;
    Ok(())
}

/// Migration v18 — add the range and attribution indexes used by Behavior reads.
fn m_018_optimize_behavior_query_indexes(tx: &Transaction<'_>) -> Result<()> {
    if table_exists(tx, "usage_event")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_event_event_at
                ON usage_event(event_at);
            "#,
        )?;
    }
    if table_exists(tx, "usage_turn")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_turn_started_at
                ON usage_turn(started_at);
            CREATE INDEX IF NOT EXISTS idx_usage_turn_session_id
                ON usage_turn(session_id);
            CREATE INDEX IF NOT EXISTS idx_usage_turn_event_key_expr
                ON usage_turn(substr(turn_key, 6));
            "#,
        )?;
    }
    if table_exists(tx, "usage_tool_call")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_tool_call_event_key
                ON usage_tool_call(event_key);
            CREATE INDEX IF NOT EXISTS idx_usage_tool_call_occurred_at
                ON usage_tool_call(occurred_at);
            CREATE INDEX IF NOT EXISTS idx_usage_tool_call_model_occurred
                ON usage_tool_call(model, occurred_at);
            "#,
        )?;
    }
    Ok(())
}

/// Migration v19 — cover the full Activity event-cost projection.
fn m_019_optimize_activity_event_cost_projection(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "usage_event")? {
        return Ok(());
    }
    tx.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_usage_event_activity_cost
            ON usage_event(event_key, cost_with_cache_usd);
        "#,
    )?;
    Ok(())
}

/// Migration v20 — cover the compact home overview event projection.
fn m_020_optimize_home_overview_compact_projection(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "usage_event")? {
        return Ok(());
    }
    tx.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_usage_event_home_compact_cover
            ON usage_event(
                event_at,
                source,
                model,
                project_hash,
                COALESCE(NULLIF(session_id, ''), NULLIF(source_path_hash, ''), event_key),
                input_tokens,
                cache_creation_tokens,
                cache_read_tokens,
                total_tokens,
                cost_with_cache_usd
            );
        "#,
    )?;
    Ok(())
}

/// Migration v22 — persist ZCode unfinished-row skip watermark columns.
///
/// These columns are owned by `ZcodeCursor` only. File-backed sources and
/// OpenCode continue to ignore them. They must not reuse
/// `last_processed_ids_json` or `last_total_json`.
fn m_022_add_zcode_skip_watermark(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "source_cursor")? {
        return Ok(());
    }
    ensure_column(
        tx,
        "source_cursor",
        "last_skipped_at",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(tx, "source_cursor", "last_skipped_ids_json", "TEXT")?;
    Ok(())
}

fn m_023_add_host_dimension(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        r#"
        CREATE TABLE host (
            host_id           TEXT PRIMARY KEY,
            label             TEXT NOT NULL UNIQUE,
            transport         TEXT NOT NULL CHECK(transport IN ('local','ssh')),
            ssh_target        TEXT,
            command           TEXT NOT NULL DEFAULT 'llmusage',
            added_at          TEXT NOT NULL,
            last_contacted_at TEXT,
            last_error        TEXT,
            import_watermark  TEXT
        );
        "#,
    )?;
    tx.execute(
        r#"
        INSERT INTO host(host_id, label, transport, command, added_at)
        VALUES ('local', 'local', 'local', 'llmusage', ?1)
        "#,
        [crate::util::now_utc()],
    )?;

    const HOST_ID_COLUMN: &str = "TEXT NOT NULL DEFAULT 'local'";
    for table in [
        "usage_event",
        "usage_turn",
        "usage_tool_call",
        "usage_bucket_30m",
        "source_file",
        "source_cursor",
        "source_sync_status",
    ] {
        if table_exists(tx, table)? {
            ensure_column(tx, table, "host_id", HOST_ID_COLUMN)?;
        }
    }

    if table_exists(tx, "usage_event_raw")? {
        tx.execute(
            "UPDATE usage_event_raw SET event_key = 'local:' || event_key",
            [],
        )?;
    }
    if table_exists(tx, "usage_event")? {
        tx.execute(
            "UPDATE usage_event SET event_key = 'local:' || event_key",
            [],
        )?;
    }
    if table_exists(tx, "usage_turn")? {
        tx.execute(
            "UPDATE usage_turn SET turn_key = 'turn:local:' || substr(turn_key, 6)",
            [],
        )?;
    }
    if table_exists(tx, "usage_tool_call")? {
        tx.execute(
            r#"
            UPDATE usage_tool_call SET
                event_key = 'local:' || event_key,
                turn_key  = 'turn:local:' || substr(turn_key, 6)
            WHERE event_key IS NOT NULL OR turn_key IS NOT NULL
            "#,
            [],
        )?;
        tx.execute(
            r#"
            UPDATE usage_tool_call SET
                tool_call_key = 'tool:' || source || ':local:'
                             || substr(tool_call_key, length('tool:' || source || ':') + 1)
            "#,
            [],
        )?;
    }

    if table_exists(tx, "usage_bucket_30m")? {
        tx.execute_batch(&format!(
            r#"
            CREATE TABLE usage_bucket_30m__v23 (
                host_id TEXT NOT NULL DEFAULT 'local',
                source TEXT NOT NULL,
                provider_label TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL,
                hour_start TEXT NOT NULL,
                project_hash TEXT NOT NULL DEFAULT '',
                project_label TEXT,
                project_ref TEXT,
                input_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_output_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                updated_at TEXT NOT NULL,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                cost_with_cache_usd REAL NOT NULL DEFAULT 0.0,
                cost_without_cache_usd REAL NOT NULL DEFAULT 0.0,
                pricing_status TEXT NOT NULL DEFAULT '{PRICING_UNPRICED}',
                pricing_source TEXT,
                pricing_rate TEXT,
                event_count INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (host_id, source, provider_label, model, hour_start, project_hash)
            );
            INSERT INTO usage_bucket_30m__v23 (
                host_id, source, provider_label, model, hour_start, project_hash,
                project_label, project_ref, input_tokens, cache_read_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, updated_at, cache_creation_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                pricing_rate, event_count
            )
            SELECT
                host_id, source, provider_label, model, hour_start, project_hash,
                project_label, project_ref, input_tokens, cache_read_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, updated_at, cache_creation_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                pricing_rate, event_count
            FROM usage_bucket_30m;
            DROP TABLE usage_bucket_30m;
            ALTER TABLE usage_bucket_30m__v23 RENAME TO usage_bucket_30m;
            CREATE INDEX IF NOT EXISTS idx_usage_bucket_30m_hour_start
                ON usage_bucket_30m(hour_start);
            "#
        ))?;
    }

    if table_exists(tx, "source_file")? {
        tx.execute_batch(
            r#"
            CREATE TABLE source_file__v23 (
                host_id TEXT NOT NULL DEFAULT 'local',
                source TEXT NOT NULL,
                file_path TEXT NOT NULL,
                state TEXT NOT NULL,
                last_seen_at TEXT,
                last_state_change_at TEXT NOT NULL,
                PRIMARY KEY (host_id, source, file_path)
            );
            INSERT INTO source_file__v23 (
                host_id, source, file_path, state, last_seen_at, last_state_change_at
            )
            SELECT host_id, source, file_path, state, last_seen_at, last_state_change_at
            FROM source_file;
            DROP TABLE source_file;
            ALTER TABLE source_file__v23 RENAME TO source_file;
            CREATE INDEX IF NOT EXISTS idx_source_file_source_state
                ON source_file(source, state);
            CREATE INDEX IF NOT EXISTS idx_source_file_host_source_state
                ON source_file(host_id, source, state);
            "#,
        )?;
    }

    if table_exists(tx, "source_cursor")? {
        tx.execute_batch(
            r#"
            CREATE TABLE source_cursor__v23 (
                host_id TEXT NOT NULL DEFAULT 'local',
                source TEXT NOT NULL,
                cursor_key TEXT NOT NULL,
                file_path TEXT,
                file_fingerprint TEXT,
                file_size INTEGER,
                file_mtime_ns INTEGER,
                tail_signature TEXT,
                inode INTEGER,
                offset INTEGER,
                last_total_json TEXT,
                last_model TEXT,
                last_time_created INTEGER,
                last_processed_ids_json TEXT,
                sqlite_status TEXT,
                updated_at TEXT NOT NULL,
                last_part_rowid INTEGER NOT NULL DEFAULT 0,
                last_skipped_at INTEGER NOT NULL DEFAULT 0,
                last_skipped_ids_json TEXT,
                PRIMARY KEY (host_id, source, cursor_key)
            );
            INSERT INTO source_cursor__v23 (
                host_id, source, cursor_key, file_path, file_fingerprint, file_size,
                file_mtime_ns, tail_signature, inode, offset, last_total_json, last_model,
                last_time_created, last_processed_ids_json, sqlite_status, updated_at,
                last_part_rowid, last_skipped_at, last_skipped_ids_json
            )
            SELECT
                host_id, source, cursor_key, file_path, file_fingerprint, file_size,
                file_mtime_ns, tail_signature, inode, offset, last_total_json, last_model,
                last_time_created, last_processed_ids_json, sqlite_status, updated_at,
                last_part_rowid, last_skipped_at, last_skipped_ids_json
            FROM source_cursor;
            DROP TABLE source_cursor;
            ALTER TABLE source_cursor__v23 RENAME TO source_cursor;
            "#,
        )?;
    }

    if table_exists(tx, "source_sync_status")? {
        tx.execute_batch(
            r#"
            CREATE TABLE source_sync_status__v23 (
                host_id TEXT NOT NULL DEFAULT 'local',
                source TEXT NOT NULL,
                files_processed INTEGER NOT NULL,
                changed_files INTEGER NOT NULL,
                bytes_scanned INTEGER NOT NULL,
                events_seen INTEGER NOT NULL,
                events_replayed INTEGER NOT NULL,
                events_inserted INTEGER NOT NULL,
                stored_events INTEGER NOT NULL DEFAULT 0,
                parse_ms INTEGER NOT NULL,
                write_ms INTEGER NOT NULL,
                lock_wait_ms INTEGER NOT NULL,
                updated_at TEXT NOT NULL,
                recent_completed_at TEXT,
                history_completed_at TEXT,
                parse_issues_json TEXT NOT NULL DEFAULT '{"malformed_lines":0,"oversized_lines":0,"samples":[]}',
                PRIMARY KEY (host_id, source)
            );
            INSERT INTO source_sync_status__v23 (
                host_id, source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at, recent_completed_at,
                history_completed_at, parse_issues_json
            )
            SELECT
                host_id, source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at, recent_completed_at,
                history_completed_at, parse_issues_json
            FROM source_sync_status;
            DROP TABLE source_sync_status;
            ALTER TABLE source_sync_status__v23 RENAME TO source_sync_status;
            "#,
        )?;
    }

    if table_exists(tx, "usage_event")? {
        tx.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_usage_event_host_source_event_at
                ON usage_event(host_id, source, event_at);
            "#,
        )?;
    }
    Ok(())
}

const TOP_SESSIONS_COVER_INDEX: &str = "idx_usage_event_top_sessions_cover";
const TOP_SESSIONS_COVER_INDEX_SQL: &str = r#"
    CREATE INDEX idx_usage_event_top_sessions_cover ON usage_event(
        (CASE
            WHEN trim(COALESCE(session_id, '')) <> ''
                THEN source || ':' || trim(session_id)
            WHEN source_path_hash IS NOT NULL
                THEN source || ':' || source_path_hash
            WHEN source IN ('codex', 'claude')
                AND instr(substr(event_key, instr(event_key, ':') + 1), ':') > 0
                AND instr(
                    substr(
                        substr(event_key, instr(event_key, ':') + 1),
                        instr(substr(event_key, instr(event_key, ':') + 1), ':') + 1
                    ),
                    ':'
                ) > 0
                THEN source || ':' || substr(
                    substr(event_key, instr(event_key, ':') + 1),
                    1,
                    instr(substr(event_key, instr(event_key, ':') + 1), ':')
                        + instr(
                            substr(
                                substr(event_key, instr(event_key, ':') + 1),
                                instr(substr(event_key, instr(event_key, ':') + 1), ':') + 1
                            ),
                            ':'
                        ) - 1
                )
            ELSE event_key
        END),
        event_at,
        session_label,
        project_label,
        source,
        total_tokens,
        output_tokens,
        reasoning_output_tokens,
        cost_with_cache_usd,
        model,
        project_hash,
        host_id
    );
"#;

/// Migration v24 — cover the exact event projection used by Top Sessions.
///
/// Replacing an existing same-name index is intentional: some v23 databases
/// may contain an experimental or drifted definition. SQLite DDL is
/// transactional, so the previous index is restored if creating the canonical
/// definition fails.
fn m_024_optimize_top_sessions_identity_order(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "usage_event")? {
        return Ok(());
    }
    tx.execute_batch(&format!(
        "DROP INDEX IF EXISTS {TOP_SESSIONS_COVER_INDEX};\n{TOP_SESSIONS_COVER_INDEX_SQL}"
    ))?;
    Ok(())
}

/// Migration v21 — preset the Antigravity token-accounting marker.
///
/// Antigravity is being flipped from a parserless `historical_only` source to
/// a parser-backed passive source. Its hook-era rows predate the current
/// contract but carry no `source_path_hash` attribution, so the automatic
/// legacy-repair paths (unbounded sync, serve startup) would reset the source
/// and delete unreconstructable history the moment a parser registers. This
/// migration therefore preset version 2 when it was introduced. Keep that
/// historical value fixed: a later parser contract must not certify old rows
/// during bootstrap. Version 3 requires explicit staged repair, which retains
/// unattributed hook history instead of deleting it.
fn m_021_preset_antigravity_token_accounting(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES ('token_accounting_version.antigravity', ?1)
        ON CONFLICT(key) DO NOTHING
        "#,
        [2_u32.to_string()],
    )?;
    Ok(())
}

fn ensure_column(tx: &Transaction<'_>, table: &str, column: &str, definition: &str) -> Result<()> {
    if table_has_column(tx, table, column)? {
        return Ok(());
    }

    tx.execute(
        &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
        [],
    )?;
    Ok(())
}

fn rename_column_if_exists(
    tx: &Transaction<'_>,
    table: &str,
    old_column: &str,
    new_column: &str,
) -> Result<()> {
    if table_has_column(tx, table, new_column)? {
        return Ok(());
    }
    if !table_has_column(tx, table, old_column)? {
        return Ok(());
    }
    tx.execute(
        &format!("ALTER TABLE {table} RENAME COLUMN {old_column} TO {new_column}"),
        [],
    )?;
    Ok(())
}

fn table_has_column(tx: &Transaction<'_>, table: &str, column: &str) -> Result<bool> {
    let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let existing = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(existing.iter().any(|item| item == column))
}

fn table_exists(tx: &Transaction<'_>, table: &str) -> Result<bool> {
    let exists = tx.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name = ?1",
        [table],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(exists > 0)
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

#[cfg(test)]
pub(crate) fn run_migrations_for_test(
    conn: &mut Connection,
    migrations: &[(u32, &'static str, MigrationFn)],
) -> Result<()> {
    run_migrations_for_test_with_events(conn, migrations, None)
}

#[cfg(test)]
pub(crate) fn run_migrations_for_test_with_events(
    conn: &mut Connection,
    migrations: &[(u32, &'static str, MigrationFn)],
    mut sink: Option<MigrationEventSink<'_>>,
) -> Result<()> {
    let mut current = read_schema_version(conn)?;
    for (version, name, migration) in migrations {
        if *version <= current {
            continue;
        }
        if let Some(callback) = sink.as_mut() {
            callback(MigrationProgressEvent::Started(MigrationProgress {
                version: *version,
                name,
                elapsed_ms: None,
            }));
        }
        let started = Instant::now();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = (|| -> Result<()> {
            // Isolated migration tests may start at vN without running the
            // baseline first. Seed the same meta surface the real ordered
            // runner would already have established.
            write_schema_version(&tx, current)?;
            migration(&tx)?;
            write_schema_version(&tx, *version)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                tx.commit()?;
                if let Some(callback) = sink.as_mut() {
                    callback(MigrationProgressEvent::Finished(MigrationProgress {
                        version: *version,
                        name,
                        elapsed_ms: Some(elapsed_ms(started)),
                    }));
                }
                current = *version;
            }
            Err(source) => {
                return Err(LlmusageError::MigrationFailed {
                    version: *version,
                    name,
                    source: anyhow::Error::new(source),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pragma_columns(conn: &Connection, table: &str) -> anyhow::Result<Vec<String>> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn create_marker(tx: &Transaction<'_>) -> Result<()> {
        tx.execute_batch("CREATE TABLE marker(id INTEGER PRIMARY KEY);")?;
        Ok(())
    }

    fn fail_after_create(tx: &Transaction<'_>) -> Result<()> {
        tx.execute_batch("CREATE TABLE rolled_back(id INTEGER PRIMARY KEY);")?;
        Err(std::io::Error::other("forced migration failure").into())
    }

    #[test]
    fn migrations_run_in_order_v0_to_latest() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &[(1, "marker", create_marker)])?;
        assert_eq!(read_schema_version(&conn)?, 1);
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='marker'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn migration_idempotent_when_already_at_latest() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &[(1, "marker", create_marker)])?;
        run_migrations_for_test(&mut conn, &[(1, "marker", create_marker)])?;
        assert_eq!(read_schema_version(&conn)?, 1);
        Ok(())
    }

    #[test]
    fn migration_failure_rolls_back_transaction() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        let err = run_migrations_for_test(&mut conn, &[(1, "boom", fail_after_create)])
            .expect_err("migration should fail");
        assert!(matches!(
            err,
            LlmusageError::MigrationFailed { version: 1, .. }
        ));
        assert_eq!(read_schema_version(&conn)?, 0);
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='rolled_back'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 0);
        Ok(())
    }

    /// DATA-004: a `schema_version` value that is not a valid `u32` must be a
    /// hard error, not silently treated as v0 (which would re-run every
    /// migration against an already-populated database).
    #[test]
    fn malformed_schema_version_is_hard_error() -> anyhow::Result<()> {
        for bad in ["not-a-number", "", "1.5", "-3", "9999999999999999999999"] {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
                [bad],
            )?;

            let err = read_schema_version(&conn)
                .expect_err("malformed schema_version must be rejected, not coerced to 0");
            assert!(
                matches!(err, LlmusageError::SchemaVersionCorrupt { .. }),
                "expected SchemaVersionCorrupt for {bad:?}, got {err:?}"
            );
        }
        Ok(())
    }

    /// DATA-004: a database written by a newer binary must fail fast rather
    /// than skipping every migration and continuing to read/write.
    #[test]
    fn future_schema_version_fails_fast() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        let future = latest_schema_version() + 7;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        conn.execute(
            "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
            [future.to_string()],
        )?;

        let err = run_migrations_with_events(&mut conn, None)
            .expect_err("a future schema version must be rejected");
        match err {
            LlmusageError::SchemaTooNew {
                db_version,
                binary_version,
            } => {
                assert_eq!(db_version, future);
                assert_eq!(binary_version, latest_schema_version());
            }
            other => panic!("expected SchemaTooNew, got {other:?}"),
        }
        Ok(())
    }

    /// A fresh database (meta table present, no schema_version row) still
    /// reports v0 — the normal upgrade path must not regress.
    #[test]
    fn missing_schema_version_still_reads_as_zero() -> anyhow::Result<()> {
        let conn = Connection::open_in_memory()?;
        assert_eq!(read_schema_version(&conn)?, 0);
        let meta_exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
            [],
            |row| row.get(0),
        )?;
        assert!(!meta_exists, "schema inspection must remain read-only");
        Ok(())
    }

    /// Validates D8/F1.2: migration v2 renames `cached_input_tokens` to
    /// `cache_read_tokens` on both `usage_event` and `usage_bucket_30m`,
    /// adds a non-null `cache_creation_tokens` column with default 0, and
    /// preserves all values written by 0.4.x bootstrap.
    #[test]
    fn migration_v2_renames_cached_input_to_cache_read_preserving_data() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &[(1, "baseline", m_001_baseline)])?;

        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cached_input_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, created_at
            )
            VALUES ('k1', 'codex', 'gpt-5', '2026-05-01T00:00:00Z',
                    '2026-05-01T00:00:00Z', 10, 5, 8, 0, 23,
                    '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash,
                input_tokens, cached_input_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, updated_at
            )
            VALUES ('codex', 'gpt-5', '2026-05-01T00:00:00Z', '',
                    10, 5, 8, 0, 23, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;

        run_migrations_for_test(&mut conn, &[(2, "add_cache_split", m_002_add_cache_split)])?;

        let (event_read, event_creation): (i64, i64) = conn.query_row(
            "SELECT cache_read_tokens, cache_creation_tokens FROM usage_event WHERE event_key='k1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(event_read, 5);
        assert_eq!(event_creation, 0);

        let (bucket_read, bucket_creation): (i64, i64) = conn.query_row(
            r#"
            SELECT cache_read_tokens, cache_creation_tokens FROM usage_bucket_30m
            WHERE source='codex' AND model='gpt-5' AND hour_start='2026-05-01T00:00:00Z'
            "#,
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(bucket_read, 5);
        assert_eq!(bucket_creation, 0);

        // 旧字面量 cached_input_tokens 已不复存在
        let legacy_present = conn
            .prepare("SELECT cached_input_tokens FROM usage_event LIMIT 1")
            .is_ok();
        assert!(
            !legacy_present,
            "cached_input_tokens 列应在 v2 之后被重命名"
        );
        Ok(())
    }

    #[test]
    fn migration_v4_backfills_event_count_with_aggregate_table() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[
                (1, "baseline", m_001_baseline),
                (2, "add_cache_split", m_002_add_cache_split),
                (3, "add_cost_breakdown", m_003_add_cost_breakdown),
            ],
        )?;

        conn.execute_batch(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, created_at
            )
            VALUES
                ('codex:null:1', 'codex', 'gpt-5', '2026-05-01T00:01:00Z', '2026-05-01T00:00:00Z', 1, 0, 0, 1, 0, 2, NULL, '2026-05-01T00:01:00Z'),
                ('codex:null:2', 'codex', 'gpt-5', '2026-05-01T00:02:00Z', '2026-05-01T00:00:00Z', 1, 0, 0, 1, 0, 2, NULL, '2026-05-01T00:02:00Z'),
                ('codex:project:1', 'codex', 'gpt-5', '2026-05-01T00:03:00Z', '2026-05-01T00:00:00Z', 1, 0, 0, 1, 0, 2, 'project-a', '2026-05-01T00:03:00Z'),
                ('claude:project:1', 'claude', 'claude-3-5', '2026-05-01T00:04:00Z', '2026-05-01T00:00:00Z', 1, 0, 0, 1, 0, 2, 'project-a', '2026-05-01T00:04:00Z');

            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                updated_at
            )
            VALUES
                ('codex', 'gpt-5', '2026-05-01T00:00:00Z', '', 2, 0, 0, 2, 0, 4, '2026-05-01T00:00:00Z'),
                ('codex', 'gpt-5', '2026-05-01T00:00:00Z', 'project-a', 1, 0, 0, 1, 0, 2, '2026-05-01T00:00:00Z'),
                ('claude', 'claude-3-5', '2026-05-01T00:00:00Z', 'project-a', 1, 0, 0, 1, 0, 2, '2026-05-01T00:00:00Z'),
                ('codex', 'gpt-5', '2026-05-01T00:30:00Z', '', 0, 0, 0, 0, 0, 0, '2026-05-01T00:30:00Z');
            "#,
        )?;

        let mut events = Vec::new();
        let mut sink = |event: MigrationProgressEvent| events.push(event);
        run_migrations_for_test_with_events(
            &mut conn,
            &[(4, "add_event_count_proj", m_004_add_event_count_proj)],
            Some(&mut sink),
        )?;

        let count_for =
            |conn: &Connection, source: &str, model: &str, hour: &str, project: &str| {
                conn.query_row(
                    r#"
                SELECT event_count
                FROM usage_bucket_30m
                WHERE source = ?1 AND model = ?2 AND hour_start = ?3 AND project_hash = ?4
                "#,
                    rusqlite::params![source, model, hour, project],
                    |row| row.get::<_, i64>(0),
                )
            };
        assert_eq!(
            count_for(&conn, "codex", "gpt-5", "2026-05-01T00:00:00Z", "")?,
            2,
            "NULL event project_hash should match bucket default empty string"
        );
        assert_eq!(
            count_for(&conn, "codex", "gpt-5", "2026-05-01T00:00:00Z", "project-a")?,
            1
        );
        assert_eq!(
            count_for(
                &conn,
                "claude",
                "claude-3-5",
                "2026-05-01T00:00:00Z",
                "project-a"
            )?,
            1
        );
        assert_eq!(
            count_for(&conn, "codex", "gpt-5", "2026-05-01T00:30:00Z", "")?,
            0,
            "buckets without matching events stay at zero"
        );
        assert_eq!(read_schema_version(&conn)?, 4);
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events.first(),
            Some(MigrationProgressEvent::Started(MigrationProgress {
                version: 4,
                name: "add_event_count_proj",
                elapsed_ms: None
            }))
        ));
        assert!(matches!(
            events.last(),
            Some(MigrationProgressEvent::Finished(MigrationProgress {
                version: 4,
                name: "add_event_count_proj",
                elapsed_ms: Some(_)
            }))
        ));
        Ok(())
    }

    #[test]
    fn migration_v4_sql_avoids_correlated_usage_event_count_shape() {
        let source = include_str!("migrations.rs");
        assert!(
            source.contains("temp.llmusage_event_count_backfill"),
            "v4 should aggregate event counts once before bucket update"
        );
        assert!(
            !source.contains("SELECT COUNT(*)\n            FROM usage_event e"),
            "v4 must not reintroduce the old per-bucket correlated COUNT(*)"
        );
    }

    #[test]
    fn migration_v10_seeds_pricing_catalog_version() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[(10, "add_pricing_meta", m_010_add_pricing_meta)],
        )?;

        let value: String = conn.query_row(
            "SELECT value FROM meta WHERE key = 'pricing_catalog_version'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(value, PricingCatalog::embedded().version);
        Ok(())
    }

    #[test]
    fn migration_v11_creates_behavior_fact_tables() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[(11, "add_behavior_facts", m_011_add_behavior_facts)],
        )?;

        for table in ["usage_turn", "usage_tool_call"] {
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |row| row.get(0),
            )?;
            assert_eq!(exists, 1, "{table} should be created");
        }

        let turn_columns = pragma_columns(&conn, "usage_turn")?;
        assert!(turn_columns.contains(&"category".to_string()));
        assert!(turn_columns.contains(&"one_shot".to_string()));
        let turn_event_expr_index: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_usage_turn_event_key_expr'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(turn_event_expr_index, 1);
        let columns = pragma_columns(&conn, "usage_tool_call")?;
        assert!(columns.contains(&"tool_kind".to_string()));
        assert!(columns.contains(&"safe_preview".to_string()));
        assert_eq!(read_schema_version(&conn)?, 11);
        Ok(())
    }

    #[test]
    fn migration_v12_repairs_source_sync_status_columns_on_drifted_v11_db() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '11');
            CREATE TABLE source_sync_status (
                source TEXT PRIMARY KEY,
                files_processed INTEGER NOT NULL,
                changed_files INTEGER NOT NULL,
                bytes_scanned INTEGER NOT NULL,
                events_seen INTEGER NOT NULL,
                events_replayed INTEGER NOT NULL,
                events_inserted INTEGER NOT NULL,
                parse_ms INTEGER NOT NULL,
                write_ms INTEGER NOT NULL,
                lock_wait_ms INTEGER NOT NULL,
                updated_at TEXT NOT NULL,
                recent_completed_at TEXT,
                history_completed_at TEXT
            );
            INSERT INTO source_sync_status(
                source,
                files_processed,
                changed_files,
                bytes_scanned,
                events_seen,
                events_replayed,
                events_inserted,
                parse_ms,
                write_ms,
                lock_wait_ms,
                updated_at,
                recent_completed_at,
                history_completed_at
            ) VALUES (
                'codex',
                10,
                2,
                4096,
                100,
                90,
                5,
                7,
                11,
                13,
                '2026-05-17T00:00:00Z',
                '2026-05-17T00:00:00Z',
                '2026-05-17T00:00:00Z'
            );
            "#,
        )?;

        run_migrations_with_events(&mut conn, None)?;

        assert_eq!(read_schema_version(&conn)?, latest_schema_version());
        let columns = pragma_columns(&conn, "source_sync_status")?;
        assert!(columns.contains(&"recent_completed_at".to_string()));
        assert!(columns.contains(&"history_completed_at".to_string()));
        assert!(columns.contains(&"stored_events".to_string()));
        let stored_events: i64 = conn.query_row(
            "SELECT stored_events FROM source_sync_status WHERE source='codex'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(stored_events, 0);

        conn.execute(
            r#"
            INSERT INTO source_sync_status(
                source,
                files_processed,
                changed_files,
                bytes_scanned,
                events_seen,
                events_replayed,
                events_inserted,
                stored_events,
                parse_ms,
                write_ms,
                lock_wait_ms,
                updated_at
            ) VALUES (
                'claude',
                1,
                1,
                128,
                2,
                2,
                2,
                42,
                3,
                5,
                8,
                '2026-05-17T00:01:00Z'
            )
            "#,
            [],
        )?;
        let inserted: i64 = conn.query_row(
            "SELECT stored_events FROM source_sync_status WHERE source='claude'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(inserted, 42);
        Ok(())
    }

    #[test]
    fn migration_v17_adds_bounded_parse_issue_diagnostics() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &[(1, "baseline", m_001_baseline)])?;
        conn.execute(
            r#"
            INSERT INTO source_sync_status(
                source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at
            ) VALUES ('codex', 1, 1, 10, 1, 0, 1, 1, 1, 1, 1, '2026-07-26T00:00:00Z')
            "#,
            [],
        )?;

        run_migrations_for_test(
            &mut conn,
            &[(
                17,
                "add_source_sync_parse_issues",
                m_017_add_source_sync_parse_issues,
            )],
        )?;

        let columns = pragma_columns(&conn, "source_sync_status")?;
        assert!(columns.contains(&"parse_issues_json".to_string()));
        let stored: String = conn.query_row(
            "SELECT parse_issues_json FROM source_sync_status WHERE source='codex'",
            [],
            |row| row.get(0),
        )?;
        let issues: crate::models::ParseIssues = serde_json::from_str(&stored)?;
        assert_eq!(issues, crate::models::ParseIssues::default());
        assert_eq!(read_schema_version(&conn)?, 17);
        Ok(())
    }

    const BEHAVIOR_QUERY_INDEXES: &[&str] = &[
        "idx_usage_event_event_at",
        "idx_usage_turn_started_at",
        "idx_usage_turn_session_id",
        "idx_usage_tool_call_event_key",
        "idx_usage_tool_call_occurred_at",
        "idx_usage_tool_call_model_occurred",
        "idx_usage_turn_event_key_expr",
    ];

    fn assert_behavior_query_indexes(conn: &Connection) -> anyhow::Result<()> {
        for index in BEHAVIOR_QUERY_INDEXES {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
                [index],
                |row| row.get(0),
            )?;
            assert!(exists, "expected Behavior query index {index}");
        }
        Ok(())
    }

    #[test]
    fn migration_v18_repairs_v17_index_drift_and_matches_fresh_schema() -> anyhow::Result<()> {
        let mut drifted = Connection::open_in_memory()?;
        run_migrations_for_test(&mut drifted, &MIGRATIONS[..17])?;
        drifted.execute_batch("DROP INDEX idx_usage_turn_event_key_expr;")?;
        assert_eq!(read_schema_version(&drifted)?, 17);

        run_migrations_for_test(&mut drifted, &MIGRATIONS[..18])?;

        assert_eq!(read_schema_version(&drifted)?, 18);
        assert_behavior_query_indexes(&drifted)?;

        let mut fresh = Connection::open_in_memory()?;
        run_migrations_for_test(&mut fresh, &MIGRATIONS[..18])?;
        assert_eq!(read_schema_version(&fresh)?, 18);
        assert_behavior_query_indexes(&fresh)?;
        Ok(())
    }

    fn assert_activity_cost_index(conn: &Connection) -> anyhow::Result<()> {
        let columns = conn
            .prepare("PRAGMA index_info(idx_usage_event_activity_cost)")?
            .query_map([], |row| row.get::<_, String>(2))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            columns,
            vec!["event_key".to_string(), "cost_with_cache_usd".to_string()]
        );

        let plan = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT event_key, COALESCE(cost_with_cache_usd, 0.0) FROM usage_event",
            )?
            .query_map([], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join("\n");
        assert!(
            plan.contains("USING COVERING INDEX idx_usage_event_activity_cost"),
            "Activity event-cost projection should use the covering index: {plan}"
        );
        Ok(())
    }

    #[test]
    fn migration_v19_upgrades_v18_and_matches_fresh_schema() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..18])?;
        assert_eq!(read_schema_version(&upgraded)?, 18);

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..19])?;
        assert_eq!(read_schema_version(&upgraded)?, 19);
        assert_activity_cost_index(&upgraded)?;

        let mut fresh = Connection::open_in_memory()?;
        run_migrations_for_test(&mut fresh, &MIGRATIONS[..19])?;
        assert_eq!(read_schema_version(&fresh)?, 19);
        assert_activity_cost_index(&fresh)?;
        Ok(())
    }

    fn assert_home_compact_covering_index(conn: &Connection) -> anyhow::Result<()> {
        let columns = conn
            .prepare("PRAGMA index_xinfo(idx_usage_event_home_compact_cover)")?
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            columns,
            vec![
                (3, Some("event_at".to_string()), 1),
                (1, Some("source".to_string()), 1),
                (2, Some("model".to_string()), 1),
                (10, Some("project_hash".to_string()), 1),
                (-2, None, 1),
                (5, Some("input_tokens".to_string()), 1),
                (18, Some("cache_creation_tokens".to_string()), 1),
                (6, Some("cache_read_tokens".to_string()), 1),
                (9, Some("total_tokens".to_string()), 1),
                (19, Some("cost_with_cache_usd".to_string()), 1),
                (-1, None, 0),
            ]
        );

        let index_sql: String = conn.query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = 'idx_usage_event_home_compact_cover'",
            [],
            |row| row.get(0),
        )?;
        let normalized = index_sql.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            normalized,
            "CREATE INDEX idx_usage_event_home_compact_cover ON usage_event( event_at, source, model, project_hash, COALESCE(NULLIF(session_id, ''), NULLIF(source_path_hash, ''), event_key), input_tokens, cache_creation_tokens, cache_read_tokens, total_tokens, cost_with_cache_usd )"
        );

        let home_indexes = conn
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'index' AND name GLOB 'idx_usage_event_home_*' ORDER BY name",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            home_indexes,
            vec!["idx_usage_event_home_compact_cover".to_string()],
            "v20 must create exactly one home-overview index"
        );
        Ok(())
    }

    fn assert_home_compact_covering_plan(conn: &Connection, where_sql: &str) -> anyhow::Result<()> {
        let sql = format!(
            r#"
            EXPLAIN QUERY PLAN
            SELECT
                source,
                COALESCE(NULLIF(session_id, ''), NULLIF(source_path_hash, ''), event_key),
                substr(event_at, 1, 10),
                input_tokens,
                cache_creation_tokens,
                cache_read_tokens,
                total_tokens,
                cost_with_cache_usd
            FROM usage_event
            {where_sql}
            "#
        );
        let plan = conn
            .prepare(&sql)?
            .query_map([], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join("\n");
        assert!(
            plan.contains("USING COVERING INDEX idx_usage_event_home_compact_cover"),
            "compact home overview projection should use the v20 covering index: {plan}"
        );
        Ok(())
    }

    #[test]
    fn migration_v20_upgrades_v19_and_matches_fresh_schema() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..19])?;
        assert_eq!(read_schema_version(&upgraded)?, 19);

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..20])?;
        assert_eq!(read_schema_version(&upgraded)?, 20);
        assert_home_compact_covering_index(&upgraded)?;
        assert_home_compact_covering_plan(&upgraded, "")?;
        assert_home_compact_covering_plan(
            &upgraded,
            "WHERE event_at >= '2026-05-01T00:00:00Z' AND event_at < '2026-06-01T00:00:00Z'",
        )?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..20])?;
        assert_eq!(read_schema_version(&upgraded)?, 20);
        assert_home_compact_covering_index(&upgraded)?;

        let mut fresh = Connection::open_in_memory()?;
        run_migrations_with_events(&mut fresh, None)?;
        assert_eq!(read_schema_version(&fresh)?, latest_schema_version());
        assert_home_compact_covering_index(&fresh)?;
        Ok(())
    }

    #[test]
    fn migration_v21_presets_antigravity_token_accounting_marker() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..20])?;
        assert_eq!(read_schema_version(&upgraded)?, 20);

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..21])?;
        let marker: Option<String> = upgraded
            .query_row(
                "SELECT value FROM meta WHERE key = 'token_accounting_version.antigravity'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        assert_eq!(
            marker
                .as_deref()
                .and_then(|value| value.parse::<u32>().ok()),
            Some(2),
            "v21 records its historical contract; later parser versions require explicit repair"
        );

        // 幂等：重复应用不覆盖既有值。
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..21])?;
        let marker_again: String = upgraded.query_row(
            "SELECT value FROM meta WHERE key = 'token_accounting_version.antigravity'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(marker_again, "2");
        Ok(())
    }

    #[test]
    fn migration_v22_adds_zcode_skip_watermark_columns() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..21])?;
        assert_eq!(read_schema_version(&upgraded)?, 21);
        let before = pragma_columns(&upgraded, "source_cursor")?;
        assert!(!before.contains(&"last_skipped_at".to_string()));
        assert!(!before.contains(&"last_skipped_ids_json".to_string()));

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..22])?;
        assert_eq!(read_schema_version(&upgraded)?, 22);
        let columns = pragma_columns(&upgraded, "source_cursor")?;
        assert!(columns.contains(&"last_skipped_at".to_string()));
        assert!(columns.contains(&"last_skipped_ids_json".to_string()));

        upgraded.execute(
            "INSERT INTO source_cursor(source, cursor_key, updated_at)
             VALUES ('zcode', 'main', '2026-08-17T00:00:00Z')",
            [],
        )?;
        let skipped_at: i64 = upgraded.query_row(
            "SELECT last_skipped_at FROM source_cursor WHERE source = 'zcode' AND cursor_key = 'main'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(skipped_at, 0);

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..22])?;
        assert_eq!(read_schema_version(&upgraded)?, 22);

        let mut fresh = Connection::open_in_memory()?;
        run_migrations_with_events(&mut fresh, None)?;
        assert_eq!(read_schema_version(&fresh)?, latest_schema_version());
        let fresh_columns = pragma_columns(&fresh, "source_cursor")?;
        assert!(fresh_columns.contains(&"last_skipped_at".to_string()));
        assert!(fresh_columns.contains(&"last_skipped_ids_json".to_string()));
        Ok(())
    }

    fn host_dimension_table_snapshot(
        conn: &Connection,
        table: &str,
    ) -> anyhow::Result<Vec<(String, String, bool, i64)>> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, i64>(5)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn host_dimension_indexes(conn: &Connection) -> anyhow::Result<Vec<String>> {
        let mut stmt = conn.prepare(
            r#"
            SELECT name FROM sqlite_master
            WHERE type = 'index'
              AND name IN (
                'idx_usage_event_host_source_event_at',
                'idx_source_file_host_source_state',
                'idx_source_file_source_state',
                'idx_usage_bucket_30m_hour_start'
              )
            ORDER BY name
            "#,
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn assert_host_dimension_schema(conn: &Connection) -> anyhow::Result<()> {
        assert!(pragma_columns(conn, "host")?.contains(&"host_id".to_string()));
        for table in [
            "usage_event",
            "usage_turn",
            "usage_tool_call",
            "usage_bucket_30m",
            "source_file",
            "source_cursor",
            "source_sync_status",
        ] {
            assert!(
                pragma_columns(conn, table)?.contains(&"host_id".to_string()),
                "{table} must have host_id"
            );
        }
        let bucket_pk: Vec<String> = host_dimension_table_snapshot(conn, "usage_bucket_30m")?
            .into_iter()
            .filter(|(_, _, _, pk)| *pk > 0)
            .map(|(name, _, _, _)| name)
            .collect();
        assert_eq!(
            bucket_pk,
            vec![
                "host_id".to_string(),
                "source".to_string(),
                "provider_label".to_string(),
                "model".to_string(),
                "hour_start".to_string(),
                "project_hash".to_string(),
            ]
        );
        let source_file_pk: Vec<String> = host_dimension_table_snapshot(conn, "source_file")?
            .into_iter()
            .filter(|(_, _, _, pk)| *pk > 0)
            .map(|(name, _, _, _)| name)
            .collect();
        assert_eq!(
            source_file_pk,
            vec![
                "host_id".to_string(),
                "source".to_string(),
                "file_path".to_string(),
            ]
        );
        let indexes = host_dimension_indexes(conn)?;
        assert!(indexes.contains(&"idx_usage_event_host_source_event_at".to_string()));
        assert!(indexes.contains(&"idx_source_file_host_source_state".to_string()));
        Ok(())
    }

    fn seed_v22_host_dimension_rows(conn: &Connection) -> anyhow::Result<()> {
        conn.execute_batch(
            r#"
            INSERT INTO usage_event(
                event_key, source, provider_label, model, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, cost_with_cache_usd,
                cost_without_cache_usd, created_at
            ) VALUES
                ('codex:e1', 'codex', '', 'gpt-5', '2026-08-01T00:00:00Z', '2026-08-01T00:00:00Z',
                 10, 0, 0, 5, 0, 15, 1.25, 1.25, '2026-08-01T00:00:00Z'),
                ('claude:e1', 'claude', '', 'claude-sonnet-4-5', '2026-08-01T00:00:00Z',
                 '2026-08-01T00:00:00Z', 20, 0, 0, 5, 0, 25, 2.50, 2.50, '2026-08-01T00:00:00Z');
            INSERT INTO usage_event_raw(event_key, raw_json, created_at) VALUES
                ('codex:e1', '{"source":"codex"}', '2026-08-01T00:00:00Z'),
                ('claude:e1', '{"source":"claude"}', '2026-08-01T00:00:00Z');
            INSERT INTO usage_turn(
                turn_key, source, primary_model, started_at, category, created_at
            ) VALUES
                ('turn:codex:e1', 'codex', 'gpt-5', '2026-08-01T00:00:00Z', 'general',
                 '2026-08-01T00:00:00Z');
            INSERT INTO usage_tool_call(
                tool_call_key, turn_key, event_key, source, occurred_at, tool_name, tool_kind,
                created_at
            ) VALUES
                ('tool:codex:codex:e1:0', 'turn:codex:e1', 'codex:e1', 'codex',
                 '2026-08-01T00:00:00Z', 'Read', 'read', '2026-08-01T00:00:00Z'),
                ('tool:codex:orphan', NULL, 'codex:e1', 'codex',
                 '2026-08-01T00:00:00Z', 'Read', 'read', '2026-08-01T00:00:00Z');
            INSERT INTO usage_bucket_30m(
                source, provider_label, model, hour_start, project_hash,
                input_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens,
                total_tokens, updated_at, event_count
            ) VALUES
                ('codex', '', 'gpt-5', '2026-08-01T00:00:00Z', '', 10, 0, 5, 0, 15,
                 '2026-08-01T00:00:00Z', 1);
            INSERT INTO source_file(source, file_path, state, last_state_change_at)
                VALUES ('codex', '/tmp/codex.jsonl', 'live', '2026-08-01T00:00:00Z');
            INSERT INTO source_cursor(source, cursor_key, file_path, updated_at)
                VALUES ('codex', '/tmp/codex.jsonl', '/tmp/codex.jsonl', '2026-08-01T00:00:00Z');
            "#,
        )?;
        Ok(())
    }

    #[test]
    fn migration_v23_upgrades_v22_and_matches_fresh_schema() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..22])?;
        assert_eq!(read_schema_version(&upgraded)?, 22);
        seed_v22_host_dimension_rows(&upgraded)?;

        let event_count_before: i64 =
            upgraded.query_row("SELECT COUNT(*) FROM usage_event", [], |row| row.get(0))?;
        let token_totals_before: Vec<(String, i64, f64)> = {
            let mut stmt = upgraded.prepare(
                "SELECT source, SUM(total_tokens), SUM(cost_with_cache_usd) FROM usage_event GROUP BY source ORDER BY source",
            )?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let turn_join_before: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_turn t JOIN usage_event e ON substr(t.turn_key, 6) = e.event_key",
            [],
            |row| row.get(0),
        )?;
        let tool_join_before: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_tool_call c JOIN usage_event e ON c.event_key = e.event_key",
            [],
            |row| row.get(0),
        )?;
        let null_turn_before: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_tool_call WHERE turn_key IS NULL",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(null_turn_before, 1);

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..23])?;
        assert_eq!(read_schema_version(&upgraded)?, 23);
        assert_host_dimension_schema(&upgraded)?;

        let event_count_after: i64 =
            upgraded.query_row("SELECT COUNT(*) FROM usage_event", [], |row| row.get(0))?;
        assert_eq!(event_count_after, event_count_before);
        let token_totals_after: Vec<(String, i64, f64)> = {
            let mut stmt = upgraded.prepare(
                "SELECT source, SUM(total_tokens), SUM(cost_with_cache_usd) FROM usage_event GROUP BY source ORDER BY source",
            )?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        assert_eq!(token_totals_after, token_totals_before);
        let turn_join_after: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_turn t JOIN usage_event e ON substr(t.turn_key, 6) = e.event_key",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(turn_join_after, turn_join_before);
        let tool_join_after: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_tool_call c JOIN usage_event e ON c.event_key = e.event_key",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(tool_join_after, tool_join_before);
        let null_turn_after: i64 = upgraded.query_row(
            "SELECT COUNT(*) FROM usage_tool_call WHERE turn_key IS NULL",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(null_turn_after, 1);

        let local_host: String = upgraded.query_row(
            "SELECT host_id FROM host WHERE label = 'local'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(local_host, "local");
        let prefixed: String = upgraded.query_row(
            "SELECT event_key FROM usage_event WHERE source = 'codex'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(prefixed, "local:codex:e1");
        let prefixed_turn: String =
            upgraded.query_row("SELECT turn_key FROM usage_turn", [], |row| row.get(0))?;
        assert_eq!(prefixed_turn, "turn:local:codex:e1");
        let prefixed_tool: String = upgraded.query_row(
            "SELECT tool_call_key FROM usage_tool_call WHERE tool_call_key LIKE 'tool:codex:local:%' LIMIT 1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(prefixed_tool, "tool:codex:local:codex:e1:0");

        let mut fresh = Connection::open_in_memory()?;
        run_migrations_for_test(&mut fresh, &MIGRATIONS[..23])?;
        assert_eq!(read_schema_version(&fresh)?, 23);
        assert_host_dimension_schema(&fresh)?;
        for table in [
            "host",
            "usage_event",
            "usage_turn",
            "usage_tool_call",
            "usage_bucket_30m",
            "source_file",
            "source_cursor",
            "source_sync_status",
        ] {
            assert_eq!(
                host_dimension_table_snapshot(&upgraded, table)?,
                host_dimension_table_snapshot(&fresh, table)?,
                "{table} schema must match between upgrade and fresh bootstrap"
            );
        }
        assert_eq!(
            host_dimension_indexes(&upgraded)?,
            host_dimension_indexes(&fresh)?
        );

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..23])?;
        assert_eq!(read_schema_version(&upgraded)?, 23);
        Ok(())
    }

    fn normalize_index_sql(sql: &str) -> String {
        sql.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches(';')
            .to_string()
    }

    fn top_sessions_cover_index_sql(conn: &Connection) -> anyhow::Result<String> {
        Ok(conn.query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?1",
            [TOP_SESSIONS_COVER_INDEX],
            |row| row.get(0),
        )?)
    }

    fn assert_top_sessions_cover_index(conn: &Connection) -> anyhow::Result<()> {
        assert_eq!(
            normalize_index_sql(&top_sessions_cover_index_sql(conn)?),
            normalize_index_sql(TOP_SESSIONS_COVER_INDEX_SQL),
        );

        let key_columns = conn
            .prepare(&format!("PRAGMA index_xinfo({TOP_SESSIONS_COVER_INDEX})"))?
            .query_map([], |row| {
                Ok((row.get::<_, Option<String>>(2)?, row.get::<_, bool>(5)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|(name, key)| key.then_some(name))
            .collect::<Vec<_>>();
        assert_eq!(
            key_columns,
            vec![
                None,
                Some("event_at".to_string()),
                Some("session_label".to_string()),
                Some("project_label".to_string()),
                Some("source".to_string()),
                Some("total_tokens".to_string()),
                Some("output_tokens".to_string()),
                Some("reasoning_output_tokens".to_string()),
                Some("cost_with_cache_usd".to_string()),
                Some("model".to_string()),
                Some("project_hash".to_string()),
                Some("host_id".to_string()),
            ]
        );
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'index' AND name GLOB 'idx_usage_event_top_sessions*'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 1, "v24 must add exactly one Top Sessions index");
        Ok(())
    }

    fn fail_after_top_sessions_cover_index(tx: &Transaction<'_>) -> Result<()> {
        m_024_optimize_top_sessions_identity_order(tx)?;
        Err(std::io::Error::other("forced v24 migration failure").into())
    }

    #[test]
    fn migration_v24_fresh_bootstrap_has_exact_top_sessions_index() -> anyhow::Result<()> {
        let mut fresh = Connection::open_in_memory()?;
        run_migrations_for_test(&mut fresh, MIGRATIONS)?;
        assert_eq!(read_schema_version(&fresh)?, latest_schema_version());
        assert_top_sessions_cover_index(&fresh)?;
        Ok(())
    }

    #[test]
    fn migration_v24_upgrades_v23_with_exact_top_sessions_index() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..23])?;
        assert_eq!(read_schema_version(&upgraded)?, 23);
        assert!(top_sessions_cover_index_sql(&upgraded).is_err());

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..24])?;
        assert_eq!(read_schema_version(&upgraded)?, 24);
        assert_top_sessions_cover_index(&upgraded)?;
        Ok(())
    }

    #[test]
    fn migration_v24_repairs_drifted_v23_same_name_index() -> anyhow::Result<()> {
        let mut drifted = Connection::open_in_memory()?;
        run_migrations_for_test(&mut drifted, &MIGRATIONS[..23])?;
        drifted.execute_batch(
            "CREATE INDEX idx_usage_event_top_sessions_cover ON usage_event(event_at, source);",
        )?;
        assert_ne!(
            normalize_index_sql(&top_sessions_cover_index_sql(&drifted)?),
            normalize_index_sql(TOP_SESSIONS_COVER_INDEX_SQL),
        );

        run_migrations_for_test(&mut drifted, &MIGRATIONS[..24])?;
        assert_eq!(read_schema_version(&drifted)?, 24);
        assert_top_sessions_cover_index(&drifted)?;
        Ok(())
    }

    #[test]
    fn migration_v24_replaces_already_existing_exact_v23_index() -> anyhow::Result<()> {
        let mut upgraded = Connection::open_in_memory()?;
        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..23])?;
        upgraded.execute_batch(TOP_SESSIONS_COVER_INDEX_SQL)?;
        assert_top_sessions_cover_index(&upgraded)?;

        run_migrations_for_test(&mut upgraded, &MIGRATIONS[..24])?;
        assert_eq!(read_schema_version(&upgraded)?, 24);
        assert_top_sessions_cover_index(&upgraded)?;
        Ok(())
    }

    #[test]
    fn migration_v24_failure_rolls_back_schema_and_previous_index() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &MIGRATIONS[..23])?;
        const DRIFTED_SQL: &str =
            "CREATE INDEX idx_usage_event_top_sessions_cover ON usage_event(event_at, source);";
        conn.execute_batch(DRIFTED_SQL)?;

        let err = run_migrations_for_test(
            &mut conn,
            &[(
                24,
                "forced_top_sessions_failure",
                fail_after_top_sessions_cover_index,
            )],
        )
        .expect_err("forced v24 migration must fail");
        assert!(matches!(
            err,
            LlmusageError::MigrationFailed { version: 24, .. }
        ));
        assert_eq!(read_schema_version(&conn)?, 23);
        assert_eq!(
            normalize_index_sql(&top_sessions_cover_index_sql(&conn)?),
            normalize_index_sql(DRIFTED_SQL),
            "failed transactional DDL must restore the previous index"
        );
        Ok(())
    }

    #[test]
    fn migration_v23_in_memory_does_not_require_backup_file() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(&mut conn, &MIGRATIONS[..22])?;
        run_migrations_for_test(&mut conn, &MIGRATIONS[..23])?;
        assert_eq!(read_schema_version(&conn)?, 23);
        assert_host_dimension_schema(&conn)?;
        Ok(())
    }

    #[test]
    fn bootstrap_backs_up_v22_disk_db_before_v23() -> anyhow::Result<()> {
        use crate::paths::AppPaths;
        use crate::store::Store;

        let temp = tempfile::TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join("runtime"))?;
        std::fs::create_dir_all(&paths.root_dir)?;
        {
            let mut conn = Connection::open(&paths.db_path)?;
            run_migrations_for_test(&mut conn, &MIGRATIONS[..22])?;
            assert_eq!(read_schema_version(&conn)?, 22);
        }

        let store = Store::new(&paths)?;
        store.bootstrap()?;
        let live = store.open_connection()?;
        assert_eq!(read_schema_version(&live)?, latest_schema_version());

        let backup_path = paths.backups_dir.join("llmusage.db.pre-0.23-host");
        assert!(
            backup_path.is_file(),
            "disk upgrade from v22 must write backups/llmusage.db.pre-0.23-host"
        );
        let backup = Connection::open(&backup_path)?;
        assert_eq!(read_schema_version(&backup)?, 22);
        Ok(())
    }

    #[test]
    fn migration_v23_then_commit_same_local_keys_is_idempotent() -> anyhow::Result<()> {
        use crate::models::{SourceKind, UsageEvent, UsageTokens};
        use crate::paths::AppPaths;
        use crate::store::{Store, SyncShard};

        let temp = tempfile::TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join("runtime"))?;
        std::fs::create_dir_all(&paths.root_dir)?;
        {
            let mut conn = Connection::open(&paths.db_path)?;
            run_migrations_for_test(&mut conn, &MIGRATIONS[..22])?;
            conn.execute(
                r#"
                INSERT INTO usage_event(
                    event_key, source, provider_label, model, event_at, hour_start,
                    input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
                    reasoning_output_tokens, total_tokens, created_at
                ) VALUES (
                    'codex:pathA:seed', 'codex', '', 'gpt-5', '2026-05-01T10:00:00Z',
                    '2026-05-01T10:00:00Z', 10, 0, 0, 10, 0, 20, '2026-05-01T10:00:00Z'
                )
                "#,
                [],
            )?;
        }

        let store = Store::new(&paths)?;
        store.bootstrap()?;
        let mut writer = store.begin_sync_run()?;
        let stats = writer.commit_shard(SyncShard {
            events: vec![UsageEvent {
                event_key: "codex:pathA:seed".to_string(),
                source: SourceKind::Codex,
                provider_label: String::new(),
                model: "gpt-5".to_string(),
                event_at: "2026-05-01T10:00:00Z".to_string(),
                hour_start: "2026-05-01T10:00:00Z".to_string(),
                tokens: UsageTokens {
                    input_tokens: 10,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                    output_tokens: 10,
                    reasoning_output_tokens: 0,
                    total_tokens: 20,
                },
                project: None,
                session: None,
                source_cost: None,
            }],
            ..SyncShard::new(SourceKind::Codex)
        })?;
        assert_eq!(stats.events_inserted, 0);
        Ok(())
    }

    #[test]
    fn migration_v13_moves_gemini_source_rows_to_antigravity() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[
                (1, "baseline", m_001_baseline),
                (2, "add_cache_split", m_002_add_cache_split),
                (3, "add_cost_breakdown", m_003_add_cost_breakdown),
                (4, "add_event_count_proj", m_004_add_event_count_proj),
                (5, "add_source_file", m_005_add_source_file),
                (6, "add_recent_history", m_006_add_recent_history),
                (7, "add_raw_archive", m_007_add_raw_archive),
                (8, "add_worker_lock_meta", m_008_add_worker_lock_meta),
                (9, "add_antigravity_source", m_009_add_antigravity_source),
                (10, "add_pricing_meta", m_010_add_pricing_meta),
                (11, "add_behavior_facts", m_011_add_behavior_facts),
                (
                    12,
                    "repair_source_sync_status_history_columns",
                    m_012_repair_source_sync_status_history_columns,
                ),
            ],
        )?;
        conn.execute_batch(
            r#"
            INSERT INTO meta(key, value) VALUES ('source.gemini.enabled', '1')
                ON CONFLICT(key) DO UPDATE SET value = excluded.value;
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens, created_at
            ) VALUES (
                'gemini:legacy:1', 'gemini', 'gemini-2.5-pro',
                '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z',
                1, 0, 0, 2, 0, 3, '2026-05-01T00:00:00Z'
            );
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                updated_at
            ) VALUES (
                'gemini', 'gemini-2.5-pro', '2026-05-01T00:00:00Z', '',
                1, 0, 0, 2, 0, 3, '2026-05-01T00:00:00Z'
            );
            INSERT INTO source_cursor(source, cursor_key, updated_at)
                VALUES ('gemini', 'cursor-1', '2026-05-01T00:00:00Z');
            INSERT INTO source_file(source, file_path, state, last_state_change_at)
                VALUES ('gemini', '/tmp/legacy.json', 'live', '2026-05-01T00:00:00Z');
            INSERT INTO source_sync_status(
                source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at
            ) VALUES (
                'gemini', 1, 1, 100, 1, 1, 1, 1, 1, 1, 1, '2026-05-01T00:00:00Z'
            );
            INSERT INTO integration_install(source, install_type, status, updated_at)
                VALUES ('gemini', 'init', 'ready', '2026-05-01T00:00:00Z');
            INSERT INTO trigger_state(source, last_signal_at, trigger, updated_at)
                VALUES ('gemini', '2026-05-01T00:00:00Z', 'Stop', '2026-05-01T00:00:00Z');
            INSERT INTO usage_turn(
                turn_key, source, primary_model, started_at, category, created_at
            ) VALUES (
                'turn:gemini:legacy:1', 'gemini', 'gemini-2.5-pro',
                '2026-05-01T00:00:00Z', 'general', '2026-05-01T00:00:00Z'
            );
            INSERT INTO usage_tool_call(
                tool_call_key, source, occurred_at, tool_name, tool_kind, created_at
            ) VALUES (
                'tool:gemini:legacy:1', 'gemini', '2026-05-01T00:00:00Z',
                'unknown', 'other', '2026-05-01T00:00:00Z'
            );
            "#,
        )?;

        run_migrations_for_test(
            &mut conn,
            &[(
                13,
                "cutover_gemini_source_to_antigravity",
                m_013_cutover_gemini_source_to_antigravity,
            )],
        )?;

        for table in [
            "usage_event",
            "usage_bucket_30m",
            "source_cursor",
            "source_file",
            "source_sync_status",
            "integration_install",
            "trigger_state",
            "usage_turn",
            "usage_tool_call",
        ] {
            let legacy_count: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE source='gemini'"),
                [],
                |row| row.get(0),
            )?;
            let cutover_count: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE source='antigravity'"),
                [],
                |row| row.get(0),
            )?;
            assert_eq!(legacy_count, 0, "{table} should not retain gemini rows");
            assert_eq!(cutover_count, 1, "{table} should retain migrated row");
        }

        let meta_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM meta WHERE key='source.gemini.enabled'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(meta_count, 0);
        let value: String = conn.query_row(
            "SELECT value FROM meta WHERE key='source.antigravity.enabled'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(value, "1");
        let event_key: String = conn.query_row(
            "SELECT event_key FROM usage_event WHERE source='antigravity'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(event_key, "gemini:legacy:1");
        Ok(())
    }

    #[test]
    fn migration_v14_adds_provider_label_and_rekeys_buckets() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[
                (1, "baseline", m_001_baseline),
                (2, "add_cache_split", m_002_add_cache_split),
                (3, "add_cost_breakdown", m_003_add_cost_breakdown),
                (4, "add_event_count_proj", m_004_add_event_count_proj),
                (5, "add_source_file", m_005_add_source_file),
                (6, "add_recent_history", m_006_add_recent_history),
                (7, "add_raw_archive", m_007_add_raw_archive),
                (8, "add_worker_lock_meta", m_008_add_worker_lock_meta),
                (9, "add_antigravity_source", m_009_add_antigravity_source),
                (10, "add_pricing_meta", m_010_add_pricing_meta),
                (11, "add_behavior_facts", m_011_add_behavior_facts),
                (
                    12,
                    "repair_source_sync_status_history_columns",
                    m_012_repair_source_sync_status_history_columns,
                ),
                (
                    13,
                    "cutover_gemini_source_to_antigravity",
                    m_013_cutover_gemini_source_to_antigravity,
                ),
            ],
        )?;
        conn.execute_batch(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, created_at
            ) VALUES (
                'codex:v14:1', 'codex', 'gpt-5',
                '2026-07-01T00:01:00Z', '2026-07-01T00:00:00Z',
                10, 1, 2, 20, 0, 33, 'project-a', '2026-07-01T00:01:00Z'
            );
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd,
                pricing_status, pricing_source, pricing_rate,
                event_count, updated_at
            ) VALUES (
                'codex', 'gpt-5', '2026-07-01T00:00:00Z', 'project-a',
                'Project A', 'repo-a',
                10, 1, 2, 20, 0, 33,
                0.25, 0.50, 'priced', 'static', '{"input":1}',
                1, '2026-07-01T00:02:00Z'
            );
            "#,
        )?;

        run_migrations_for_test(
            &mut conn,
            &[(14, "add_provider_label", m_014_add_provider_label)],
        )?;

        assert_eq!(read_schema_version(&conn)?, 14);
        let event_columns = pragma_columns(&conn, "usage_event")?;
        assert!(event_columns.contains(&"provider_label".to_string()));
        let bucket_columns = pragma_columns(&conn, "usage_bucket_30m")?;
        assert!(bucket_columns.contains(&"provider_label".to_string()));

        let event_provider: String = conn.query_row(
            "SELECT provider_label FROM usage_event WHERE event_key='codex:v14:1'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(event_provider, "");
        let bucket_row: (String, i64, String) = conn.query_row(
            r#"
            SELECT provider_label, total_tokens, pricing_rate
            FROM usage_bucket_30m
            WHERE source='codex'
              AND provider_label=''
              AND model='gpt-5'
              AND hour_start='2026-07-01T00:00:00Z'
              AND project_hash='project-a'
            "#,
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(
            bucket_row,
            ("".to_string(), 33, r#"{"input":1}"#.to_string())
        );

        let mut pk_stmt = conn.prepare("PRAGMA table_info(usage_bucket_30m)")?;
        let pk_rows = pk_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(5)?))
        })?;
        let pk_columns = pk_rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|(_, pk)| *pk > 0)
            .collect::<Vec<_>>();
        assert_eq!(
            pk_columns,
            vec![
                ("source".to_string(), 1),
                ("provider_label".to_string(), 2),
                ("model".to_string(), 3),
                ("hour_start".to_string(), 4),
                ("project_hash".to_string(), 5),
            ]
        );

        let index_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_usage_bucket_30m_hour_start'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(index_count, 1);
        Ok(())
    }

    #[test]
    fn migration_v15_adds_part_cursor_and_behavior_reset_indexes() -> anyhow::Result<()> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations_for_test(
            &mut conn,
            &[
                (1, "baseline", m_001_baseline),
                (11, "add_behavior_facts", m_011_add_behavior_facts),
                (
                    15,
                    "optimize_source_sync_cursors_and_behavior_resets",
                    m_015_optimize_source_sync_cursors_and_behavior_resets,
                ),
            ],
        )?;

        let cursor_columns = pragma_columns(&conn, "source_cursor")?;
        assert!(cursor_columns.contains(&"last_part_rowid".to_string()));
        for (table, index) in [
            ("usage_turn", "idx_usage_turn_source_path_hash"),
            ("usage_tool_call", "idx_usage_tool_call_source_path_hash"),
        ] {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                [index],
                |row| row.get(0),
            )?;
            assert_eq!(count, 1, "{index} should exist");

            let mut statement = conn.prepare(&format!(
                "EXPLAIN QUERY PLAN DELETE FROM {table} WHERE source=?1 AND source_path_hash=?2"
            ))?;
            let details = statement
                .query_map(["claude", "path-hash"], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join("\n");
            assert!(
                details.contains(index),
                "plan should use {index}: {details}"
            );
        }
        assert_eq!(read_schema_version(&conn)?, 15);
        Ok(())
    }
}
