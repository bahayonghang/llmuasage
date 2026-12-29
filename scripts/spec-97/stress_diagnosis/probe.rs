//! Read-side diagnostic only. Link against the sealed #98 Release artifacts.
use llmusage::{
    AppPaths, Dashboard, LogsQuery, QueryFilter, ReportTimezone, Store,
    query::{RecordScope, StatisticsWindow},
    store::UsageRevisionObserver,
};
use serde_json::json;
use std::{
    env,
    error::Error,
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn Error>> {
    let home = PathBuf::from(env::var_os("LLMUSAGE_HOME").ok_or("isolated home required")?);
    let paths = AppPaths::with_root(home.clone())?;
    if !home.join(".stress-diagnosis").is_file() || !paths.db_path.is_file() {
        return Err("missing isolated stress copy".into());
    }
    let store = Store::new(&paths)?;
    let observer = UsageRevisionObserver::default();
    let query = LogsQuery {
        filter: QueryFilter {
            since: Some("2026-01-01".parse()?),
            until: Some("2026-11-14".parse()?),
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        page_size: 20,
        ..Default::default()
    };
    let scope = RecordScope::default();
    let window = StatisticsWindow::parse(Some("custom"), Some("2026-12-03T12:00:00Z"))?;
    // Read only when requested, using the same observer across attempts.
    for command in std::io::stdin().lines() {
        if command? != "read" {
            break;
        }
        let revision = || {
            observer
                .observe_runtime(&store)
                .map(|v| v.statistics_revision)
        };
        let before = revision()?.ok_or("missing initial revision")?;
        let db = Dashboard::open_with_busy_timeout(&store, Duration::from_millis(1500))?
            .with_statistics_window(window);
        let start = Instant::now();
        let summary = db.record_summary(&query.filter, &scope)?;
        let mid = Instant::now();
        let page = db.record_logs(&query, &scope)?;
        let end = Instant::now();
        let after = revision()?.ok_or("missing final revision")?;
        assert_eq!(
            (summary.event_count, summary.total_tokens),
            (157440, 3608640)
        );
        assert_eq!(page.records.len(), 20);
        println!(
            "{}",
            json!({
                "summary_ms": (mid-start).as_secs_f64()*1000.,
                "logs_ms": (end-mid).as_secs_f64()*1000.,
                "read_ms": (end-start).as_secs_f64()*1000.,
                "before": before, "after": after, "changed": before != after,
                "events": summary.event_count, "tokens": summary.total_tokens, "rows": page.records.len(),
            })
        );
    }
    Ok(())
}
