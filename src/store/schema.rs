use std::{cell::Cell, fs};

use rusqlite::OptionalExtension;
use tracing::info;

use super::{
    BootstrapOptions, BootstrapProgressEvent, BootstrapProgressSink, HolderKind, Store, migrations,
};
use crate::{
    error::{LlmusageError, Result},
    models::SourceKind,
};

thread_local! {
    static REBUILD_RESET_FAIL_SOURCE: Cell<Option<SourceKind>> = const { Cell::new(None) };
}

/// Guard that clears the rebuild-reset failpoint on drop.
#[must_use]
#[doc(hidden)]
pub struct RebuildResetFailpointGuard;

impl Drop for RebuildResetFailpointGuard {
    fn drop(&mut self) {
        REBUILD_RESET_FAIL_SOURCE.with(|slot| slot.set(None));
    }
}

/// Injects a failure before the matching source is reset inside
/// [`Store::reset_for_sources`].
///
/// Test-only observer of the shipped multi-source reset transaction.
#[doc(hidden)]
pub fn set_rebuild_reset_failpoint(source: SourceKind) -> RebuildResetFailpointGuard {
    REBUILD_RESET_FAIL_SOURCE.with(|slot| slot.set(Some(source)));
    RebuildResetFailpointGuard
}

fn fail_rebuild_reset_at(source: SourceKind) -> Result<()> {
    if REBUILD_RESET_FAIL_SOURCE.with(|slot| slot.get()) == Some(source) {
        return Err(LlmusageError::ConfigInvalid {
            detail: format!("test failpoint during rebuild reset: {}", source.as_str()),
        });
    }
    Ok(())
}

/// Current-format rows committed before the parser can certify a complete run.
/// Keep the existing Grok window key readable in both directions.
pub(super) fn partial_accounting_key(source: SourceKind) -> String {
    if source == SourceKind::Grok {
        "token_accounting_window.grok".into()
    } else {
        format!("token_accounting_partial.{}", source.as_str())
    }
}
const META_RAW_ARCHIVE_KEY: &str = "raw_archive_enabled";

/// Default parser-owned token normalization contract.
pub const TOKEN_ACCOUNTING_VERSION: u32 = 2;

/// Returns the current token-accounting contract for one parser source.
pub const fn expected_token_accounting_version(source: SourceKind) -> u32 {
    match source {
        SourceKind::Codex => 3,
        SourceKind::Grok => 4,
        SourceKind::Pi => 3,
        SourceKind::Antigravity | SourceKind::AntigravityIde | SourceKind::AntigravityApp => 3,
        SourceKind::Claude
        | SourceKind::Opencode
        | SourceKind::KimiCode
        | SourceKind::Omp
        | SourceKind::Cindy
        | SourceKind::Zcode
        | SourceKind::DeepseekHarness => TOKEN_ACCOUNTING_VERSION,
    }
}

impl Store {
    /// Verifies that an existing database is ready for read-only commands
    /// without running migrations or pricing recomputation as a side effect.
    pub fn require_initialized(&self) -> Result<()> {
        if !self.paths.db_path.is_file() {
            return Err(crate::error::LlmusageError::NotInitialized);
        }
        let conn = self.open_connection()?;
        let db_version = migrations::read_schema_version(&conn)?;
        let binary_version = migrations::latest_schema_version();
        if db_version > binary_version {
            return Err(crate::error::LlmusageError::SchemaTooNew {
                db_version,
                binary_version,
            });
        }
        if db_version < binary_version {
            return Err(crate::error::LlmusageError::NotInitialized);
        }
        Ok(())
    }

    pub fn bootstrap(&self) -> Result<()> {
        self.bootstrap_with(BootstrapOptions::default())
    }

    /// Bootstraps the store while exposing migration lifecycle progress.
    pub fn bootstrap_with_migration_events(
        &self,
        sink: Option<migrations::MigrationEventSink<'_>>,
    ) -> Result<()> {
        if let Some(migration_sink) = sink {
            let mut adapter = |event| {
                if let BootstrapProgressEvent::Migration(event) = event {
                    migration_sink(event);
                }
            };
            self.bootstrap_with_events(BootstrapOptions::default(), Some(&mut adapter))
        } else {
            self.bootstrap_with_events(BootstrapOptions::default(), None)
        }
    }

    #[cfg(test)]
    pub(crate) fn bootstrap_with_progress(
        &self,
        sink: Option<BootstrapProgressSink<'_>>,
    ) -> Result<()> {
        self.bootstrap_with_events(BootstrapOptions::default(), sink)
    }

    pub(crate) fn bootstrap_with_progress_and_pricing_facts(
        &self,
        sink: Option<BootstrapProgressSink<'_>>,
    ) -> crate::domain::pricing_catalog::diagnostic::Result<()> {
        self.bootstrap_with_events_and_pricing_facts(BootstrapOptions::default(), sink)
    }

    /// Bootstraps the store and applies optional configuration via
    /// [`BootstrapOptions`]. Currently the only knob is the raw archive flag
    /// (D11 / F1.5); setting it here lets ccr-ui or library callers express
    /// the toggle as part of their first contact with the database.
    pub fn bootstrap_with(&self, options: BootstrapOptions) -> Result<()> {
        self.bootstrap_with_events(options, None)
    }

    fn bootstrap_with_events(
        &self,
        options: BootstrapOptions,
        progress_sink: Option<BootstrapProgressSink<'_>>,
    ) -> Result<()> {
        self.bootstrap_with_events_and_pricing_facts(options, progress_sink)
            .map_err(Into::into)
    }

    pub(crate) fn bootstrap_with_pricing_facts(
        &self,
    ) -> crate::domain::pricing_catalog::diagnostic::Result<()> {
        self.bootstrap_with_events_and_pricing_facts(BootstrapOptions::default(), None)
    }

    fn bootstrap_with_events_and_pricing_facts(
        &self,
        options: BootstrapOptions,
        progress_sink: Option<BootstrapProgressSink<'_>>,
    ) -> crate::domain::pricing_catalog::diagnostic::Result<()> {
        let operation = self.write_operation(HolderKind::Library)?;
        operation
            .store
            .bootstrap_with_events_fenced(options, progress_sink)
    }

    fn bootstrap_with_events_fenced(
        &self,
        options: BootstrapOptions,
        mut progress_sink: Option<BootstrapProgressSink<'_>>,
    ) -> crate::domain::pricing_catalog::diagnostic::Result<()> {
        /*
         * ========================================================================
         * 步骤1：初始化本地目录与 SQLite schema
         * ========================================================================
         * 目标：
         * 1) 建立 llmusage 运行目录、备份目录与导出目录
         * 2) 通过 migration runner 创建或升级 SQLite schema
         * 3) 0.4.x v0 老库升级前保留一次自动备份
         * 4) 按 BootstrapOptions 落实 raw archive 开关（默认保持当前值）
         */
        info!(
            event_code = "store.schema.01",
            "开始初始化本地目录与 SQLite schema"
        );

        fs::create_dir_all(&self.paths.root_dir)?;
        fs::create_dir_all(&self.paths.bin_dir)?;
        fs::create_dir_all(&self.paths.backups_dir)?;
        fs::create_dir_all(&self.paths.exports_dir)?;
        fs::create_dir_all(&self.paths.logs_dir)?;

        let mut conn = self.open_connection()?;
        let schema_version = migrations::read_schema_version(&conn)?;
        if schema_version == 0 && self.paths.db_path.is_file() {
            self.backup_pre_0_5_0_db()?;
        }
        if schema_version == 22 && self.paths.db_path.is_file() {
            self.backup_pre_0_23_host_db()?;
        }
        if let Some(sink) = progress_sink.as_deref_mut() {
            let mut migration_sink = |event| sink(BootstrapProgressEvent::Migration(event));
            migrations::run_migrations_with_events_and_permit(
                &mut conn,
                Some(&mut migration_sink),
                Some(self.write_permit()?),
            )?;
        } else {
            migrations::run_migrations_with_events_and_permit(
                &mut conn,
                None,
                Some(self.write_permit()?),
            )?;
        }

        if let Some(enabled) = options.enable_raw_archive {
            self.write_transaction(|tx| write_meta_flag(tx, META_RAW_ARCHIVE_KEY, enabled))?;
        }
        drop(conn);
        self.upgrade_embedded_pricing_if_needed(progress_sink)?;

        info!(
            event_code = "store.schema.02",
            version = migrations::latest_schema_version(),
            "完成本地目录与 SQLite schema 初始化"
        );
        Ok(())
    }

    /// Reads the persisted raw archive flag (D11 / F1.5).
    ///
    /// Returns `false` if the meta row is missing or unrecognised. The
    /// migration v7 seeds `'0'` so a freshly bootstrapped database always
    /// reports `false` here.
    pub fn raw_archive_enabled(&self) -> Result<bool> {
        if self.emit_only() {
            return Ok(false);
        }
        let conn = self.open_connection()?;
        read_meta_flag(&conn, META_RAW_ARCHIVE_KEY)
    }

    /// Persists the raw archive flag without touching schema.
    pub fn set_raw_archive(&self, enabled: bool) -> Result<()> {
        self.write_transaction(|tx| write_meta_flag(tx, META_RAW_ARCHIVE_KEY, enabled))
    }

    /// Reads a raw string value from the `meta` table.
    pub fn meta_value(&self, key: &str) -> Result<Option<String>> {
        let conn = self.open_connection()?;
        read_meta_value(&conn, key)
    }

    /// Persists a raw string value into the `meta` table.
    pub fn set_meta_value(&self, key: &str, value: &str) -> Result<()> {
        self.write_transaction(|tx| write_meta_value(tx, key, value))
    }

    /// Returns the token-accounting contract recorded for one parser source.
    pub fn token_accounting_version(&self, source: SourceKind) -> Result<Option<u32>> {
        Ok(self
            .meta_value(&token_accounting_key(source))?
            .and_then(|value| value.parse().ok()))
    }

    /// Host-scoped token-accounting marker. Local keeps the global key;
    /// remote hosts use `token_accounting_version.<host_id>.<source>`.
    pub fn token_accounting_version_for_host(
        &self,
        host_id: &str,
        source: SourceKind,
    ) -> Result<Option<u32>> {
        Ok(self
            .meta_value(&token_accounting_key_for_host(host_id, source))?
            .and_then(|value| value.parse().ok()))
    }

    /// Event rows stored for one source on one host.
    pub fn host_source_event_count(&self, host_id: &str, source: SourceKind) -> Result<i64> {
        let conn = self.open_connection()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM usage_event WHERE source = ?1 AND host_id = ?2",
            rusqlite::params![source.as_str(), host_id],
            |row| row.get(0),
        )?)
    }

    /// True when persisted rows predate the current token-accounting contract.
    pub fn has_legacy_token_accounting(&self, source: SourceKind) -> Result<bool> {
        Self::has_legacy_token_accounting_in(&self.open_connection()?, source)
    }

    pub(crate) fn has_legacy_token_accounting_in(
        conn: &rusqlite::Connection,
        source: SourceKind,
    ) -> Result<bool> {
        let current = expected_token_accounting_version(source);
        let full = read_meta_value(conn, &token_accounting_key(source))?;
        if full.and_then(|value| value.parse().ok()) == Some(current)
            || (!source.is_antigravity()
                && read_meta_value(conn, &partial_accounting_key(source))?.as_deref()
                    == Some(&current.to_string()))
        {
            return Ok(false);
        }
        let local_only = source == SourceKind::Grok || source.is_antigravity();
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM usage_event WHERE source = ?1 AND (NOT ?2 OR host_id = ?3))",
            rusqlite::params![source.as_str(), local_only, super::LOCAL_HOST_ID],
            |row| row.get(0),
        )?)
    }

    /// Grok attributes usage to session directories (its sidecars have separate paths).
    pub(crate) fn grok_history_paths(&self) -> Result<std::collections::HashSet<String>> {
        let conn = self.open_connection()?;
        let mut stmt = conn.prepare("SELECT DISTINCT COALESCE(source_path_hash, '') FROM usage_event WHERE host_id = ?1 AND source = 'grok'")?;
        Ok(stmt
            .query_map([super::LOCAL_HOST_ID], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Marks a source only after its parser/store sync completes successfully.
    pub fn mark_current_token_accounting(&self, source: SourceKind) -> Result<()> {
        self.write_transaction(|tx| {
            tx.execute(
                "DELETE FROM meta WHERE key=?1",
                [partial_accounting_key(source)],
            )?;
            write_meta_value(
                tx,
                &token_accounting_key(source),
                &expected_token_accounting_version(source).to_string(),
            )
        })
    }

    /// Records a certified historical token-accounting version for one host/source.
    pub fn mark_current_token_accounting_for_host(
        &self,
        host_id: &str,
        source: SourceKind,
    ) -> Result<()> {
        if host_id == super::LOCAL_HOST_ID {
            return self.mark_current_token_accounting(source);
        }
        self.set_meta_value(
            &token_accounting_key_for_host(host_id, source),
            &expected_token_accounting_version(source).to_string(),
        )
    }

    /// Clears the marker before a guarded rebuild starts.
    pub fn clear_token_accounting_version(&self, source: SourceKind) -> Result<()> {
        self.write_transaction(|tx| clear_token_accounting_version_tx(tx, source))?;
        Ok(())
    }

    /// Counts stored events for one source that carry no file attribution
    /// (`source_path_hash` NULL/empty).
    ///
    /// Hook-era Antigravity rows are the only rows that can be unattributed:
    /// they predate the passive parser and cannot be reconstructed from any
    /// local artifact, so `--rebuild` guards use this count to refuse
    /// destructive resets while such history exists.
    pub fn unattributed_event_count(&self, source: SourceKind) -> Result<i64> {
        let conn = self.open_connection()?;
        let count = conn.query_row(
            r#"
            SELECT COUNT(*)
            FROM usage_event
            WHERE source = ?1
              AND (source_path_hash IS NULL OR source_path_hash = '')
            "#,
            [source.as_str()],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Hook-era Antigravity rows retained for exactly one host. These rows are
    /// queryable history, not evidence that the current parser rebuilt them.
    pub fn retained_antigravity_history_count(&self, host_id: &str) -> Result<i64> {
        let conn = self.open_connection()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM usage_event WHERE source = 'antigravity' AND host_id = ?1 AND COALESCE(source_path_hash, '') = ''",
            [host_id],
            |row| row.get(0),
        )?)
    }

    /// Disclosure independent of the parser accounting marker: explicit repair
    /// certifies parser-attributed rows while preserving older hook semantics.
    pub fn retained_antigravity_history_warning(&self, host_id: &str) -> Result<Option<String>> {
        let count = self.retained_antigravity_history_count(host_id)?;
        Ok((count > 0).then(|| format!(
            "{count} hook-era Antigravity event(s) are retained in historical totals under their original accounting; the parser accounting version does not certify these records"
        )))
    }

    /// Deletes rebuildable usage state for exactly one source on one host (D20 / F3.3).
    ///
    /// `project_dim` is intentionally preserved because projects can be shared
    /// by multiple sources and are cheap stale metadata until the next full GC.
    pub fn reset_for_source(&self, source: crate::models::SourceKind, host_id: &str) -> Result<()> {
        info!(event_code = "store.schema.03", source = %source, host_id, "开始按源清空可重建用量数据");
        self.write_transaction(|tx| reset_for_source_tx(tx, source, host_id))?;
        info!(event_code = "store.schema.04", source = %source, host_id, "完成按源清空可重建用量数据");
        Ok(())
    }

    /// Deletes rebuildable usage state for every listed source on one host in a
    /// single Immediate transaction. A later source failure rolls back the
    /// whole batch, including token-accounting version markers.
    pub fn reset_for_sources(&self, sources: &[SourceKind], host_id: &str) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }
        info!(
            event_code = "store.schema.05",
            source_count = sources.len(),
            host_id,
            "开始按源批量清空可重建用量数据"
        );
        self.write_transaction(|tx| {
            for source in sources {
                fail_rebuild_reset_at(*source)?;
                reset_for_source_tx(tx, *source, host_id)?;
                clear_token_accounting_version_tx(tx, *source)?;
            }
            Ok(())
        })?;
        info!(
            event_code = "store.schema.06",
            source_count = sources.len(),
            host_id,
            "完成按源批量清空可重建用量数据"
        );
        Ok(())
    }

    pub fn reset_usage_data(&self) -> Result<()> {
        /*
         * ========================================================================
         * 步骤2：低层全局清空用量数据
         * ========================================================================
         * 目标：
         * 1) 为明确需要全局 reset 的内部调用方保留兼容 API
         * 2) 清空所有来源，包括没有 parser capability 的来源
         * 3) command-level `sync --rebuild` 不得调用；它必须按 parser registry 逐源 reset
         * 4) 保留 run_log / integration_install / trigger_state 等运维记录
         */
        info!(event_code = "store.schema.07", "开始清空可重建用量数据");

        self.write_transaction(|tx| {
            tx.execute_batch(
                r#"
            DELETE FROM usage_tool_call;
            DELETE FROM usage_turn;
            DELETE FROM usage_event;
            DELETE FROM usage_bucket_30m;
            DELETE FROM project_dim;
            DELETE FROM meta WHERE key='token_accounting_window.grok'
                OR key GLOB 'token_accounting_partial.*';
            DELETE FROM source_cursor;
            DELETE FROM source_sync_status;
            DELETE FROM usage_event_raw;
            DELETE FROM source_file;
            "#,
            )?;
            Ok(())
        })?;

        info!(event_code = "store.schema.08", "完成清空可重建用量数据");
        Ok(())
    }

    fn backup_pre_0_5_0_db(&self) -> Result<()> {
        self.checkpoint_and_copy_db("llmusage.db.pre-0.5.0")
    }

    fn backup_pre_0_23_host_db(&self) -> Result<()> {
        self.checkpoint_and_copy_db("llmusage.db.pre-0.23-host")
    }

    fn checkpoint_and_copy_db(&self, file_name: &str) -> Result<()> {
        fs::create_dir_all(&self.paths.backups_dir)?;
        let backup_path = self.paths.backups_dir.join(file_name);
        if !backup_path.exists() {
            // Checkpoint with a separate connection so the backup is a
            // self-contained copy of the main database file (DATA-005).
            let conn = self.open_connection()?;
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            drop(conn);
            fs::copy(&self.paths.db_path, &backup_path)?;
        }
        Ok(())
    }
}

pub(crate) fn omp_split_migrated_key(host_id: &str) -> String {
    format!("omp_split_migrated.{host_id}")
}

pub(crate) fn clear_token_accounting_version_tx(
    tx: &rusqlite::Transaction<'_>,
    source: SourceKind,
) -> Result<()> {
    tx.execute(
        "DELETE FROM meta WHERE key IN (?1, ?2)",
        [token_accounting_key(source), partial_accounting_key(source)],
    )?;
    Ok(())
}

pub(crate) fn reset_for_source_tx(
    tx: &rusqlite::Transaction<'_>,
    source: crate::models::SourceKind,
    host_id: &str,
) -> Result<()> {
    if host_id == super::LOCAL_HOST_ID {
        tx.execute(
            "DELETE FROM meta WHERE key=?1",
            [partial_accounting_key(source)],
        )?;
    }
    let source = source.as_str();
    tx.execute(
        "DELETE FROM usage_tool_call WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        "DELETE FROM usage_turn WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        r#"
        DELETE FROM usage_event_raw
        WHERE event_key IN (
            SELECT event_key FROM usage_event WHERE source = ?1 AND host_id = ?2
        )
        "#,
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        "DELETE FROM usage_event WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        "DELETE FROM usage_bucket_30m WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        "DELETE FROM source_cursor WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    tx.execute(
        "DELETE FROM source_sync_status WHERE source = ?1 AND host_id = ?2",
        rusqlite::params![source, host_id],
    )?;
    super::source_file::delete_for_source_in_tx(tx, source, host_id)?;
    Ok(())
}

fn token_accounting_key(source: crate::models::SourceKind) -> String {
    format!("token_accounting_version.{}", source.as_str())
}

pub(crate) fn token_accounting_key_for_host(
    host_id: &str,
    source: crate::models::SourceKind,
) -> String {
    if host_id == super::LOCAL_HOST_ID {
        token_accounting_key(source)
    } else {
        format!("token_accounting_version.{host_id}.{}", source.as_str())
    }
}

fn read_meta_flag(conn: &rusqlite::Connection, key: &str) -> Result<bool> {
    let raw = read_meta_value(conn, key)?;
    Ok(matches!(raw.as_deref(), Some("1")))
}

fn write_meta_flag(conn: &rusqlite::Connection, key: &str, enabled: bool) -> Result<()> {
    let value = if enabled { "1" } else { "0" };
    write_meta_value(conn, key, value)
}

pub(crate) fn read_meta_value(conn: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()?)
}

pub(crate) fn write_meta_value(conn: &rusqlite::Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        r#"
        INSERT INTO meta(key, value)
        VALUES (?1, ?2)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value
        "#,
        rusqlite::params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::{error::LlmusageError, paths::AppPaths};

    #[test]
    fn require_initialized_never_creates_or_migrates_a_database() -> anyhow::Result<()> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join("runtime"))?;
        let store = Store::new(&paths)?;

        let error = store
            .require_initialized()
            .expect_err("read-only initialization check must reject a missing database");
        assert!(matches!(error, LlmusageError::NotInitialized));
        assert!(
            !paths.db_path.exists(),
            "read-only check must not create SQLite"
        );

        store.bootstrap()?;
        store.require_initialized()?;

        let future_version = migrations::latest_schema_version() + 1;
        store.set_meta_value("schema_version", &future_version.to_string())?;
        let error = store
            .require_initialized()
            .expect_err("a newer schema must keep the stable SchemaTooNew error");
        assert!(matches!(
            error,
            LlmusageError::SchemaTooNew {
                db_version,
                binary_version,
            } if db_version == future_version
                && binary_version == migrations::latest_schema_version()
        ));
        Ok(())
    }

    #[test]
    fn host_token_accounting_markers_are_namespaced() -> anyhow::Result<()> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join("runtime"))?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        store.mark_current_token_accounting(SourceKind::Codex)?;
        store.mark_current_token_accounting_for_host("devbox", SourceKind::Codex)?;
        store.set_meta_value("token_accounting_version.other.codex", "2")?;

        assert_eq!(
            store.token_accounting_version(SourceKind::Codex)?,
            Some(expected_token_accounting_version(SourceKind::Codex))
        );
        assert_eq!(
            store.token_accounting_version_for_host(
                super::super::LOCAL_HOST_ID,
                SourceKind::Codex
            )?,
            store.token_accounting_version(SourceKind::Codex)?
        );
        assert_eq!(
            store.token_accounting_version_for_host("devbox", SourceKind::Codex)?,
            Some(expected_token_accounting_version(SourceKind::Codex))
        );
        assert_eq!(
            store.token_accounting_version_for_host("other", SourceKind::Codex)?,
            Some(2)
        );
        assert_eq!(
            store.token_accounting_version_for_host("missing", SourceKind::Codex)?,
            None
        );
        Ok(())
    }
}
