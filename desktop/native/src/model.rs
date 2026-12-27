use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use llmusage::{
    AppPaths, Dashboard, HolderKind, LlmusageError, QueryFilter, ReportTimezone, Store,
    store::{latest_schema_version, read_schema_version},
};
use rusqlite::{Connection, ErrorCode, InterruptHandle, OpenFlags, TransactionBehavior};

const BUSY_TIMEOUT: Duration = Duration::from_millis(1_500);
const LOAD_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Summary {
    pub events: u64,
    pub sessions: u64,
    pub tokens: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
    pub reasoning: u64,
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
    Failed,
}

impl From<LlmusageError> for LoadError {
    fn from(error: LlmusageError) -> Self {
        match error {
            LlmusageError::SchemaTooNew { .. } => Self::TooNew,
            LlmusageError::LockBusy { .. } | LlmusageError::LockLost => Self::Locked,
            LlmusageError::Db(error) => error.into(),
            _ => Self::Failed,
        }
    }
}

impl From<rusqlite::Error> for LoadError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Locked,
            _ => Self::Failed,
        }
    }
}

impl From<std::io::Error> for LoadError {
    fn from(_: std::io::Error) -> Self {
        Self::Failed
    }
}

fn report_timezone() -> (ReportTimezone, String) {
    if let Ok(name) = iana_time_zone::get_timezone()
        && let Ok(zone) = name.parse()
    {
        return (ReportTimezone::Iana(zone), name);
    }
    let offset = *chrono::Local::now().offset();
    (ReportTimezone::Fixed(offset), format!("UTC{offset}"))
}

/// One worker per profile. A timed-out bootstrap may still be settling under
/// the Store fence; do not replace it with a second worker until it exits.
static WORKERS: Mutex<Vec<(PathBuf, JoinHandle<()>)>> = Mutex::new(Vec::new());

/// Blocking entry point for the native background executor, never the UI thread.
pub fn load(paths: &AppPaths) -> Result<Summary, LoadError> {
    let deadline = Instant::now() + LOAD_TIMEOUT;
    let interrupt = Arc::new(OnceLock::new());
    let (send, receive) = mpsc::sync_channel(1);
    let id = {
        let mut workers = WORKERS.lock().map_err(|_| LoadError::Failed)?;
        workers.retain(|(_, task)| !task.is_finished());
        if workers.iter().any(|(path, _)| *path == paths.db_path) {
            return Err(LoadError::Locked);
        }
        let profile = paths.clone();
        let slot = Arc::clone(&interrupt);
        let worker = thread::Builder::new().spawn(move || {
            let _ = send.send(read(&profile, deadline, &slot));
        })?;
        let id = worker.thread().id();
        workers.push((paths.db_path.clone(), worker));
        id
    };

    let result = match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(LoadError::Failed),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            if let Some(handle) = interrupt.get() {
                handle.interrupt();
            }
            return Err(LoadError::Timeout);
        }
    };
    let mut workers = WORKERS.lock().map_err(|_| LoadError::Failed)?;
    if let Some(index) = workers
        .iter()
        .position(|(_, task)| task.thread().id() == id)
    {
        let (_, task) = workers.swap_remove(index);
        drop(workers);
        task.join().map_err(|_| LoadError::Failed)?;
    }
    result
}

fn check_deadline(deadline: Instant) -> Result<(), LoadError> {
    if Instant::now() >= deadline {
        return Err(LoadError::Timeout);
    }
    Ok(())
}

fn bootstrap(paths: &AppPaths, store: &Store, deadline: Instant) -> Result<(), LoadError> {
    if paths.db_path.try_exists()? {
        // Even Store::require_initialized opens in WAL mode, and bootstrap
        // touches worker_lock before migrations. Check compatibility first.
        let db = Connection::open_with_flags(&paths.db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(BUSY_TIMEOUT)?;
        if read_schema_version(&db)? > latest_schema_version() {
            return Err(LoadError::TooNew);
        }
        drop(db);

        // The writer-oriented Store lock uses a 30s SQLite busy timeout.
        // Probe contention with a short, non-mutating reservation first.
        check_deadline(deadline)?;
        let mut db = store.open_connection_with_busy_timeout(BUSY_TIMEOUT)?;
        db.transaction_with_behavior(TransactionBehavior::Immediate)?
            .rollback()?;
    }

    check_deadline(deadline)?;
    let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
    check_deadline(deadline)?;
    let _heartbeat = lock.start_default_heartbeat();
    lock.fenced_store().bootstrap()?;
    Ok(())
}

fn read(
    paths: &AppPaths,
    deadline: Instant,
    interrupt: &OnceLock<InterruptHandle>,
) -> Result<Summary, LoadError> {
    let store = Store::new(paths)?;
    bootstrap(paths, &store, deadline)?;
    let mut legacy = false;
    for source in llmusage::sources::registered_source_descriptors() {
        check_deadline(deadline)?;
        if source.capabilities.parser && store.has_legacy_token_accounting(source.kind)? {
            legacy = true;
            break;
        }
    }

    let (zone, timezone) = report_timezone();
    let filter = QueryFilter {
        timezone: zone,
        ..Default::default()
    };
    let dashboard = Dashboard::open_with_busy_timeout(&store, BUSY_TIMEOUT)?;
    interrupt.get_or_init(|| dashboard.interrupt_handle());
    check_deadline(deadline)?;
    let totals = dashboard.statistics_summary(&filter)?;
    let count = |value| u64::try_from(value).map_err(|_| LoadError::Failed);
    Ok(Summary {
        events: count(totals.event_count)?,
        sessions: count(totals.session_count)?,
        tokens: count(totals.total_tokens)?,
        input: count(totals.input_tokens)?,
        output: count(totals.output_tokens)?,
        cache_read: count(totals.cache_read_tokens)?,
        cache_creation: count(totals.cache_creation_tokens)?,
        reasoning: count(totals.reasoning_output_tokens)?,
        priced: count(totals.priced_records)?,
        cost: totals.cost_usd,
        timezone,
        legacy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmusage::SourceKind;

    #[test]
    fn newer_schema_is_rejected_before_journal_or_worker_lock_changes() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        rusqlite::Connection::open(&paths.db_path)?.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta VALUES ('schema_version', '999999');",
        )?;
        let before = std::fs::read(&paths.db_path)?;
        assert_eq!(load(&paths).unwrap_err(), LoadError::TooNew);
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
        assert_eq!(load(&paths).unwrap_err(), LoadError::Locked);
        drop(lock);

        let db = store.open_connection()?;
        db.execute_batch("BEGIN IMMEDIATE")?;
        assert_eq!(load(&paths).unwrap_err(), LoadError::Locked);
        db.execute_batch("ROLLBACK; DROP TABLE usage_event")?;
        assert_eq!(load(&paths).unwrap_err(), LoadError::Failed);
        Ok(())
    }

    #[test]
    fn first_launch_initializes_an_empty_local_profile() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().join("profile"))?;
        let summary = load(&paths).unwrap();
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
        let unknown = load(&paths).unwrap();
        assert!(unknown.legacy);
        assert_eq!((unknown.events, unknown.tokens), (1, 7));
        assert_eq!((unknown.priced, unknown.cost), (0, None));
        assert_eq!(store.token_accounting_version(SourceKind::Codex)?, Some(2));

        db.execute("UPDATE usage_event SET pricing_status='static'", [])?;
        let free = load(&paths).unwrap();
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

        let summary = load(&paths).unwrap();
        assert_eq!(
            (summary.events, summary.sessions, summary.tokens),
            (3, 2, 48)
        );
        assert_eq!(
            (summary.input, summary.output, summary.reasoning),
            (13, 6, 3)
        );
        assert_eq!((summary.cache_read, summary.cache_creation), (21, 5));
        assert_eq!((summary.priced, summary.cost), (2, Some(0.125)));
        assert!(!summary.legacy);
        Ok(())
    }
}
