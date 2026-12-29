//! Link with scripts/spec-97/link.py (HERE = status_probe).
mod trace;
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone, SourceKind, Store,
    query::{PricingGroup, StatisticsWindow},
    sources::registered_source_descriptors,
};
use serde_json::json;
use std::{env, error::Error, path::PathBuf, time::Instant};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Row = (String, String, i64, i64, i64, Option<f64>);

// Preserve both old status call sequences, including the conditional summary
// for models and the source/model order of the #98 rust.costs reader.
fn reference(db: &Dashboard, filter: &QueryFilter, models: bool) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    if models {
        for row in db.model_breakdown(filter)?.into_iter().take(6) {
            let (priced, cost) = match row.pricing_status.as_str() {
                "unpriced" => (0, None),
                "mixed" => {
                    let mut f = filter.clone();
                    f.model = Some(row.model.clone());
                    let summary = db.statistics_summary(&f)?;
                    (summary.priced_records, summary.cost_usd)
                }
                _ => (row.event_count, Some(row.cost_with_cache_usd)),
            };
            rows.push((
                String::new(),
                row.model,
                row.total_tokens,
                row.event_count,
                priced,
                cost,
            ));
        }
    } else {
        for row in db.cost_breakdown(filter)?.into_iter().take(6) {
            let mut f = filter.clone();
            f.source = Some(SourceKind::parse_id(&row.source).ok_or("unknown source")?);
            f.model = Some(row.model.clone());
            let summary = db.statistics_summary(&f)?;
            rows.push((
                row.source,
                row.model,
                row.total_tokens,
                row.event_count,
                summary.priced_records,
                summary.cost_usd,
            ));
        }
    }
    Ok(rows)
}

fn main() -> Result<()> {
    let root = PathBuf::from(env::var_os("LLMUSAGE_HOME").ok_or("missing runtime")?);
    let paths = AppPaths::with_root(root.clone())?;
    if !root.join(".spec-97").is_file() || !paths.db_path.is_file() {
        return Err("missing isolated copy".into());
    }
    let mut args = env::args().skip(1);
    let plan = args.next().as_deref() == Some("plan");
    let clock = args.next().ok_or("missing cutoff")?;
    let store = Store::new(&paths)?;
    if plan {
        trace::install()?;
    }
    for scenario in args {
        let window = StatisticsWindow::parse(Some("all"), Some(&clock))?;
        let old = scenario.starts_with("old.");
        let models = scenario.contains("models");
        let single = scenario.ends_with(".one");
        let db = Dashboard::open(&store)?.with_statistics_window(window);
        let mut filter = QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        };
        let (elapsed, output) = if scenario.contains("health") {
            let source = single.then_some(SourceKind::Omp);
            let start = Instant::now();
            let sources = if old {
                let mut result = Vec::new();
                for d in registered_source_descriptors() {
                    if d.capabilities.parser
                        && source.is_none_or(|s| d.kind == s)
                        && store.has_legacy_token_accounting(d.kind)?
                    {
                        result.push(d.stable_id);
                    }
                }
                result
            } else {
                db.legacy_sources(source)?
            };
            (start.elapsed(), json!(sources))
        } else {
            if single {
                filter.project_hash = Some("project-1439".to_owned());
            }
            let group = if models {
                PricingGroup::Model
            } else {
                PricingGroup::SourceModel
            };
            let start = Instant::now();
            let rows = if old {
                reference(&db, &filter, models)?
            } else {
                let mut all = Vec::new();
                for page in 0.. {
                    let result = db.pricing_page(&filter, group, page, 6)?;
                    if result.page != page {
                        return Err("unexpected page".into());
                    }
                    all.extend(result.rows.into_iter().map(|r| {
                        (
                            r.source.unwrap_or_default(),
                            r.model,
                            r.total_tokens,
                            r.events,
                            r.priced,
                            r.cost_usd,
                        )
                    }));
                    if !scenario.ends_with(".all") || all.len() >= result.total {
                        break;
                    }
                }
                all
            };
            (start.elapsed(), json!(rows))
        };
        let (connections, sql) = trace::take();
        println!(
            "{}",
            json!({"scenario":scenario,"output":output, "connections":connections,
                             "query_ms":elapsed.as_secs_f64()*1000., "sql":sql})
        );
    }
    Ok(())
}
