use std::{path::Path, sync::Mutex};

use rusqlite::{Connection, OpenFlags};

use super::Store;
use crate::error::Result;

// Closing any unrelated descriptor for this inode drops the process's POSIX
// record locks, including locks SQLite still needs for another read. Use stat
// for *both* identity checks on Unix. SQLite owns all opens of the database.
#[cfg(unix)]
type PhysicalDatabase = (u64, u64);

#[cfg(unix)]
fn physical_database(path: &Path) -> std::io::Result<PhysicalDatabase> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::metadata(path)?;
    Ok((file.dev(), file.ino()))
}

#[cfg(unix)]
fn revision_fingerprint(path: &Path) -> std::io::Result<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::os::unix::fs::MetadataExt;

    let file = std::fs::metadata(path)?;
    let mut hasher = DefaultHasher::new();
    // Preserve invalidation for in-place changes and WAL checkpoints even if
    // a replacement has the same logical database id or restores its mtime.
    (
        file.dev(),
        file.ino(),
        file.len(),
        file.mtime(),
        file.mtime_nsec(),
        file.ctime(),
        file.ctime_nsec(),
    )
        .hash(&mut hasher);
    Ok(hasher.finish() & i64::MAX as u64)
}

#[cfg(windows)]
type PhysicalDatabase = same_file::Handle;

#[cfg(windows)]
fn physical_database(path: &Path) -> std::io::Result<PhysicalDatabase> {
    same_file::Handle::from_path(path)
}

#[cfg(windows)]
use crate::util::file_identity as revision_fingerprint;

/// A redirected runtime can name a different copy of the same v25 database.
/// Never issue a cursor for one file with the identity of the other.
pub(crate) fn database_file_key(conn: &Connection, path: &std::path::Path) -> Result<(u64, u64)> {
    use crate::error::LlmusageError::StaleSessionCursor;
    use rusqlite::ffi;

    #[cfg(unix)]
    let (opened, current) = {
        use std::os::unix::fs::MetadataExt;
        // Opening and closing another descriptor can release SQLite's POSIX
        // locks. Stat the VFS-resolved name and the configured alias first,
        // then let SQLite verify that the resolved name still refers to main.
        let key = |file: std::fs::Metadata| (file.dev(), file.ino());
        let resolved = conn.path().ok_or(StaleSessionCursor)?;
        (
            key(std::fs::metadata(resolved)?),
            key(std::fs::metadata(path)?),
        )
    };
    #[cfg(windows)]
    let (op, mut value) = (
        ffi::SQLITE_FCNTL_WIN32_GET_HANDLE,
        std::ptr::null_mut::<std::ffi::c_void>(),
    );
    #[cfg(unix)]
    let (op, mut value) = (ffi::SQLITE_FCNTL_HAS_MOVED, 0_i32);
    // SAFETY: the live connection owns main. SQLite writes a borrowed HANDLE
    // on Windows or a C int on Unix into the corresponding stack variable.
    let rc = unsafe {
        ffi::sqlite3_file_control(
            conn.handle(),
            c"main".as_ptr(),
            op,
            std::ptr::from_mut(&mut value).cast(),
        )
    };
    if rc != ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None).into());
    }
    #[cfg(windows)]
    let (opened, current) = {
        use std::os::windows::io::AsRawHandle;

        let file = std::fs::File::open(path)?;
        (windows_key(value)?, windows_key(file.as_raw_handle())?)
    };
    #[cfg(unix)]
    if value != 0 {
        return Err(StaleSessionCursor);
    }
    if current != opened {
        return Err(StaleSessionCursor);
    }
    Ok(opened)
}

#[cfg(windows)]
fn windows_key(handle: std::os::windows::io::RawHandle) -> std::io::Result<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: SQLite or File owns the handle for the call, and info is writable.
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let index = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    Ok((u64::from(info.dwVolumeSerialNumber), index))
}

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
    physical: PhysicalDatabase,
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
    schema: u32,
}

impl DatabaseFence {
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.logical.0 == other.logical.0
            && self.schema == other.schema
    }
}

impl ObservedDatabase {
    fn fence(&self) -> Result<DatabaseFence> {
        let tx = self.connection.unchecked_transaction()?;
        let schema = super::read_schema_version(&tx)?;
        let latest = super::latest_schema_version();
        if schema > latest {
            return Err(crate::LlmusageError::SchemaTooNew {
                db_version: schema,
                binary_version: latest,
            });
        }
        if schema != latest {
            return Err(crate::LlmusageError::NotInitialized);
        }
        Ok(DatabaseFence {
            revision: self.revision()?,
            logical: read_usage_revision(&tx)?,
            generation: self.generation,
            schema,
        })
    }
}

impl UsageRevisionObserver {
    /// Start with the ordinary volatile revision. A cursor still needs that
    /// exact token. Only this one fresh read may survive a WAL checkpoint.
    pub(crate) fn database_fence(&self, store: &Store) -> Result<DatabaseFence> {
        if !store.paths.db_path.try_exists()? {
            return Err(crate::LlmusageError::NotInitialized);
        }
        self.read(store, ObservedDatabase::fence)
    }

    /// A checkpoint changes the main file's size, timestamps and header. Do
    /// not reconnect for that alone while checking an already observed read.
    pub(crate) fn follow_fence(
        &self,
        store: &Store,
        before: &DatabaseFence,
    ) -> Result<Option<DatabaseFence>> {
        let guard = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("usage revision observer unavailable"))?;
        let Some(reader) = guard.as_ref() else {
            return Ok(None);
        };
        let path = store.paths.db_path.canonicalize()?;
        if reader.generation != before.generation
            || path != reader.path
            || physical_database(&path)? != reader.physical
        {
            return Ok(None);
        }
        let current = reader.fence()?;
        Ok(before.matches(&current).then_some(current))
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
        let file = revision_fingerprint(&path)?;
        if let Some(old) = guard.as_ref()
            && old.file == file
            && old.path == path
            && let Ok(value) = read(old)
        {
            return Ok(value);
        }
        let physical = physical_database(&path)?;
        let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // SQLite data_version values are comparable only on the same connection.
        let fresh = ObservedDatabase {
            physical,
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

    #[test]
    fn observer_preserves_another_readers_process_lock() -> anyhow::Result<()> {
        use anyhow::{Context, ensure};
        use std::{process::Command, time::Duration};

        // A second connection in this process shares SQLite's own lock table.
        // Only a different process can detect a dropped POSIX file lock.
        const CHILD_DB: &str = "LLMUSAGE_TEST_OBSERVER_LOCK_DB";
        if let Some(path) = std::env::var_os(CHILD_DB) {
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            db.busy_timeout(Duration::ZERO)?;
            match db.execute_batch("BEGIN EXCLUSIVE; ROLLBACK") {
                Ok(()) => println!("exclusive lock acquired"),
                Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                    println!("exclusive lock denied")
                }
                Err(e) => return Err(e.into()),
            }
            return Ok(());
        }

        let fixture = Fixture::new()?;
        let store = fixture.store();
        let path = &store.paths.db_path;
        let binary = std::env::current_exe().context("locating observer test binary")?;
        ensure!(
            binary.is_absolute() && binary.is_file(),
            "missing observer test binary"
        );
        let probe = |expected: &str| -> anyhow::Result<()> {
            let output = Command::new(&binary)
                .args([
                    "observer_preserves_another_readers_process_lock",
                    "--nocapture",
                ])
                .env(CHILD_DB, path)
                .output()
                .context("starting independent SQLite lock probe")?;
            ensure!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains(expected),
                "expected {expected}, got {output:?}"
            );
            Ok(())
        };

        // Rollback mode protects the main database, unlike a WAL's shared memory.
        let reader = Connection::open(path)?;
        let mode: String = reader.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
        assert_eq!(mode, "delete");
        let observer = UsageRevisionObserver::default();
        let fence = observer.database_fence(store)?;
        let tx = reader.unchecked_transaction()?;
        read_usage_revision(&tx)?;
        assert!(observer.follow_fence(store, &fence)?.is_some());
        probe("exclusive lock denied")?;
        observer.observe_runtime(store)?;
        probe("exclusive lock denied")?;
        tx.rollback()?;
        probe("exclusive lock acquired")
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
        crate::testing::fixture_junction(&alias, &first.store().paths.root_dir)?;
        let mut paths = first.store().paths.clone();
        paths.db_path = alias.join("llmusage.db");
        let store = Store::new(&paths)?;
        let observer = UsageRevisionObserver::default();
        let initial = observer.observe(&store)?;
        let fence = observer.database_fence(&store)?;
        std::fs::remove_dir(&alias)?;
        crate::testing::fixture_junction(&alias, &second.store().paths.root_dir)?;
        assert!(observer.follow_fence(&store, &fence)?.is_none());
        let next = observer.observe(&store)?;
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
