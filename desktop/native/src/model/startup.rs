//! Cold open owns the profile until the migration runner really returns.
//! In particular, a slow transaction cannot turn into a second bootstrap.
use super::{AppPaths, BUSY_TIMEOUT, LoadError, Reader, State, Store, Task, latest_schema_version};
use llmusage::{
    HolderKind,
    store::{MigrationProgressEvent, read_schema_version},
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{path::PathBuf, time::Duration};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress {
    pub committed: u32,
    pub applying: Option<u32>,
    pub target: u32,
}

#[derive(Default)]
pub(super) enum Preparation {
    #[default]
    Cold,
    Ready(PathBuf),
    Failed(LoadError),
}

impl Reader {
    /// Called on the startup executor before admitting any page requests.
    /// The query budget starts only after the writer and heartbeat are gone.
    pub(crate) fn startup(
        &self,
        paths: &AppPaths,
        report: impl FnMut(Progress),
    ) -> Result<(), LoadError> {
        let mut preparation = self
            .state
            .preparation
            .lock()
            .map_err(|_| LoadError::Failed)?;
        let result = Store::new(paths)
            .map_err(LoadError::from)
            .and_then(|mut store| preparation.run(&mut store, || Ok(()), report));
        if let Err(error) = result {
            *preparation = Preparation::Failed(error);
        }
        result
    }
}

impl State {
    pub(super) fn prepare(&self, store: &mut Store, task: &Task) -> Result<(), LoadError> {
        let mut preparation = self.preparation.lock().map_err(|_| LoadError::Failed)?;
        if let Preparation::Failed(error) = *preparation {
            return Err(error);
        }
        preparation.run(store, || task.check(), |_| {})
    }
}

impl Preparation {
    fn run(
        &mut self,
        store: &mut Store,
        check: impl Fn() -> Result<(), LoadError>,
        mut report: impl FnMut(Progress),
    ) -> Result<(), LoadError> {
        // Serialize first contact only. Once initialized, reads must not take
        // the writer lease or invalidate the cache by updating worker_lock.
        check()?;
        let mut progress = Progress {
            committed: 0,
            applying: None,
            target: latest_schema_version(),
        };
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
            progress.committed = version;
            if version > progress.target {
                return Err(LoadError::TooNew);
            }
            if version == progress.target
                && matches!(self, Self::Ready(path) if *path == store.paths.db_path)
            {
                return Ok(());
            }

            // The Store lock normally waits up to 30s for SQLite contention.
            check()?;
            let mut db = store.open_connection_with_busy_timeout(BUSY_TIMEOUT)?;
            db.transaction_with_behavior(TransactionBehavior::Immediate)?
                .rollback()?;
            Some(probe)
        } else {
            None
        };

        if progress.committed != progress.target {
            report(progress);
        }
        check()?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
        check()?;
        let _heartbeat = lock.start_default_heartbeat();
        lock.fenced_store()
            .bootstrap_with_migration_events(Some(&mut |event| {
                match event {
                    MigrationProgressEvent::Started(step) => progress.applying = Some(step.version),
                    MigrationProgressEvent::Finished(step) => {
                        progress.committed = step.version;
                        progress.applying = None;
                    }
                }
                report(progress);
            }))?;
        *self = Self::Ready(store.paths.db_path.canonicalize()?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::thread;

    #[test]
    fn startup_reports_only_committed_steps_even_beyond_the_summary_budget() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let reader = Reader::default();
        let mut progress = Vec::new();
        let start = Instant::now();
        reader
            .startup(&paths, |step| {
                if step.applying == Some(1) && step.committed == 0 {
                    thread::sleep(Duration::from_millis(6100));
                }
                progress.push(step);
            })
            .unwrap();
        assert!(start.elapsed() > CORE_TIMEOUT);
        let target = latest_schema_version();
        assert_eq!(progress.first().unwrap().committed, 0);
        for version in 1..=target {
            assert!(progress.iter().any(|s| s.applying == Some(version)
                && s.committed == version - 1
                && s.target == target));
            assert!(
                progress
                    .iter()
                    .any(|s| s.applying.is_none() && s.committed == version)
            );
        }
        let summary = reader
            .summary(&paths, &Scope::default(), Utc::now(), &Cancel::default())
            .unwrap();
        assert_eq!(summary.events, 0);
        Ok(())
    }

    #[test]
    fn startup_failure_reopens_from_the_last_commit_and_respects_the_lock() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let db = rusqlite::Connection::open(&paths.db_path)?;
        // Fresh pre-schema database. No changes to a persisted schema number.
        db.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TRIGGER stop_upgrade BEFORE INSERT ON meta
        WHEN NEW.key='schema_version' AND NEW.value='2'
        BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
        )?;
        let reader = Reader::default();
        let mut seen = Vec::new();
        let failed = reader.startup(&paths, |step| seen.push(step));
        assert_eq!(failed, Err(LoadError::Failed));
        let last = seen.last().unwrap();
        assert_eq!((last.applying, last.committed), (Some(2), 1));
        assert_eq!(llmusage::store::read_schema_version(&db)?, 1);
        db.execute_batch("DROP TRIGGER stop_upgrade")?;
        // Even once the cause is fixed, opening Filters cannot perform a
        // second migration on a short page budget. Only startup may retry.
        assert_eq!(
            reader.options(&paths, &Cancel::default()).unwrap_err(),
            LoadError::Failed
        );
        assert_eq!(llmusage::store::read_schema_version(&db)?, 1);
        let mut retry = Vec::new();
        reader.startup(&paths, |step| retry.push(step)).unwrap();
        assert_eq!(retry.first().unwrap().committed, 1);
        assert!(!retry.iter().any(|s| s.applying == Some(1)));
        assert_eq!(
            llmusage::store::read_schema_version(&db)?,
            latest_schema_version()
        );
        reader.options(&paths, &Cancel::default()).unwrap();
        let store = Store::new(&paths)?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, llmusage::HolderKind::Library)?;
        let other = Reader::default();
        assert_eq!(
            other.startup(&paths, |_| unreachable!()),
            Err(LoadError::Locked)
        );
        drop(lock);
        other.startup(&paths, |_| unreachable!()).unwrap();
        Ok(())
    }
}
