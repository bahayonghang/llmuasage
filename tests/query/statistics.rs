use anyhow::Result;
use llmusage::{AppPaths, Dashboard, QueryFilter, store::Store};

#[test]
fn statistics_account_for_each_event_before_aggregating() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().to_owned())?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let conn = store.open_connection()?;
    conn.execute_batch("
        INSERT INTO usage_event(event_key, source, model, event_at, hour_start,
            input_tokens, cache_creation_tokens, cache_read_tokens, output_tokens,
            reasoning_output_tokens, total_tokens, session_id, created_at, pricing_status,
            cost_with_cache_usd) VALUES
        ('a','codex','A','2026-03-01T00:00:00Z','','60',0,40,30,10,130,' shared ','','static',0.375),
        ('b','codex','B','2026-03-01T00:00:00Z','',0,6,0,0,0,8,'shared','','snapshot',0),
        ('c','claude','C','2026-03-01T00:00:00Z','',1,0,0,0,0,0,'shared','','unpriced',99);
    ")?;
    let dashboard = Dashboard::open(&store)?;
    let summary = dashboard.statistics_summary(&QueryFilter::default())?;
    assert_eq!(
        (
            summary.total_tokens,
            summary.input_tokens,
            summary.output_tokens
        ),
        (138, 61, 30)
    );
    assert_eq!(
        (
            summary.unclassified_tokens,
            summary.excess_tokens,
            summary.reasoning_output_tokens
        ),
        (2, 1, 10)
    );
    assert_eq!(
        (
            summary.event_count,
            summary.session_count,
            summary.active_days
        ),
        (3, 2, 1)
    );
    assert_eq!((summary.priced_records, summary.cost_usd), (2, Some(0.375)));
    Ok(())
}

#[test]
fn bounded_distributions_keep_tail_and_every_day() -> Result<()> {
    use llmusage::query::StatisticsMetric;
    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().to_owned())?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch(
        "
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<97)
        INSERT INTO usage_event(event_key, source, model, event_at, hour_start,
            input_tokens, cache_creation_tokens, cache_read_tokens, output_tokens,
            reasoning_output_tokens, total_tokens, created_at, pricing_status, cost_with_cache_usd)
        SELECT 'e'||i,'codex','m'||i,date('2026-01-01','+'||i||' day')||'T12:00:00Z','',
            i,0,0,0,0,i,'','static',1 FROM n;
    ",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let dist =
        dashboard.statistics_distribution(&QueryFilter::default(), StatisticsMetric::Tokens)?;
    assert!(dist.periods.len() <= 48);
    assert_eq!(
        dist.periods
            .iter()
            .map(|p| p.metrics.total_tokens)
            .sum::<i64>(),
        4753
    );
    assert_eq!(dist.sources.len(), 1);
    assert_eq!(dist.models.len(), 6);
    assert_eq!(dist.models[0].name.as_deref(), Some("m97"));
    assert_eq!(dist.models[5].name, None);
    assert_eq!(dist.models[5].metrics.event_count, 92);
    assert_eq!(dist.models[5].metrics.total_tokens, 4278);
    Ok(())
}
