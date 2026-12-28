use anyhow::Result;
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone, Store,
    query::{ExplorerDimension, ExplorerMetric, ExplorerQuery},
};

fn crossed_sessions() -> Result<(tempfile::TempDir, Store)> {
    let home = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(home.path().to_owned())?)?;
    store.bootstrap()?;
    store
        .open_connection()?
        .execute_batch(include_str!("fixtures/usage-analysis.sql"))?;
    Ok((home, store))
}

#[test]
fn sessions_deduplicate_within_each_rollup_even_when_other_is_hidden() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            since: Some("2026-05-31".parse()?),
            until: Some("2026-06-01".parse()?),
            ..Default::default()
        },
        metric: ExplorerMetric::Sessions,
        group_by: ExplorerDimension::Model,
        limit: 1,
        include_other: true,
        ..Default::default()
    };
    // codex:shared, claude:shared and codex:tail. The first overlaps
    // alpha and beta. The last overlaps beta and gamma within Other.
    assert_eq!(
        dashboard.statistics_summary(&query.filter)?.session_count,
        3
    );
    // The original export and coverage projections retain group sums.
    assert_eq!(dashboard.explorer(&query)?.totals.value, 4.);
    assert_eq!(
        dashboard
            .explorer_with_coverage(&query)?
            .payload
            .totals
            .value,
        4.
    );
    let visible = dashboard.explorer_analysis(&query)?.report.payload;
    assert_eq!(visible.totals.value, 3.);
    assert_eq!(
        visible
            .rows
            .iter()
            .map(|r| (r.key.as_str(), r.is_other, r.value))
            .collect::<Vec<_>>(),
        [("alpha", false, 2.), ("__other__", true, 2.)],
    );
    assert_eq!(
        visible
            .series
            .iter()
            .map(|p| (p.bucket.as_str(), p.key.as_str(), p.value))
            .collect::<Vec<_>>(),
        [
            ("2026-05-31", "alpha", 1.),
            ("2026-06-01", "__other__", 2.),
            ("2026-06-01", "alpha", 1.),
        ],
    );

    query.include_other = false;
    let hidden = dashboard.explorer_analysis(&query)?.report.payload;
    assert_eq!(hidden.totals.value, 3.);
    assert_eq!(hidden.rows.len(), 1);
    assert_eq!(hidden.rows[0].value, 2.);
    assert_eq!(hidden.series.len(), 2);
    assert!(
        hidden
            .series
            .iter()
            .all(|p| p.key == "alpha" && p.value == 1.)
    );
    Ok(())
}

#[test]
fn integer_rank_and_series_keep_the_last_token_above_f64_precision() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(
        "
        UPDATE usage_event SET total_tokens=9007199254740993, input_tokens=9007199254740993
        WHERE event_key='analysis:e';
        UPDATE usage_bucket_30m SET total_tokens=9007199254740993, input_tokens=9007199254740993
        WHERE model='gamma';
    ",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        group_by: ExplorerDimension::Model,
        metric: ExplorerMetric::TotalTokens,
        limit: 1,
        ..Default::default()
    };
    let visible = dashboard.explorer_analysis(&query)?;
    let exact = visible.integers.expect("unrounded amounts");
    assert_eq!(exact.total, 9_007_199_254_741_048);
    assert_eq!(exact.rows, [9_007_199_254_740_993, 55]);
    assert_eq!(exact.series, [11, 44, 9_007_199_254_740_993]);
    assert_eq!(visible.report.payload.rows[0].key, "gamma");
    assert_eq!(
        dashboard.statistics_summary(&query.filter)?.total_tokens,
        exact.total
    );
    query.include_other = false;
    query.filters.session_id = Some("tail".into());
    query.filters.token_type = Some(llmusage::ExplorerTokenType::Input);
    let scoped = dashboard.explorer_analysis(&query)?.integers.unwrap();
    assert_eq!(scoped.total, 9_007_199_254_741_010);
    assert_eq!(scoped.rows, [9_007_199_254_740_993]);
    assert_eq!(scoped.series, scoped.rows);
    query.group_by = ExplorerDimension::TokenType;
    let mix = dashboard.explorer_analysis(&query)?.integers.unwrap();
    assert_eq!(mix.total, scoped.total);
    assert_eq!(mix.rows, [9_007_199_254_741_010]);
    Ok(())
}

#[test]
fn sibling_tools_split_cost_but_share_one_turn_and_one_session_in_other() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        group_by: ExplorerDimension::Tool,
        limit: 1,
        ..Default::default()
    };
    let missing = dashboard.explorer_analysis(&query)?.report;
    assert!(!missing.payload.support.supported);
    assert_eq!(missing.payload.support.level, "degraded");
    store
        .open_connection()?
        .execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    let cost = dashboard.explorer_analysis(&query)?.report;
    assert_eq!(cost.omitted_sources, ["claude"]);
    assert_eq!(cost.payload.totals.value, 0.375);
    assert_eq!(cost.payload.rows[0].value, 0.1875);
    assert_eq!(cost.payload.rows[1].value, 0.1875);
    let other = cost.pricing.unwrap().rows[1];
    assert_eq!((other.priced, other.samples), (1, 4));

    for (metric, total, top) in [
        (ExplorerMetric::Sessions, 2., 2.),
        (ExplorerMetric::Turns, 4., 3.),
    ] {
        query.metric = metric;
        let data = dashboard.explorer_analysis(&query)?.report.payload;
        assert_eq!(data.totals.value, total);
        assert_eq!(data.rows[0].key, "(non-tool)");
        assert_eq!(data.rows[0].value, top);
        assert!(data.rows[1].is_other);
        assert_eq!(data.rows[1].value, 1.);
        assert_eq!(data.series[0].bucket, "2026-05-31");
        assert!(data.series[0].is_other);
        assert_eq!(data.series[0].value, 1.);
    }
    query.metric = ExplorerMetric::TotalTokens;
    query.filters.tool_name = Some("Read".into());
    let split = dashboard.explorer_analysis(&query)?.report;
    assert_eq!(split.payload.totals.value, 5.5);
    Ok(())
}

#[test]
fn token_component_filter_also_limits_the_token_type_legend() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    conn.execute_batch(
        "UPDATE usage_event SET input_tokens=8, output_tokens=3 WHERE event_key='analysis:a'",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        metric: ExplorerMetric::TotalTokens,
        group_by: ExplorerDimension::TokenType,
        limit: 1,
        ..Default::default()
    };
    query.filters.token_type = Some(llmusage::ExplorerTokenType::Output);
    for (tool, total) in [(None, 3.), (Some("Read"), 1.5)] {
        query.filters.tool_name = tool.map(str::to_string);
        let report = dashboard.explorer_analysis(&query)?.report;
        assert_eq!(report.payload.totals.value, total);
        assert_eq!(report.payload.rows.len(), 1);
        assert_eq!(report.payload.rows[0].key, "output");
        assert_eq!(report.payload.rows[0].value, total);
        assert_eq!(report.payload.series[0].value, total);
        assert!(
            report
                .payload
                .series
                .iter()
                .all(|p| p.key == "output" && !p.is_other)
        );
    }
    Ok(())
}

#[test]
fn date_boundaries_and_additive_totals_match_ranked_and_hidden_groups() -> Result<()> {
    use ExplorerMetric::{AttributedCostUsd, Calls, TotalTokens};
    use llmusage::query::ExplorerGranularity::{Day, Month, Total, Week};
    let (_home, store) = crossed_sessions()?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            since: Some("2026-05-31".parse()?),
            until: Some("2026-06-01".parse()?),
            ..Default::default()
        },
        group_by: ExplorerDimension::Model,
        limit: 1,
        ..Default::default()
    };
    for (period, before, after) in [
        (Day, "2026-05-31", "2026-06-01"),
        (Week, "2026-21", "2026-22"),
        (Month, "2026-05", "2026-06"),
        (Total, "", ""),
    ] {
        query.granularity = period;
        for (metric, leader, total, first) in [
            (Calls, "alpha", 5., 2.),
            (TotalTokens, "beta", 74., 30.),
            (AttributedCostUsd, "alpha", 0.375, 0.375),
        ] {
            query.metric = metric;
            for include_other in [true, false] {
                query.include_other = include_other;
                let report = dashboard.explorer_analysis(&query)?.report;
                let data = report.payload;
                assert_eq!(report.samples, 5);
                assert_eq!(data.totals.value, total);
                assert_eq!(data.rows[0].key, leader);
                assert_eq!(data.rows[0].value, first);
                assert_eq!(data.rows.len(), 1 + usize::from(include_other));
                if include_other {
                    assert!(data.rows[1].is_other);
                    assert_eq!(data.rows[1].value, total - first);
                }
                if let Some(price) = report.pricing {
                    assert_eq!((price.total.priced, price.total.samples), (2, 5));
                    assert_eq!((price.rows[0].priced, price.rows[0].samples), (2, 2));
                    if include_other {
                        assert_eq!((price.rows[1].priced, price.rows[1].samples), (0, 3));
                    }
                }
                if period == Total {
                    assert!(data.series.is_empty());
                    continue;
                }
                for row in &data.rows {
                    let points = data
                        .series
                        .iter()
                        .filter(|point| point.is_other == row.is_other);
                    assert_eq!(points.map(|p| p.value).sum::<f64>(), row.value);
                }
                assert_eq!(data.series.last().unwrap().bucket, after);
                let may = data.series.iter().find(|point| point.bucket == before);
                if include_other || metric != TotalTokens {
                    let point = may.unwrap();
                    assert_eq!(point.is_other, metric == TotalTokens);
                    assert_eq!(
                        point.value,
                        match metric {
                            Calls => 1.,
                            TotalTokens => 11.,
                            _ => 0.375,
                        }
                    );
                } else {
                    assert!(may.is_none());
                }
            }
        }
    }
    Ok(())
}
