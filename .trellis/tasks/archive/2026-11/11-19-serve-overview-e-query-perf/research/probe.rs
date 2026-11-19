/// Read-only query plan capture for the three measured dashboard facades.
/// Include in query/tests/mod.rs only when reproducing the task measurements.
#[test]
#[ignore = "explicit isolated database measurement"]
fn measure_hotspot_plans() -> Result<()> {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    use std::sync::Mutex;
    static SQL: Mutex<Vec<String>> = Mutex::new(Vec::new());
    fn capture(event: TraceEvent<'_>) {
        if let TraceEvent::Stmt(stmt, _) = event {
            SQL.lock().unwrap().push(stmt.expanded_sql().unwrap());
        }
    }
    let root = std::path::PathBuf::from(std::env::var("LLMUSAGE_MEASURE_HOME")?);
    let paths = crate::paths::AppPaths::with_root(root)?;
    let dashboard = Dashboard {
        conn: Connection::open_with_flags(
            &paths.db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?,
        store: Store::new(&paths)?,
    };
    crate::store::sqlite_functions::register_functions(&dashboard.conn)?;
    let conn = &dashboard.conn;
    // Match the read-side connection configuration used by serve.
    conn.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON;")?;
    let mut output = serde_json::Map::new();
    if let Ok(file) = std::env::var("LLMUSAGE_CANDIDATE_SQL") {
        let cases: std::collections::BTreeMap<String, serde_json::Value> =
            serde_json::from_slice(&std::fs::read(file)?)?;
        for (label, candidate) in cases {
            let sql = candidate["sql"].as_str().expect("candidate SQL");
            let mut plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let details = plan
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut statement = conn.prepare(sql)?;
            let mut durations = Vec::new();
            for n in 0..6 {
                let start = std::time::Instant::now();
                let mut rows = statement.query([])?;
                while rows.next()?.is_some() {}
                if n > 0 {
                    durations.push(start.elapsed().as_secs_f64() * 1000.0);
                }
            }
            output.insert(label, serde_json::json!({"plan": details, "ms": durations}));
        }
    } else {
        let end = "2026-11-19".parse::<NaiveDate>()?;
        for (preset, since) in [
            ("1d", end.pred_opt()),
            ("7d", end.checked_sub_days(chrono::Days::new(6))),
            ("all", None),
        ] {
            let filter = QueryFilter {
                since,
                until: since.map(|_| end),
                timezone: ReportTimezone::Iana(chrono_tz::America::New_York),
                ..Default::default()
            };
            for section in ["home_overview", "activity", "tools"] {
                conn.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(capture));
                match section {
                    "home_overview" => {
                        dashboard.home_overview_compact(&filter)?;
                    }
                    "activity" => {
                        dashboard.activity_breakdown(&filter)?;
                    }
                    _ => {
                        dashboard.tool_breakdown(&filter)?;
                    }
                }
                conn.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, None);
                let mut statements = Vec::new();
                for sql in SQL.lock().unwrap().drain(..) {
                    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let detail = stmt
                        .query_map([], |row| row.get::<_, String>(3))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    statements.push(serde_json::json!({"sql":sql.trim(),"plan":detail}));
                }
                output.insert(format!("{preset}/{section}"), statements.into());
            }
        }
    }
    output.insert("sqlite_version".into(), rusqlite::version().into());
    std::fs::write(
        std::env::var("LLMUSAGE_PLAN_OUTPUT")?,
        serde_json::to_string_pretty(&output)?,
    )?;
    Ok(())
}
