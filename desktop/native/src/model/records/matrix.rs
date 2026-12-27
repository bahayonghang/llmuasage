use super::*;
use llmusage::query::StatisticsMetrics;

type Totals = (i64, i64, i64, Option<f64>);

struct Event {
    key: String,
    at: DateTime<Utc>,
    model: String,
    source: String,
    tokens: i64,
    cost: Option<f64>,
}

fn check(actual: &StatisticsMetrics, events: &[&Event]) {
    let priced = events.iter().filter_map(|e| e.cost);
    let expected: Totals = (
        events.iter().map(|e| e.tokens).sum(),
        events.len() as i64,
        priced.clone().count() as i64,
        priced.reduce(|sum, n| sum + n),
    );
    assert_eq!(
        (
            actual.total_tokens,
            actual.event_count,
            actual.priced_records,
            actual.cost_usd
        ),
        expected
    );
}

#[test]
fn nine_selections_by_six_splits_match_independent_ordered_events() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let cutoff = "2026-11-02T06:07:13Z";
    // UTC literals are independent of the production clock and time-zone conversion.
    // The last case really clicks the second local day inside the Lima rolling window.
    for (id, predicate, expected, sessions) in [
        ("all", "1", (3028, 96, 3, Some(0.375)), 63),
        ("codex", "source='codex'", (3016, 91, 1, Some(0.125)), 59),
        (
            "ties",
            "model='ties' AND host_id='local' AND project_hash='north'",
            (2860, 79, 0, None),
            55,
        ),
        ("zero", "model='sonnet'", (0, 1, 1, Some(0.0)), 1),
        ("reported", "source='omp'", (9, 1, 1, Some(0.25)), 1),
        ("empty", "0", (0, 0, 0, None), 0),
        (
            "rolling",
            "event_at >= '2026-11-01T06:07:13Z' AND event_at < '2026-11-02T06:07:13Z'",
            (2887, 91, 2, Some(0.25)),
            63,
        ),
        (
            "fall",
            "event_at >= '2026-11-01T04:00:00Z' AND event_at < '2026-11-02T05:00:00Z'",
            (3014, 92, 3, Some(0.375)),
            63,
        ),
        (
            "exact",
            "event_key='codex:exact'",
            (130, 1, 1, Some(0.125)),
            1,
        ),
    ] {
        let mut scope = Scope {
            timezone: "America/New_York".into(),
            ..Scope::default()
        };
        let mut clock = cutoff;
        match id {
            "codex" => scope.source = "codex".into(),
            "ties" => {
                scope.model = "ties".into();
                scope.host_id = "local".into();
                scope.project_hash = "north".into();
            }
            "zero" => scope.model = "sonnet".into(),
            "reported" => scope.source = "omp".into(),
            "empty" => scope.model = "fixture-absent".into(),
            "rolling" => scope.preset = "rolling24h".into(),
            "fall" => {
                scope.preset = "today".into();
                clock = "2026-11-01T17:00:00Z";
            }
            "exact" => {
                scope.preset = "rolling24h".into();
                clock = "2026-11-01T05:30:00Z";
                scope.timezone = "America/Lima".into();
                scope.source = "codex".into();
                scope.model = "gpt-5".into();
            }
            _ => (),
        }
        let mut page = reader
            .records(
                &paths,
                Request::First(scope, clock.parse()?, Drill::default()),
                &cancel,
            )
            .unwrap();
        if id == "exact" {
            let parent = page.position.selection;
            let calendar = reader
                .record_calendar(&paths, parent.clone(), &cancel)
                .unwrap();
            page = reader
                .records(
                    &paths,
                    Request::Drill(parent, calendar.day(1).unwrap()),
                    &cancel,
                )
                .unwrap();
        }
        let selection = page.position.selection.clone();
        let t = &selection.totals;
        assert_eq!(
            (t.total_tokens, t.event_count, t.priced_records, t.cost_usd),
            expected,
            "{id}"
        );
        assert_eq!(t.session_count, sessions, "{id}");
        let mut query = db.prepare(&format!(
            "SELECT event_key, event_at, model, source, total_tokens,
             CASE WHEN pricing_status != 'unpriced' THEN cost_with_cache_usd END
             FROM usage_event WHERE {predicate} ORDER BY event_at DESC, event_key DESC"
        ))?;
        let events = query
            .query_map([], |r| {
                Ok(Event {
                    key: r.get(0)?,
                    at: r.get::<_, String>(1)?.parse().unwrap(),
                    model: r.get(2)?,
                    source: r.get(3)?,
                    tokens: r.get(4)?,
                    cost: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut keys = Vec::new();
        loop {
            keys.extend(page.rows.drain(..).map(|r| r.event_key));
            let Some(next) = page.next() else { break };
            page = reader.records(&paths, Request::At(next), &cancel).unwrap();
        }
        assert!(keys.iter().eq(events.iter().map(|e| &e.key)), "{id}");
        for (metric, order) in [
            (StatisticsMetric::Tokens, "SUM(total_tokens)"),
            (StatisticsMetric::Records, "COUNT(*)"),
            (
                StatisticsMetric::Cost,
                "SUM(cost_with_cache_usd) FILTER (WHERE pricing_status != 'unpriced')",
            ),
        ] {
            for (split, dimension) in [
                (StatisticsSplit::Source, "source"),
                (StatisticsSplit::Model, "model"),
            ] {
                let chart = reader
                    .record_chart(&paths, selection.clone(), Chart { metric, split }, &cancel)
                    .unwrap();
                let ranks = match split {
                    StatisticsSplit::Source => &chart.sources,
                    StatisticsSplit::Model => &chart.models,
                };
                let mut names = db.prepare(&format!(
                    "SELECT {dimension} FROM usage_event WHERE {predicate} GROUP BY {dimension}
                     ORDER BY {order} DESC, {dimension}"
                ))?;
                let names = names
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                assert_eq!(ranks.len(), names.len().min(6));
                let mut members = vec![Vec::new(); ranks.len()];
                for event in &events {
                    let name = match split {
                        StatisticsSplit::Source => &event.source,
                        StatisticsSplit::Model => &event.model,
                    };
                    let rank = names.iter().position(|n| n == name).unwrap().min(5);
                    members[rank].push(event);
                }
                for (index, row) in ranks.iter().enumerate() {
                    assert_eq!(row.name.as_ref(), (index < 5).then(|| &names[index]));
                    check(&row.metrics, &members[index]);
                }
                let mut points = 0;
                let mut included = 0;
                for (i, period) in chart.periods.iter().enumerate() {
                    if i > 0 {
                        assert!(chart.periods[i - 1].end_at <= period.start_at);
                    }
                    let range = period.start_at..period.end_at;
                    let bucket: Vec<_> = events.iter().filter(|e| range.contains(&e.at)).collect();
                    assert!(!bucket.is_empty());
                    included += bucket.len();
                    check(&period.metrics, &bucket);
                    for (rank, rows) in members.iter().enumerate() {
                        let slice: Vec<_> = rows
                            .iter()
                            .copied()
                            .filter(|e| range.contains(&e.at))
                            .collect();
                        if !slice.is_empty() {
                            let point = chart
                                .series
                                .iter()
                                .find(|point| point.period == i && point.rank as usize == rank)
                                .unwrap();
                            check(&point.metrics, &slice);
                            points += 1;
                        }
                    }
                }
                assert_eq!(included, events.len());
                assert_eq!(points, chart.series.len());
            }
        }
    }
    Ok(())
}
