//! `source_file` state machine: `live` / `missing` / `deleted_by_user`.
//!
//! Records every candidate file llmusage has seen for file-backed sources
//! (codex / claude). Streaming sources without a per-file identity (opencode)
//! do not participate.
//!
//! Three states (D15, ADR 0006):
//!
//! - `live` — the file was seen in the most recent sync run.
//! - `missing` — previously live, but not seen in the latest run; ccr-ui
//!   surfaces this as "may have been moved/deleted on disk".
//! - `deleted_by_user` — the user explicitly forgot the file via
//!   `diagnostics --forget-file` / `POST /api/diagnostics/forget`.
//!
//! Transitions:
//!
//! - (no row)         + observed   → live
//! - live             + not seen   → missing
//! - missing          + observed   → live (resurrect)
//! - any              + user mark  → deleted_by_user (cursor row also dropped)
//! - deleted_by_user  + observed   → live (resurrect)

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use rusqlite::{Connection, Transaction, params};
use serde::Serialize;

use crate::{
    error::Result,
    models::{SourceKind, UsageTokens},
    util::now_utc,
};

use super::Store;

/// State string stored in `source_file.state` for files seen this run.
pub const STATE_LIVE: &str = "live";
/// State string for files previously seen but not seen this run.
pub const STATE_MISSING: &str = "missing";
/// State string for files the user explicitly removed via diagnostics.
pub const STATE_DELETED: &str = "deleted_by_user";

/// Per-source counts grouped by `source_file.state`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct SourceFileStateCounts {
    /// Number of rows currently in `live` state.
    pub live: u64,
    /// Number of rows currently in `missing` state.
    pub missing: u64,
    /// Number of rows currently in `deleted_by_user` state.
    pub deleted: u64,
}

/// Per-source rebuild safety signal derived from persisted source-file rows.
///
/// A source is lossy to rebuild when it has imported `usage_event` rows and at
/// least one source file previously tracked by `source_file.file_path` is no
/// longer present on disk. In that case a source-level rebuild would delete
/// rows before the parser can re-read every historical input.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LossyRebuildRisk {
    /// Host this risk row belongs to.
    pub host_id: String,
    /// Source this risk row belongs to.
    pub source: SourceKind,
    /// Number of `source_file` paths for this source that are missing on disk
    /// at the time of inspection. This is independent from the persisted
    /// `state='missing'` count, which is only updated after sync sweeps.
    pub missing_file_count: u64,
    /// Number of imported rows that the lossy rebuild guard protects from a
    /// source-level destructive reset. Zero means the guard will not block.
    pub protected_event_count: u64,
}

impl LossyRebuildRisk {
    /// Returns true when a destructive rebuild should be refused by default.
    pub fn has_risk(&self) -> bool {
        self.missing_file_count > 0 && self.protected_event_count > 0
    }
}

/// Borrowed view onto the `source_file` surface of [`Store`].
///
/// Created via [`Store::source_files`]; re-uses the parent `&Store` without
/// cloning (matches the other XxxStore facades).
pub struct SourceFileStore<'a> {
    store: &'a Store,
}

pub(crate) struct StoredGrokTurn {
    pub key: String,
    pub tokens: UsageTokens,
    pub event_at: String,
    pub model: String,
}

impl<'a> SourceFileStore<'a> {
    pub(super) fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// Returns the count of rows in each state for one source on one host.
    pub fn counts(&self, source: SourceKind, host_id: &str) -> Result<SourceFileStateCounts> {
        let conn = self.store.open_connection()?;
        counts_with_conn(&conn, source.as_str(), host_id)
    }

    /// Returns every sidecar path previously observed for one source on one host.
    pub fn tracked_paths(&self, source: SourceKind, host_id: &str) -> Result<Vec<String>> {
        if self.store.emit_only() {
            return Ok(Vec::new());
        }
        let conn = self.store.open_connection()?;
        let mut stmt = conn.prepare(
            "SELECT file_path FROM source_file WHERE source = ?1 AND host_id = ?2 ORDER BY file_path ASC",
        )?;
        let rows = stmt.query_map(params![source.as_str(), host_id], |row| {
            row.get::<_, String>(0)
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Owners of local native Antigravity requests across the three products.
    pub(crate) fn antigravity_event_owners(&self) -> Result<HashMap<String, String>> {
        if self.store.emit_only() {
            return Ok(HashMap::new());
        }
        let connection = self.store.open_connection()?;
        let mut existing = connection.prepare(
            "SELECT event_key, source FROM usage_event WHERE host_id='local' AND source IN ('antigravity','antigravity_ide','antigravity_app') AND COALESCE(source_path_hash,'')<>''")?;
        Ok(existing
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Can every attributed local request be replayed with the stored channels?
    pub(crate) fn antigravity_history_reproduced(
        &self,
        source: SourceKind,
        events: &[crate::models::UsageEvent],
    ) -> Result<bool> {
        let current: HashMap<_, _> = events
            .iter()
            .map(|e| (e.event_key.as_str(), &e.tokens))
            .collect();
        let conn = self.store.open_connection()?;
        let mut statement = conn.prepare(
            "SELECT event_key, input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens FROM usage_event
             WHERE host_id='local' AND source=?1 AND COALESCE(source_path_hash,'')<>''",
        )?;
        let mut rows = statement.query([source.as_str()])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let Some(tokens) = key.strip_prefix("local:").and_then(|id| current.get(id)) else {
                return Ok(false);
            };
            let channels = [
                tokens.input_tokens,
                tokens.cache_read_tokens,
                tokens.cache_creation_tokens,
                tokens.output_tokens,
                tokens.reasoning_output_tokens,
                tokens.total_tokens,
            ];
            for (index, expected) in channels.into_iter().enumerate() {
                if row.get::<_, i64>(index + 1)? != expected {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Certified local turns used to guard a Grok session replay against incomplete snapshots.
    pub(crate) fn grok_session_usage(&self, path_hash: &str) -> Result<Vec<StoredGrokTurn>> {
        if self.store.emit_only() {
            return Ok(Vec::new());
        }
        let conn = self.store.open_connection()?;
        let mut stmt = conn.prepare(
            "SELECT substr(event_key, length(host_id) + 2), input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens, event_at, model
             FROM usage_event WHERE source = 'grok' AND host_id = 'local' AND source_path_hash = ?1",
        )?;
        let rows = stmt.query_map([path_hash], |row| {
            Ok(StoredGrokTurn {
                key: row.get(0)?,
                event_at: row.get(7)?,
                model: row.get(8)?,
                tokens: UsageTokens {
                    input_tokens: row.get(1)?,
                    cache_read_tokens: row.get(2)?,
                    cache_creation_tokens: row.get(3)?,
                    output_tokens: row.get(4)?,
                    reasoning_output_tokens: row.get(5)?,
                    total_tokens: row.get(6)?,
                },
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Promotes any `live` rows for this source whose `last_seen_at` is older
    /// than `run_started_at` to `missing`.
    ///
    /// Called once per parser by the sync driver after the parser's last
    /// `commit_shard` returns. Returns the number of rows transitioned.
    pub fn sweep_missing(
        &self,
        source: SourceKind,
        host_id: &str,
        run_started_at: &str,
    ) -> Result<usize> {
        if self.store.emit_only() {
            return Ok(0);
        }
        self.store.write_transaction(|tx| {
            update_missing_with_conn(tx, source.as_str(), host_id, run_started_at)
        })
    }

    /// A changed discovery root is not evidence of deletion. Restrict the
    /// local sweep to absent files under the directories actually visited.
    pub(crate) fn sweep_local(
        &self,
        source: SourceKind,
        roots: &[std::path::PathBuf],
        started: &str,
    ) -> Result<usize> {
        if self.store.emit_only() || roots.is_empty() {
            return Ok(0);
        }
        let conn = self.store.open_connection()?;
        let mut stmt = conn.prepare(
            "SELECT file_path FROM source_file WHERE source=?1 AND host_id='local'
               AND state='live' AND (last_seen_at IS NULL OR last_seen_at < ?2)",
        )?;
        let paths = stmt.query_map(params![source.as_str(), started], |row| {
            row.get::<_, String>(0)
        })?;
        let mut missing = Vec::new();
        for row in paths {
            let path = row?;
            if roots.iter().any(|root| Path::new(&path).starts_with(root))
                && matches!(std::fs::metadata(&path), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                missing.push(path);
            }
        }
        if missing.is_empty() {
            return Ok(0);
        }
        self.store.write_transaction(|tx| {
            let mut update = tx.prepare(
                "UPDATE source_file SET state='missing', last_state_change_at=?4
                WHERE source=?1 AND host_id='local' AND file_path=?2 AND state='live'
                AND (last_seen_at IS NULL OR last_seen_at < ?3)",
            )?;
            let mut changed = 0;
            let now = now_utc();
            for path in &missing {
                changed += update.execute(params![source.as_str(), path, started, now])?;
            }
            Ok(changed)
        })
    }

    /// Marks all candidate files enumerated for this source as observed before
    /// running the missing sweep.
    ///
    /// Incremental parsers only commit shards for files that changed. Without
    /// this all-candidate inventory, a hot sync would leave unchanged files
    /// with an older `last_seen_at` and the sweep would incorrectly mark them
    /// `missing`.
    pub fn mark_inventory_seen(
        &self,
        source: SourceKind,
        host_id: &str,
        file_paths: &[String],
        seen_at: &str,
    ) -> Result<()> {
        if self.store.emit_only() || file_paths.is_empty() {
            return Ok(());
        }
        self.store.write_transaction(|tx| {
            upsert_live_in_tx(tx, source.as_str(), host_id, file_paths, seen_at)
        })?;
        Ok(())
    }

    pub(crate) fn local_ids_covered(
        &self,
        source: SourceKind,
        ids: &HashSet<String>,
    ) -> Result<bool> {
        let conn = self.store.open_connection()?;
        let mut query =
            conn.prepare("SELECT event_key FROM usage_event WHERE host_id='local' AND source=?1")?;
        let prefix = format!("local:{}:", source.as_str());
        let mut rows = query.query([source.as_str()])?;
        while let Some(row) = rows.next()? {
            let key = row.get::<_, String>(0)?;
            if !key.strip_prefix(&prefix).is_some_and(|id| ids.contains(id)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Computes whether rebuilding one source on one host would discard imported
    /// usage that cannot be reconstructed from the current filesystem.
    pub fn lossy_rebuild_risk(
        &self,
        source: SourceKind,
        host_id: &str,
    ) -> Result<LossyRebuildRisk> {
        let conn = self.store.open_connection()?;
        lossy_rebuild_risk_with_conn(&conn, source, host_id)
    }

    /// Computes rebuild risk rows for every host/source currently tracked in
    /// `source_file`, ordered by host then source id. Unknown legacy source ids
    /// are ignored so diagnostics stays forward-compatible with old data.
    pub fn lossy_rebuild_risks(&self) -> Result<Vec<LossyRebuildRisk>> {
        let conn = self.store.open_connection()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT DISTINCT host_id, source
            FROM source_file
            ORDER BY host_id ASC, source ASC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut risks = Vec::new();
        for row in rows {
            let (host_id, raw) = row?;
            if let Some(source) = SourceKind::parse_id(&raw) {
                risks.push(lossy_rebuild_risk_with_conn(&conn, source, &host_id)?);
            }
        }
        Ok(risks)
    }
}

/// Counts source_file rows by state on a caller-supplied connection.
///
/// Lets `Dashboard::diagnostics` read live/missing/deleted totals on the same
/// connection that already holds the WAL read lock.
pub(crate) fn counts_with_conn(
    conn: &Connection,
    source: &str,
    host_id: &str,
) -> Result<SourceFileStateCounts> {
    let mut stmt = conn.prepare(
        r#"
        SELECT state, COUNT(*)
        FROM source_file
        WHERE source = ?1 AND host_id = ?2
        GROUP BY state
        "#,
    )?;
    let mut counts = SourceFileStateCounts::default();
    let mapped = stmt.query_map(params![source, host_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in mapped {
        let (state, count) = row?;
        let count = count.max(0) as u64;
        match state.as_str() {
            STATE_LIVE => counts.live = count,
            STATE_MISSING => counts.missing = count,
            STATE_DELETED => counts.deleted = count,
            _ => {}
        }
    }
    Ok(counts)
}

fn lossy_rebuild_risk_with_conn(
    conn: &Connection,
    source: SourceKind,
    host_id: &str,
) -> Result<LossyRebuildRisk> {
    let source_id = source.as_str();
    let total_events = conn
        .query_row(
            "SELECT COUNT(*) FROM usage_event WHERE source = ?1 AND host_id = ?2",
            params![source_id, host_id],
            |row| row.get::<_, i64>(0),
        )?
        .max(0) as u64;

    let mut stmt = conn.prepare(
        r#"
        SELECT file_path
        FROM source_file
        WHERE source = ?1 AND host_id = ?2
        "#,
    )?;
    let rows = stmt.query_map(params![source_id, host_id], |row| row.get::<_, String>(0))?;

    let mut seen_paths = HashSet::<String>::new();
    let mut missing_file_count = 0u64;
    for row in rows {
        let file_path = row?;
        if !seen_paths.insert(file_path.clone()) {
            continue;
        }
        if !Path::new(&file_path).exists() {
            missing_file_count += 1;
        }
    }

    Ok(LossyRebuildRisk {
        host_id: host_id.to_string(),
        source,
        missing_file_count,
        protected_event_count: if missing_file_count > 0 {
            total_events
        } else {
            0
        },
    })
}

/// Upserts `source_file` rows to the `live` state inside the given transaction.
///
/// Used by `commit_shard` so the source_file write lands in the same atomic
/// transaction as events / cursors. Resurrects `missing` and `deleted_by_user`
/// rows when the user-deleted file reappears on disk (D15 resurrect rule).
///
/// `seen_at` is the run start timestamp; `update_missing_with_conn` later
/// uses it to decide which old `live` rows fall back to `missing`.
pub(crate) fn upsert_live_in_tx(
    tx: &Transaction<'_>,
    source: &str,
    host_id: &str,
    file_paths: &[String],
    seen_at: &str,
) -> Result<()> {
    if file_paths.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r#"
        INSERT INTO source_file(
            host_id, source, file_path, state, last_seen_at, last_state_change_at
        )
        VALUES (?1, ?2, ?3, 'live', ?4, ?4)
        ON CONFLICT(host_id, source, file_path) DO UPDATE SET
            state = 'live',
            last_seen_at = excluded.last_seen_at,
            last_state_change_at = CASE
                WHEN source_file.state = 'live'
                    THEN source_file.last_state_change_at
                ELSE excluded.last_state_change_at
            END
        "#,
    )?;
    for path in file_paths {
        stmt.execute(params![host_id, source, path, seen_at])?;
    }
    Ok(())
}

/// Promotes stale `live` rows to `missing` after a sync run completes.
///
/// A row is stale when its `last_seen_at` is strictly older than the run's
/// start timestamp (or NULL — only possible for legacy data that predates the
/// state machine). Returns the number of rows transitioned, mostly for tests.
pub(crate) fn update_missing_with_conn(
    conn: &Connection,
    source: &str,
    host_id: &str,
    run_started_at: &str,
) -> Result<usize> {
    let updated = conn.execute(
        r#"
        UPDATE source_file
        SET state = 'missing',
            last_state_change_at = ?4
        WHERE source = ?1
          AND host_id = ?2
          AND state = 'live'
          AND (last_seen_at IS NULL OR last_seen_at < ?3)
        "#,
        params![source, host_id, run_started_at, now_utc()],
    )?;
    Ok(updated)
}

/// Removes all `source_file` rows belonging to one source. Called from
/// `reset_for_source_tx`; not a general cleanup API.
pub(crate) fn delete_for_source_in_tx(
    tx: &Transaction<'_>,
    source: &str,
    host_id: &str,
) -> Result<()> {
    tx.execute(
        "DELETE FROM source_file WHERE source = ?1 AND host_id = ?2",
        params![source, host_id],
    )?;
    Ok(())
}

impl Store {
    /// Borrowed view onto the `source_file` surface.
    pub fn source_files(&self) -> SourceFileStore<'_> {
        SourceFileStore::new(self)
    }

    /// Marks one file as `deleted_by_user` and removes its `source_cursor`
    /// row in a single transaction (D15 user-forget entry).
    ///
    /// The next sync run will resurrect it back to `live` if the file is
    /// still present on disk; that's intentional — "forget" is not "ban".
    pub fn mark_source_file_deleted(
        &self,
        source: SourceKind,
        host_id: &str,
        file_path: &str,
    ) -> Result<()> {
        self.write_transaction(|tx| {
            let now = now_utc();
            tx.execute(
                r#"
            INSERT INTO source_file(
                host_id, source, file_path, state, last_seen_at, last_state_change_at
            )
            VALUES (?1, ?2, ?3, 'deleted_by_user', NULL, ?4)
            ON CONFLICT(host_id, source, file_path) DO UPDATE SET
                state = 'deleted_by_user',
                last_state_change_at = excluded.last_state_change_at
            "#,
                params![host_id, source.as_str(), file_path, now],
            )?;
            tx.execute(
                "DELETE FROM source_cursor WHERE host_id = ?1 AND source = ?2 AND file_path = ?3",
                params![host_id, source.as_str(), file_path],
            )?;
            Ok(())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{models::SourceKind, paths::AppPaths};
    use tempfile::TempDir;

    fn make_store() -> anyhow::Result<(TempDir, Store)> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().to_path_buf())?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        Ok((temp, store))
    }

    fn upsert_live(
        store: &Store,
        source: &str,
        host_id: &str,
        paths: &[&str],
        seen_at: &str,
    ) -> Result<()> {
        let mut conn = store.open_connection()?;
        let tx = conn.transaction()?;
        let owned: Vec<String> = paths.iter().map(|p| (*p).to_string()).collect();
        upsert_live_in_tx(&tx, source, host_id, &owned, seen_at)?;
        tx.commit()?;
        Ok(())
    }

    /// Transition 1: (no row) + observed → live.
    #[test]
    fn unseen_to_live_on_first_observation() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        upsert_live(
            &store,
            "codex",
            "local",
            &["/x.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(
            counts,
            SourceFileStateCounts {
                live: 1,
                missing: 0,
                deleted: 0,
            }
        );
        Ok(())
    }

    /// Transition 2: live + not seen this run → missing.
    #[test]
    fn live_becomes_missing_when_not_seen() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        upsert_live(
            &store,
            "codex",
            "local",
            &["/a.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;

        let conn = store.open_connection()?;
        let updated = update_missing_with_conn(&conn, "codex", "local", "2026-05-08T01:00:00Z")?;
        assert_eq!(updated, 1, "the stale live row should transition");

        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.live, 0);
        assert_eq!(counts.missing, 1);
        Ok(())
    }

    /// Transition 3: missing + observed again → live (resurrect).
    #[test]
    fn missing_resurrects_when_seen_again() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        upsert_live(
            &store,
            "codex",
            "local",
            &["/a.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;
        {
            let conn = store.open_connection()?;
            update_missing_with_conn(&conn, "codex", "local", "2026-05-08T01:00:00Z")?;
        }
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.missing, 1);

        upsert_live(
            &store,
            "codex",
            "local",
            &["/a.jsonl"],
            "2026-05-08T02:00:00Z",
        )?;
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.live, 1);
        assert_eq!(counts.missing, 0);
        Ok(())
    }

    /// Transition 4: live + user mark → deleted_by_user (cursor also dropped).
    #[test]
    fn live_becomes_deleted_when_user_marks_it() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        upsert_live(
            &store,
            "codex",
            "local",
            &["/a.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;

        // Seed a matching cursor row to validate the join-deletion behavior.
        {
            let conn = store.open_connection()?;
            conn.execute(
                r#"
                INSERT INTO source_cursor(
                    host_id, source, cursor_key, file_path, updated_at
                ) VALUES ('local', 'codex', 'cursor:/a.jsonl', '/a.jsonl', '2026-05-08T00:00:00Z')
                "#,
                [],
            )?;
        }

        store.mark_source_file_deleted(SourceKind::Codex, "local", "/a.jsonl")?;
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.live, 0);
        assert_eq!(counts.deleted, 1);

        let conn = store.open_connection()?;
        let cursor_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM source_cursor WHERE source = 'codex' AND file_path = '/a.jsonl'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(cursor_count, 0, "cursor row should be cleared atomically");
        Ok(())
    }

    /// Transition 5: deleted_by_user + observed again → live (resurrect).
    /// Forget is not ban; if the file reappears on disk it is processed again.
    #[test]
    fn deleted_resurrects_when_seen_again() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        store.mark_source_file_deleted(SourceKind::Codex, "local", "/a.jsonl")?;
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.deleted, 1);

        upsert_live(
            &store,
            "codex",
            "local",
            &["/a.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;
        let counts = store.source_files().counts(SourceKind::Codex, "local")?;
        assert_eq!(counts.live, 1);
        assert_eq!(counts.deleted, 0);
        Ok(())
    }

    #[test]
    fn same_file_path_can_exist_under_two_hosts() -> anyhow::Result<()> {
        let (_tmp, store) = make_store()?;
        store.hosts().upsert(&crate::store::Host {
            host_id: "devbox".to_string(),
            label: "devbox".to_string(),
            transport: "ssh".to_string(),
            ssh_target: Some("me@devbox".to_string()),
            command: "llmusage".to_string(),
            added_at: "2026-08-20T00:00:00Z".to_string(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        })?;
        upsert_live(
            &store,
            "codex",
            "local",
            &["/shared.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;
        upsert_live(
            &store,
            "codex",
            "devbox",
            &["/shared.jsonl"],
            "2026-05-08T00:00:00Z",
        )?;
        {
            let conn = store.open_connection()?;
            conn.execute(
                r#"
                INSERT INTO source_cursor(host_id, source, cursor_key, file_path, updated_at)
                VALUES ('local', 'codex', '/shared.jsonl', '/shared.jsonl', '2026-05-08T00:00:00Z'),
                       ('devbox', 'codex', '/shared.jsonl', '/shared.jsonl', '2026-05-08T00:00:00Z')
                "#,
                [],
            )?;
        }
        assert_eq!(
            store
                .source_files()
                .counts(SourceKind::Codex, "local")?
                .live,
            1
        );
        assert_eq!(
            store
                .source_files()
                .counts(SourceKind::Codex, "devbox")?
                .live,
            1
        );
        let conn = store.open_connection()?;
        let cursor_hosts: i64 = conn.query_row(
            "SELECT COUNT(*) FROM source_cursor WHERE source = 'codex' AND file_path = '/shared.jsonl'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(cursor_hosts, 2);
        Ok(())
    }
}
