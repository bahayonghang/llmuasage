use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags};

use super::Store;
use crate::error::Result;

pub(crate) fn read_usage_revision(conn: &Connection) -> rusqlite::Result<(String, i64)> {
    conn.query_row(
        "SELECT database_id, revision FROM usage_revision WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Retains the read-only SQLite connection on which data_version values are comparable.
#[derive(Default)]
pub struct UsageRevisionObserver(Mutex<Option<ObservedDatabase>>);

struct ObservedDatabase {
    path: std::path::PathBuf,
    file: u64,
    generation: u64,
    connection: Connection,
}

/// Runtime fields read together on the statistics revision observer's connection.
pub struct UsageRuntimeObservation {
    pub schema_version: u32,
    pub statistics_revision: Option<String>,
    pub worker_lock: Option<super::WorkerLockMeta>,
}

impl ObservedDatabase {
    fn revision(&self) -> Result<String> {
        let (database, revision) = read_usage_revision(&self.connection)?;
        let version: i64 = self
            .connection
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        Ok(format!(
            "{database}:{revision}:{}:{version}:{}",
            self.file, self.generation
        ))
    }
}

pub(crate) struct DatabaseFence {
    pub(crate) revision: String,
    pub(crate) logical: (String, i64),
    generation: u64,
    file: u64,
    schema: u32,
}

impl DatabaseFence {
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.file == other.file
            && self.logical.0 == other.logical.0
            && self.schema == other.schema
    }
}

impl UsageRevisionObserver {
    /// Track changes of database separately from commits within that database.
    /// Generation advances on path replacement or observer reconnection.
    pub(crate) fn database_fence(&self, store: &Store) -> Result<DatabaseFence> {
        self.read(store, |reader| {
            let tx = reader.connection.unchecked_transaction()?;
            let schema = super::read_schema_version(&tx)?;
            Ok(DatabaseFence {
                revision: reader.revision()?,
                logical: read_usage_revision(&tx)?,
                generation: reader.generation,
                file: reader.file,
                schema,
            })
        })
    }

    /// Detects both replacement of the database file and writes on other connections.
    pub fn observe(&self, store: &Store) -> Result<String> {
        self.read(store, ObservedDatabase::revision)
    }

    /// Schema, cache token and active lock come from a single SQLite snapshot.
    pub fn observe_runtime(&self, store: &Store) -> Result<UsageRuntimeObservation> {
        self.read(store, |reader| {
            let tx = reader.connection.unchecked_transaction()?;
            let schema_version = super::schema::read_meta_value(&tx, "schema_version")?
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(super::latest_schema_version);
            Ok(UsageRuntimeObservation {
                schema_version,
                statistics_revision: reader.revision().ok(),
                worker_lock: Store::current_worker_lock_with_conn(&tx)?,
            })
        })
    }

    fn read<T>(&self, store: &Store, read: impl Fn(&ObservedDatabase) -> Result<T>) -> Result<T> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("usage revision observer unavailable"))?;
        let path = store.paths.db_path.canonicalize()?;
        let file = crate::util::file_identity(&path)?;
        if let Some(old) = guard.as_ref()
            && old.file == file
            && old.path == path
            && let Ok(value) = read(old)
        {
            return Ok(value);
        }
        let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // SQLite data_version values are comparable only on the same connection.
        let fresh = ObservedDatabase {
            file,
            path,
            connection,
            generation: guard.as_ref().map_or(0, |old| old.generation + 1),
        };
        let result = read(&fresh)?;
        *guard = Some(fresh);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Fixture;

    #[test]
    fn runtime_observation_reuses_a_reader_and_tracks_external_changes() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_dashboard(8)?;
        let store = fixture.store();
        // Hold a writer open so closing the last WAL handle cannot checkpoint the file.
        let writer = store.open_connection()?;
        let observer = UsageRevisionObserver::default();
        let before = observer.observe_runtime(store)?;
        assert_eq!(before.schema_version, super::super::latest_schema_version());
        assert!(before.worker_lock.is_none());
        assert_eq!(
            before.statistics_revision.as_deref(),
            Some(observer.observe(store)?.as_str())
        );
        writer.execute(
            "UPDATE usage_bucket_30m SET total_tokens=total_tokens+1",
            [],
        )?;
        let bucket = observer.observe(store)?;
        assert_ne!(Some(&bucket), before.statistics_revision.as_ref());
        writer.execute("UPDATE usage_event SET total_tokens=total_tokens+1", [])?;
        let event = observer.observe(store)?;
        assert_ne!(bucket, event);
        assert_eq!(event, observer.observe(store)?);
        Ok(())
    }

    // Windows locks an open SQLite file against unlink. Repoint its directory
    // junction to exercise replacement at the same configured database path.
    #[cfg(windows)]
    #[test]
    fn observer_follows_replaced_database_directory() -> anyhow::Result<()> {
        let first = Fixture::new()?;
        let second = Fixture::new()?;
        let temp = tempfile::tempdir()?;
        let alias = temp.path().join("runtime");
        let point_to = |target: &std::path::Path| -> anyhow::Result<()> {
            let output = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&alias)
                .arg(target)
                .output()?;
            anyhow::ensure!(
                output.status.success(),
                "creating fixture junction failed: {:?}",
                output
            );
            Ok(())
        };
        point_to(&first.store().paths.root_dir)?;
        let mut paths = first.store().paths.clone();
        paths.db_path = alias.join("llmusage.db");
        let store = Store::new(&paths)?;
        let observer = UsageRevisionObserver::default();
        let initial = observer.observe(&store)?;
        let dashboard = crate::Dashboard::open(&store)?;
        std::fs::remove_dir(&alias)?;
        point_to(&second.store().paths.root_dir)?;
        let next = observer.observe(&store)?;
        // A caller may have opened its Dashboard before the first observation.
        let stale = dashboard.record_first_snapshot(
            &Default::default(),
            &Default::default(),
            20,
            &UsageRevisionObserver::default(),
        )?;
        assert!(
            stale.is_none(),
            "a different database cannot relabel an open connection"
        );
        std::fs::remove_dir(&alias)?;
        assert_ne!(initial, next);
        assert!(next.starts_with(&read_usage_revision(&second.store().open_connection()?)?.0));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn observer_reopens_a_replaced_database_path() -> anyhow::Result<()> {
        let first = Fixture::new()?;
        let replacement = Fixture::new()?;
        let observer = UsageRevisionObserver::default();
        let original = observer.observe(first.store())?;
        // VACUUM INTO produces a complete standalone file, including any WAL data.
        let next = first.store().paths.db_path.with_extension("replacement");
        replacement
            .store()
            .open_connection()?
            .execute("VACUUM INTO ?1", [next.to_str().unwrap()])?;
        std::fs::rename(next, &first.store().paths.db_path)?;
        assert_ne!(original, observer.observe(first.store())?);
        Ok(())
    }
}
