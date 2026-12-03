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
    file: u64,
    database: String,
    connection: Connection,
}

impl UsageRevisionObserver {
    /// Detects both replacement of the database file and writes on other connections.
    pub fn observe(&self, store: &Store) -> Result<String> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("usage revision observer unavailable"))?;
        let path = &store.paths.db_path;
        let file = crate::util::file_identity(path)?;
        let current = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let (database, revision) = read_usage_revision(&current)?;
        if guard
            .as_ref()
            .is_none_or(|old| old.database != database || old.file != file)
        {
            *guard = Some(ObservedDatabase {
                file,
                database: database.clone(),
                connection: current,
            });
        }
        let version: i64 = guard
            .as_ref()
            .expect("observer installed")
            .connection
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        Ok(format!("{database}:{revision}:{file}:{version}"))
    }
}
