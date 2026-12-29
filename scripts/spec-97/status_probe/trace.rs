//! Separate, untimed plan pass. Observe reads across *all* Store connections.
use rusqlite::{
    Connection, Result, auto_extension, ffi,
    trace::{TraceEvent, TraceEventCodes},
};
use std::{
    cell::{Cell, RefCell},
    ffi::{c_char, c_int},
};
thread_local! {
    static CONNECTIONS: Cell<usize> = const { Cell::new(0) };
    static SQL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn capture(event: TraceEvent<'_>) {
    if let TraceEvent::Stmt(_, sql) = event {
        let text = sql.trim_start().to_ascii_uppercase();
        if text.starts_with("SELECT") || text.starts_with("WITH") {
            SQL.with_borrow_mut(|v| v.push(sql.to_string()));
        }
    }
}

fn attach(mut conn: Connection) -> Result<()> {
    CONNECTIONS.set(CONNECTIONS.get() + 1);
    conn.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(capture))
}

unsafe extern "C" fn extension(
    db: *mut ffi::sqlite3,
    error: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite owns the handle. No DB is opened or closed from this callback.
    unsafe { auto_extension::init_auto_extension(db, error, attach) }
}

pub fn install() -> Result<()> {
    // SAFETY: this single-threaded reader only installs the observer above.
    unsafe { auto_extension::register_auto_extension(extension) }
}

pub fn take() -> (usize, Vec<String>) {
    (CONNECTIONS.take(), SQL.take())
}
