//! Opt-in plan pass only. Timing runs never install this extension.
use rusqlite::{
    Connection, Result, StatementStatus, auto_extension, ffi,
    trace::{TraceEvent, TraceEventCodes},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    ffi::{c_char, c_int},
};

thread_local! {
    static CONNECTION: RefCell<Option<Connection>> = const { RefCell::new(None) };
    static STATEMENTS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

fn profile(event: TraceEvent<'_>) {
    match event {
        TraceEvent::Profile(stmt, elapsed) => {
            let sql = stmt.expanded_sql().expect("bound SQL");
            let text = sql.trim_start().to_ascii_uppercase();
            if text.starts_with("SELECT") || text.starts_with("WITH") || text.starts_with("/*") {
                STATEMENTS.with_borrow_mut(|items| {
                    items.push(json!({
                        "sql": sql,
                        "sqlite_ms": elapsed.as_secs_f64() * 1000.,
                        "fullscan_steps": stmt.get_status(StatementStatus::FullscanStep),
                        "sorts": stmt.get_status(StatementStatus::Sort),
                        "vm_steps": stmt.get_status(StatementStatus::VmStep)
                    }));
                });
            }
        }
        TraceEvent::Close(_) => {
            CONNECTION.take();
        }
        _ => {}
    }
}

fn attach(mut conn: Connection) -> Result<()> {
    // This wrapper is non-owning. Keep it only until EXPLAIN on the same
    // connection, before the Dashboard drops its registered SQL functions.
    conn.trace_v2(
        TraceEventCodes::SQLITE_TRACE_PROFILE | TraceEventCodes::SQLITE_TRACE_CLOSE,
        Some(profile),
    )?;
    assert!(
        CONNECTION.replace(Some(conn)).is_none(),
        "expected one read connection"
    );
    Ok(())
}

unsafe extern "C" fn extension(
    db: *mut ffi::sqlite3,
    error: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite supplies the new handle. attach neither opens nor closes
    // any DB and does not manipulate the list of extensions.
    unsafe { auto_extension::init_auto_extension(db, error, attach) }
}

pub fn install() -> Result<()> {
    // SAFETY: the extension only installs the synchronous observer above.
    unsafe { auto_extension::register_auto_extension(extension) }
}

pub fn begin() {
    STATEMENTS.take();
}

pub fn finish() -> Result<Vec<Value>> {
    let conn = CONNECTION.take().expect("Dashboard still open");
    let mut rows = STATEMENTS.take();
    for record in &mut rows {
        let sql = record["sql"].as_str().unwrap();
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        record["plan"] = json!(plan.collect::<Result<Vec<_>>>()?);
    }
    Ok(rows)
}
