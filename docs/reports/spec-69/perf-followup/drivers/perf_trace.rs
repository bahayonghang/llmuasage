use rusqlite::{
    Connection, auto_extension, ffi,
    trace::{TraceEvent, TraceEventCodes},
};
use std::{
    ffi::{c_char, c_int},
    io::Write,
    sync::Mutex,
};
static LOCK: Mutex<()> = Mutex::new(());
fn log(row: serde_json::Value) {
    let path =
        std::path::PathBuf::from(std::env::var_os("LLMUSAGE_HOME").unwrap()).join("profile.jsonl");
    if path.is_file() {
        let _lock = LOCK.lock().unwrap();
        writeln!(
            std::fs::OpenOptions::new().append(true).open(path).unwrap(),
            "{row}"
        )
        .unwrap();
    }
}
fn profile(ev: TraceEvent<'_>) {
    if let TraceEvent::Profile(stmt, duration) = ev {
        log(
            serde_json::json!({"sql":stmt.sql(), "bound_sql":stmt.expanded_sql(), "sqlite_profile_ms":duration.as_millis()}),
        );
    }
}
unsafe extern "C" fn register(
    db: *mut ffi::sqlite3,
    err: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    unsafe {
        auto_extension::init_auto_extension(db, err, |c: Connection| {
            c.trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(profile));
            Ok(())
        })
    }
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    unsafe {
        auto_extension::register_auto_extension(register).unwrap();
    }
    llmusage::sync::enable_live_pricing_refresh();
    llmusage::commands::entrypoint::process().await
}
