//! Release probe for the #77 synthetic main fixture. Run via hotspots/replay.py.
use std::{
    env,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone, Store, TopSessionsQuery, TopSessionsSort,
    query::StatisticsWindow,
};
use serde_json::json;

fn open(store: &Store, window: StatisticsWindow) -> llmusage::Result<Dashboard> {
    Ok(
        Dashboard::open_with_busy_timeout(store, Duration::from_millis(1500))?
            .with_statistics_window(window),
    )
}

fn measure<T>(
    store: &Store,
    window: StatisticsWindow,
    phase: &str,
    path: &str,
    read: impl FnOnce(&Dashboard) -> llmusage::Result<T>,
    project: impl FnOnce(T) -> serde_json::Value,
) -> Result<()> {
    let start = Instant::now();
    let dashboard = open(store, window)?;
    let open_ns = start.elapsed().as_nanos();
    let result = read(&dashboard)?;
    let total_ns = start.elapsed().as_nanos();
    println!(
        "{}",
        json!({"phase": phase, "path": path, "open_ns": open_ns,
               "total_ns": total_ns, "value": project(result)})
    );
    Ok(())
}

fn main() -> Result<()> {
    let root = PathBuf::from(
        env::args_os()
            .nth(1)
            .context("expected a #63 fixture root")?,
    );
    let paths = AppPaths::with_root(root)?;
    anyhow::ensure!(paths.db_path.is_file(), "missing fixture database");
    let store = Store::new(&paths)?;
    let window = StatisticsWindow::parse(Some("all"), Some("2026-12-03T12:00:00Z"))
        .map_err(anyhow::Error::msg)?;
    let query = TopSessionsQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        sort: TopSessionsSort::Duration,
        limit: 10,
    };
    let filter = &query.filter;
    let scope = Default::default();
    for phase in ["warmup", "sample"] {
        measure(
            &store,
            window,
            phase,
            "summary.all",
            |dashboard| dashboard.statistics_summary(filter),
            |s| {
                json!([
                    s.event_count,
                    s.session_count,
                    s.total_tokens,
                    s.input_tokens,
                    s.cache_read_tokens,
                    s.cache_creation_tokens,
                    s.output_tokens,
                    s.reasoning_output_tokens
                ])
            },
        )?;
        measure(
            &store,
            window,
            phase,
            "duration",
            |dashboard| dashboard.ranked_sessions(&query),
            |rows| {
                rows.into_iter()
                    .map(|r| json!([r.session_id, r.total_tokens, r.active_minutes]))
                    .collect()
            },
        )?;
        let cursor = open(&store, window)?
            .recent_sessions(filter, &scope, 20, None)?
            .next_cursor
            .context("expected at least two pages")?;
        measure(
            &store,
            window,
            phase,
            "recent.2",
            |dashboard| dashboard.recent_sessions(filter, &scope, 20, Some(&cursor)),
            |page| {
                page.rows
                    .into_iter()
                    .map(|r| json!([r.session_id, r.total_tokens, r.last_event_at]))
                    .collect()
            },
        )?;
    }
    Ok(())
}
