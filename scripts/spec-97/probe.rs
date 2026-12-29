//! Standalone Release reader linked to the exact locked checkout's rlib.
mod trace;

use llmusage::{
    AppPaths, Dashboard, ExplorerQuery, LogsQuery, QueryFilter, ReportTimezone, SourceKind, Store,
    query::{
        ExplorerCoverage, RecordScope, StatisticsMetric, StatisticsWindow, TopSessionsQuery,
        TopSessionsSort,
    },
};
use serde_json::{Value, json};
use std::{env, error::Error, path::PathBuf, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn coverage(item: &ExplorerCoverage) -> (i64, i64) {
    (item.samples, item.priced)
}

fn read(db: &Dashboard, scenario: &str) -> Result<(f64, Value)> {
    let filter = QueryFilter {
        timezone: ReportTimezone::Utc,
        ..Default::default()
    };
    // Keep the entire materialized result alive at the stop point. Do not
    // include JSON transport, validation or tracing in the read budget.
    macro_rules! measure {
        ($read:expr, $result:ident => $encode:expr) => {{
            let start = Instant::now();
            let $result = $read;
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            (elapsed, $encode)
        }};
    }
    Ok(match scenario {
        "rust.summary" => measure!(db.statistics_summary(&filter)?, summary => json!(summary)),
        "rust.trend" => {
            measure!(db.statistics_distribution(&filter, StatisticsMetric::Tokens)?, series => json!(series))
        }
        "rust.models" => measure!(db.model_breakdown(&filter)?, models => json!({
            "rows": models, "sources": models.iter().map(|m| &m.sources).collect::<Vec<_>>()
        })),
        "rust.duration" => {
            let query = TopSessionsQuery {
                filter,
                sort: TopSessionsSort::Duration,
                limit: 10,
            };
            measure!(db.ranked_sessions(&query)?, top => json!(top))
        }
        "rust.explorer" => {
            let query = ExplorerQuery {
                filter,
                ..Default::default()
            };
            measure!(db.explorer_with_coverage(&query)?, answer => json!({
                "payload": answer.payload, "samples": answer.samples, "omitted": answer.omitted_sources,
                "pricing": answer.pricing.map(|p| json!({
                    "total": coverage(&p.total),
                    "rows": p.rows.iter().map(coverage).collect::<Vec<_>>(),
                    "series": p.series.iter().map(coverage).collect::<Vec<_>>()
                }))
            }))
        }
        "rust.options" => measure!({
            let f = QueryFilter::default();
            let sources = db.source_options(&f)?;
            let models: Vec<_> = db.model_breakdown(&f)?.into_iter().map(|r| r.model).collect();
            let hosts: Vec<_> = db.host_breakdown(&f)?.into_iter().map(|r| (r.host_id, r.label)).collect();
            let projects: Vec<_> = db.project_breakdown(&f)?.into_iter().map(|r| (r.project_hash, r.project_label)).collect();
            (sources, models, hosts, projects)
        }, lists => json!(lists)),
        "rust.costs" => measure!({
            let lines = db.cost_breakdown(&filter)?;
            let mut rows = Vec::new();
            for row in lines.into_iter().take(6) {
                let mut pair = filter.clone();
                pair.source = Some(SourceKind::parse_id(&row.source).ok_or("unknown fixture source")?);
                pair.model = Some(row.model.clone());
                let summary = db.statistics_summary(&pair)?;
                rows.push((row.source, row.model, row.total_tokens, row.event_count, summary.priced_records, summary.cost_usd));
            }
            rows
        }, rows => json!(rows)),
        "rust.records" => {
            let mut query = LogsQuery {
                filter,
                page_size: 20,
                ..Default::default()
            };
            let drill = RecordScope::default();
            measure!({
                let first = db.record_logs(&query, &drill)?;
                query.cursor.clone_from(&first.next_cursor);
                let second = db.record_logs(&query, &drill)?;
                (first, second)
            }, pages => json!(pages))
        }
        "rust.activity" => measure!(db.activity_breakdown(&filter)?, activity => json!(activity)),
        _ => return Err("unknown scenario".into()),
    })
}

fn main() -> Result<()> {
    let root = PathBuf::from(env::var_os("LLMUSAGE_HOME").ok_or("isolated runtime required")?);
    let paths = AppPaths::with_root(root.clone())?;
    if !root.join(".spec-97").is_file() || !paths.db_path.is_file() {
        return Err("missing isolated fixture".into());
    }
    let mut args = env::args().skip(1);
    let plans = match args.next().as_deref() {
        Some("plan") => true,
        Some("time") => false,
        _ => return Err("expected plan or time".into()),
    };
    let clock = args.next().ok_or("clock required")?;
    let store = Store::new(&paths)?;
    if plans {
        trace::install()?;
    }
    for scenario in args {
        let window = if scenario == "rust.options" {
            StatisticsWindow::default()
        } else {
            StatisticsWindow::parse(Some("all"), Some(&clock))?
        };
        let db = Dashboard::open(&store)?.with_statistics_window(window);
        if plans {
            trace::begin();
        }
        let (ms, output) = read(&db, &scenario)?;
        let statements = if plans { Some(trace::finish()?) } else { None };
        println!(
            "{}",
            json!({"scenario":scenario,"query_ms":ms,"output":output,"sql":statements})
        );
    }
    Ok(())
}
