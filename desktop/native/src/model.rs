use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, Dashboard, HolderKind, LlmusageError, QueryFilter, Store,
    query::StatisticsWindow,
    sources::registered_source_descriptors,
    store::{UsageRevisionObserver, latest_schema_version, read_schema_version},
};
use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior};

use crate::scope::Scope;

pub(crate) mod behavior;
pub(crate) mod export;
pub(crate) mod insights;
pub(crate) mod quota;
pub(crate) mod records;
pub(crate) mod sessions;
pub(crate) mod status;
pub(crate) mod usage;
mod worker;
pub use worker::Cancel;
use worker::{Budget, Task, Workers};

const BUSY_TIMEOUT: Duration = Duration::from_millis(1_500);
const CORE_TIMEOUT: Duration = Duration::from_secs(6);
const LOAD_TIMEOUT: Duration = Duration::from_secs(5);
const SUMMARY_LIMIT: usize = 32;
const SUMMARY_TTL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Summary {
    pub scope: Scope,
    pub cutoff: DateTime<Utc>,
    pub events: u64,
    pub sessions: u64,
    pub active_days: u64,
    pub tokens: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
    pub reasoning: u64,
    pub separate_reasoning: u64,
    pub unclassified: u64,
    pub excess: u64,
    pub cache_read_share: Option<f64>,
    // In-flight import snapshots cannot be reused for a later, separate query.
    pub revision: Option<String>,
    pub priced: u64,
    pub cost: Option<f64>,
    pub timezone: String,
    pub legacy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    TooNew,
    Locked,
    Timeout,
    Cancelled,
    Changed,
    Failed,
}

impl From<LlmusageError> for LoadError {
    fn from(error: LlmusageError) -> Self {
        match error {
            LlmusageError::SchemaTooNew { .. } => Self::TooNew,
            LlmusageError::StaleSessionCursor | LlmusageError::InvalidSessionCursor => {
                Self::Changed
            }
            LlmusageError::LockBusy { .. } | LlmusageError::LockLost => Self::Locked,
            LlmusageError::Cancelled { .. } => Self::Cancelled,
            LlmusageError::Db(error) => error.into(),
            _ => Self::Failed,
        }
    }
}

impl From<rusqlite::Error> for LoadError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Locked,
            Some(ErrorCode::OperationInterrupted) => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

impl From<std::io::Error> for LoadError {
    fn from(_: std::io::Error) -> Self {
        Self::Failed
    }
}

#[derive(Debug, Default)]
pub struct Options {
    pub sources: Vec<(String, String)>,
    pub models: Vec<(String, String)>,
    pub hosts: Vec<(String, String)>,
    pub projects: Vec<(String, String)>,
}

#[derive(Clone, Default)]
pub struct Reader {
    workers: Workers,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    initialized: Mutex<Option<PathBuf>>,
    observer: UsageRevisionObserver,
    summaries: Mutex<SummaryCache>,
}

#[derive(Default)]
struct SummaryCache {
    generation: u64,
    entries: VecDeque<CachedSummary>,
}

struct CachedSummary {
    saved: Instant,
    value: Summary,
}

impl SummaryCache {
    // Both overview and CSV can reuse a summary. The history flag applies
    // across scopes, but only for the same live database revision.
    fn lookup(
        &mut self,
        revision: &str,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        timezone: &str,
        now: Instant,
    ) -> (Option<&Summary>, Option<bool>) {
        while self
            .entries
            .front()
            .is_some_and(|entry| now.duration_since(entry.saved) >= SUMMARY_TTL)
        {
            self.entries.pop_front();
        }
        let mut legacy = None;
        for entry in self.entries.iter().rev() {
            if entry.value.revision.as_deref() != Some(revision) {
                continue;
            }
            legacy = Some(entry.value.legacy);
            if entry.value.scope == *scope
                && entry.value.cutoff == cutoff
                && entry.value.timezone == timezone
            {
                return (Some(&entry.value), legacy);
            }
        }
        (None, legacy)
    }

    fn publish(&mut self, generation: u64, value: &Summary) {
        if generation != self.generation {
            return;
        }
        if self.entries.len() == SUMMARY_LIMIT {
            self.entries.pop_front();
        }
        self.entries.push_back(CachedSummary {
            saved: Instant::now(),
            value: value.clone(),
        });
    }
}

impl State {
    fn prepare(&self, store: &mut Store, task: &Task) -> Result<(), LoadError> {
        // Serialize first contact only. Once initialized, reads must not take
        // the writer lease or invalidate the cache by updating worker_lock.
        let mut initialized = self.initialized.lock().map_err(|_| LoadError::Failed)?;
        task.check()?;
        let _probe = if store.paths.db_path.try_exists()? {
            // Pin the junction target before probing. An alias redirected mid-read
            // must not send a subsequent WAL open to a different, newer database.
            store.paths.db_path = store.paths.db_path.canonicalize()?;
            let probe = Connection::open_with_flags(
                &store.paths.db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            probe.busy_timeout(BUSY_TIMEOUT)?;
            let version = read_schema_version(&probe)?;
            if version > latest_schema_version() {
                return Err(LoadError::TooNew);
            }
            if version == latest_schema_version()
                && initialized.as_ref() == Some(&store.paths.db_path)
            {
                return Ok(());
            }

            // The Store lock normally waits up to 30s for SQLite contention.
            task.check()?;
            let mut db = store.open_connection_with_busy_timeout(BUSY_TIMEOUT)?;
            db.transaction_with_behavior(TransactionBehavior::Immediate)?
                .rollback()?;
            Some(probe)
        } else {
            None
        };

        task.check()?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
        task.check()?;
        let _heartbeat = lock.start_default_heartbeat();
        lock.fenced_store().bootstrap()?;
        *initialized = Some(store.paths.db_path.canonicalize()?);
        Ok(())
    }

    fn revision(&self, store: &Store) -> Result<String, LoadError> {
        // Keep one observer alive: SQLite data_version is connection-local.
        // Its token also covers file replacement and the persisted usage ID.
        let observed = self.observer.observe_runtime(store)?;
        if observed.schema_version > latest_schema_version() {
            return Err(LoadError::TooNew);
        }
        if observed.schema_version < latest_schema_version() {
            return Err(LoadError::Changed);
        }
        observed.statistics_revision.ok_or(LoadError::Failed)
    }

    // None means the revision fence moved, not a stale cursor or a query error.
    fn validated<T>(
        &self,
        paths: AppPaths,
        task: &Task,
        query: impl FnOnce(&Read<'_>) -> Result<T, LoadError>,
    ) -> Result<Option<T>, LoadError> {
        let mut store = Store::new(&paths)?;
        self.prepare(&mut store, task)?;
        task.check()?;
        let revision = self.revision(&store)?;
        task.check()?;
        let result = query(&Read {
            store: &store,
            task,
            revision: &revision,
            state: self,
        });
        task.check()?;
        // Re-observe the configured path, not just the pinned file.
        store.paths.db_path = paths.db_path;
        if self.revision(&store)? != revision {
            return Ok(None);
        }
        result.map(Some)
    }
}

struct Read<'a> {
    store: &'a Store,
    task: &'a Task,
    revision: &'a str,
    state: &'a State,
}

impl Read<'_> {
    fn dashboard(&self, window: StatisticsWindow) -> Result<Dashboard, LoadError> {
        self.task.check()?;
        let dashboard = Dashboard::open_with_busy_timeout(self.store, BUSY_TIMEOUT)?
            .with_statistics_window(window);
        self.task.register(dashboard.interrupt_handle())?;
        Ok(dashboard)
    }
}

impl Reader {
    // Secondary panels, including session sorts and local retries, share the
    // same admission limit whether their revision is pinned or restartable.
    fn read<T: Send + 'static>(
        &self,
        paths: &AppPaths,
        cancel: &Cancel,
        query: impl FnOnce(&Read<'_>) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        self.read_once(paths, cancel, Budget::section(LOAD_TIMEOUT), query)
    }

    fn read_projection<T: Send + 'static>(
        &self,
        paths: &AppPaths,
        cancel: &Cancel,
        query: impl FnMut(&Read<'_>) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        self.project(paths, cancel, Budget::section(LOAD_TIMEOUT), query)
    }

    // Requests bound to a previous summary, selection or cursor cannot move
    // to a newer revision. Report the change to their owner instead.
    fn read_once<T: Send + 'static>(
        &self,
        paths: &AppPaths,
        cancel: &Cancel,
        budget: Budget,
        query: impl FnOnce(&Read<'_>) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        let paths = paths.clone();
        let state = self.state.clone();
        self.workers.run_with(cancel, budget, move |task| {
            state
                .validated(paths, task, query)?
                .ok_or(LoadError::Changed)
        })
    }

    // Independent projections can restart once on a concurrent commit. Use
    // a fresh interrupt handle but keep the original deadline and cancel token.
    fn project<T: Send + 'static>(
        &self,
        paths: &AppPaths,
        cancel: &Cancel,
        budget: Budget,
        mut query: impl FnMut(&Read<'_>) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        for _ in 0..2 {
            let paths = paths.clone();
            let state = self.state.clone();
            let (result, retry) = self.workers.run_with(cancel, budget, move |task| {
                let result = state.validated(paths, task, &mut query)?;
                Ok((result, query))
            })?;
            if let Some(value) = result {
                return Ok(value);
            }
            query = retry;
        }
        Err(LoadError::Changed)
    }

    /// During a local import the database revision can advance on every shard.
    /// Publish a single committed snapshot, never cache it or mix it with a
    /// later distribution. The job's terminal event requests a normal refresh.
    pub fn import_summary(
        &self,
        paths: &AppPaths,
        scope: Scope,
        cutoff: DateTime<Utc>,
        cancel: &Cancel,
    ) -> Result<Summary, LoadError> {
        let paths = paths.clone();
        let state = self.state.clone();
        self.workers.run(cancel, CORE_TIMEOUT, move |task| {
            let mut store = Store::new(&paths)?;
            state.prepare(&mut store, task)?;
            let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            task.check()?;
            let dashboard = Dashboard::open_with_busy_timeout(&store, BUSY_TIMEOUT)?
                .with_statistics_window(resolved.window);
            task.register(dashboard.interrupt_handle())?;
            let summary = summarize(
                &dashboard,
                &resolved.filter,
                scope,
                cutoff,
                resolved.timezone,
                None,
                None,
            )?;
            if store.paths.db_path != paths.db_path.canonicalize()? {
                return Err(LoadError::Changed);
            }
            Ok(summary)
        })
    }

    /// Metadata only, on a background thread. The same observer is used by
    /// the original view and its return path, including file replacement.
    pub(crate) fn current_revision(&self, paths: &AppPaths) -> Result<String, LoadError> {
        self.state.revision(&Store::new(paths)?)
    }

    pub(crate) fn invalidate_summaries(&self) {
        let mut cache = self.state.summaries.lock().expect("summary cache poisoned");
        cache.generation += 1;
        cache.entries.clear();
    }

    pub fn summary(
        &self,
        paths: &AppPaths,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        cancel: &Cancel,
    ) -> Result<Summary, LoadError> {
        let budget = Budget::foreground(CORE_TIMEOUT);
        let requested = scope.clone();
        let (summary, miss) = self.project(paths, cancel, budget, move |read| {
            let resolved = requested.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            let mut cache = read.state.summaries.lock().map_err(|_| LoadError::Failed)?;
            let (hit, legacy) = cache.lookup(
                read.revision,
                &requested,
                cutoff,
                &resolved.timezone,
                Instant::now(),
            );
            if let Some(summary) = hit {
                return Ok((summary.clone(), None));
            }
            let generation = cache.generation;
            drop(cache);
            let dashboard = read.dashboard(resolved.window)?;
            let summary = summarize(
                &dashboard,
                &resolved.filter,
                requested.clone(),
                cutoff,
                resolved.timezone,
                legacy,
                Some(read.revision),
            )?;
            Ok((summary, Some(generation)))
        })?;

        // Publish only after the worker met its deadline, was not cancelled
        // and observed the same database revision at both ends of the read.
        if let Some(generation) = miss {
            let mut cache = self.state.summaries.lock().map_err(|_| LoadError::Failed)?;
            cache.publish(generation, &summary);
        }
        Ok(summary)
    }

    pub fn options(&self, paths: &AppPaths, cancel: &Cancel) -> Result<Options, LoadError> {
        let budget = Budget::foreground(LOAD_TIMEOUT);
        self.project(paths, cancel, budget, |read| {
            let dashboard = read.dashboard(StatisticsWindow::default())?;
            let filter = QueryFilter::default();
            let sources = dashboard
                .source_options(&filter)?
                .into_iter()
                .filter_map(|key| {
                    let source = registered_source_descriptors()
                        .iter()
                        .find(|s| s.stable_id == key)?;
                    Some(option(key, source.display_name.to_owned()))
                })
                .collect();
            read.task.check()?;
            let models = dashboard
                .model_breakdown(&filter)?
                .into_iter()
                .map(|row| (row.model.clone(), row.model))
                .collect();
            read.task.check()?;
            let hosts = dashboard
                .host_breakdown(&filter)?
                .into_iter()
                .map(|row| option(row.host_id, row.label))
                .collect();
            read.task.check()?;
            let projects = dashboard
                .project_breakdown(&filter)?
                .into_iter()
                .map(|row| option(row.project_hash, row.project_label))
                .collect();
            Ok(Options {
                sources,
                models,
                hosts,
                projects,
            })
        })
    }
}

fn option(key: String, label: String) -> (String, String) {
    if label.trim().is_empty() {
        (key.clone(), key)
    } else {
        (key, label)
    }
}

fn summarize(
    dashboard: &Dashboard,
    filter: &QueryFilter,
    scope: Scope,
    cutoff: DateTime<Utc>,
    timezone: String,
    legacy: Option<bool>,
    revision: Option<&str>,
) -> Result<Summary, LoadError> {
    let (totals, legacy) = match legacy {
        Some(legacy) => (dashboard.statistics_summary(filter)?, legacy),
        None => dashboard.statistics_summary_with_history(filter)?,
    };
    let count = |value| u64::try_from(value).map_err(|_| LoadError::Failed);
    Ok(Summary {
        scope,
        cutoff,
        events: count(totals.event_count)?,
        sessions: count(totals.session_count)?,
        active_days: count(totals.active_days)?,
        tokens: count(totals.total_tokens)?,
        input: count(totals.input_tokens)?,
        output: count(totals.output_tokens)?,
        cache_read: count(totals.cache_read_tokens)?,
        cache_creation: count(totals.cache_creation_tokens)?,
        reasoning: count(totals.reasoning_output_tokens)?,
        separate_reasoning: count(totals.separate_reasoning_tokens)?,
        unclassified: count(totals.unclassified_tokens)?,
        excess: count(totals.excess_tokens)?,
        cache_read_share: totals.cache_read_share,
        revision: revision.map(str::to_owned),
        priced: count(totals.priced_records)?,
        cost: totals.cost_usd,
        timezone,
        legacy,
    })
}

#[cfg(test)]
mod scenarios;

#[cfg(test)]
mod tests {
    use super::*;
    use llmusage::{ReportTimezone, SourceKind};

    fn overview(paths: &AppPaths) -> Result<Summary, LoadError> {
        Reader::default().summary(
            paths,
            &Scope::default(),
            "2026-12-27T08:26:09Z".parse().unwrap(),
            &Cancel::default(),
        )
    }

    #[test]
    fn newer_schema_is_rejected_before_journal_or_worker_lock_changes() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        rusqlite::Connection::open(&paths.db_path)?.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta VALUES ('schema_version', '999999');",
        )?;
        let before = std::fs::read(&paths.db_path)?;
        assert_eq!(overview(&paths).unwrap_err(), LoadError::TooNew);
        assert_eq!(std::fs::read(&paths.db_path)?, before);
        Ok(())
    }

    #[test]
    fn busy_store_and_unreadable_summary_do_not_look_empty() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
        assert_eq!(overview(&paths).unwrap_err(), LoadError::Locked);
        drop(lock);

        let db = store.open_connection()?;
        db.execute_batch("BEGIN IMMEDIATE")?;
        assert_eq!(overview(&paths).unwrap_err(), LoadError::Locked);
        db.execute_batch("ROLLBACK; DROP TABLE usage_event")?;
        assert_eq!(overview(&paths).unwrap_err(), LoadError::Failed);
        Ok(())
    }

    #[test]
    fn first_launch_initializes_an_empty_local_profile() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().join("profile"))?;
        let summary = overview(&paths).unwrap();
        assert_eq!(
            (summary.events, summary.sessions, summary.tokens),
            (0, 0, 0)
        );
        assert_eq!((summary.priced, summary.cost), (0, None));
        assert!(!summary.legacy);
        if let Ok(name) = iana_time_zone::get_timezone()
            && name.parse().map(ReportTimezone::Iana).is_ok()
        {
            assert_eq!(summary.timezone, name);
        } else {
            assert!(summary.timezone.starts_with("UTC"));
        }
        Store::new(&paths)?.require_initialized()?;
        Ok(())
    }

    #[test]
    fn old_history_stays_visible_and_unpriced_is_not_zero() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        store.set_meta_value("token_accounting_version.codex", "2")?;
        let db = store.open_connection()?;
        db.execute_batch(
            "INSERT INTO usage_event(event_key, source, model, session_id, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, created_at, pricing_status, cost_with_cache_usd)
             VALUES ('old','codex','A','s','2024-08-01T12:00:00Z','',4,0,0,3,1,7,'','unpriced',0);",
        )?;
        let unknown = overview(&paths).unwrap();
        assert!(unknown.legacy);
        assert_eq!((unknown.events, unknown.tokens), (1, 7));
        assert_eq!((unknown.priced, unknown.cost), (0, None));
        assert_eq!(store.token_accounting_version(SourceKind::Codex)?, Some(2));

        db.execute("UPDATE usage_event SET pricing_status='static'", [])?;
        let free = overview(&paths).unwrap();
        assert!(free.legacy);
        assert_eq!((free.events, free.tokens), (1, 7));
        assert_eq!((free.priced, free.cost), (1, Some(0.0)));
        Ok(())
    }

    #[test]
    fn overview_keeps_authoritative_totals_sessions_and_partial_cost() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().join("profile"))?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        store.mark_current_token_accounting(SourceKind::Codex)?;
        store.mark_current_token_accounting(SourceKind::Claude)?;
        store.open_connection()?.execute_batch(
            "INSERT INTO usage_event(event_key, source, model, session_id, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, created_at, pricing_status, cost_with_cache_usd)
             VALUES ('a','codex','A',' one ','2023-01-03T10:00:00Z','',10,20,0,4,2,37,'','static',0.125),
                    ('b','codex','B','one','2026-12-26T02:00:00Z','',1,0,0,2,1,3,'','snapshot',0),
                    ('c','claude','C','one','2026-12-27T08:26:08Z','',2,1,5,0,0,8,'','unpriced',99);",
        )?;

        let reader = Reader::default();
        let cutoff = "2026-12-27T08:26:09Z".parse()?;
        let read = || {
            reader
                .summary(&paths, &Scope::default(), cutoff, &Cancel::default())
                .unwrap()
        };
        let summary = read();
        assert_eq!(
            (summary.events, summary.sessions, summary.tokens),
            (3, 2, 48)
        );
        assert_eq!(
            (summary.input, summary.output, summary.reasoning),
            (13, 6, 3)
        );
        assert_eq!((summary.cache_read, summary.cache_creation), (21, 5));
        assert_eq!(summary.cache_read_share, Some(21. / 39.));
        assert_eq!(summary.separate_reasoning, 0);
        assert_eq!((summary.unclassified, summary.excess), (3, 0));
        assert_eq!((summary.priced, summary.cost), (2, Some(0.125)));
        assert!(!summary.legacy);

        // Opposing component errors must remain visible even if the net gap
        // is zero. Zero-token records still belong to the sample.
        store
            .open_connection()?
            .execute_batch("UPDATE usage_event SET total_tokens=0 WHERE event_key='b';")?;
        let revised = read();
        assert_eq!((revised.events, revised.tokens), (3, 45));
        assert_eq!((revised.unclassified, revised.excess), (3, 3));
        assert_ne!(summary.revision, revised.revision);
        Ok(())
    }
}
