use anyhow::Result;
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone, Store,
    query::{ExplorerCount, ExplorerDimension, ExplorerMetric, ExplorerQuery},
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
    let exact = visible.counts.expect("unrounded amounts");
    assert_eq!(exact.total, ExplorerCount::from(9_007_199_254_741_048));
    assert_eq!(
        exact.rows,
        [
            ExplorerCount::from(9_007_199_254_740_993),
            ExplorerCount::from(55)
        ]
    );
    assert_eq!(
        exact.series,
        [
            ExplorerCount::from(11),
            ExplorerCount::from(44),
            ExplorerCount::from(9_007_199_254_740_993)
        ]
    );
    assert_eq!(visible.report.payload.rows[0].key, "gamma");
    assert_eq!(
        ExplorerCount::from(dashboard.statistics_summary(&query.filter)?.total_tokens),
        exact.total
    );
    query.include_other = false;
    query.filters.session_id = Some("tail".into());
    query.filters.token_type = Some(llmusage::ExplorerTokenType::Input);
    let scoped = dashboard.explorer_analysis(&query)?.counts.unwrap();
    assert_eq!(scoped.total, ExplorerCount::from(9_007_199_254_741_010));
    assert_eq!(scoped.rows, [ExplorerCount::from(9_007_199_254_740_993)]);
    assert_eq!(scoped.series, scoped.rows);
    query.group_by = ExplorerDimension::TokenType;
    let mix = dashboard.explorer_analysis(&query)?.counts.unwrap();
    assert_eq!(mix.total, scoped.total);
    assert_eq!(mix.rows, [ExplorerCount::from(9_007_199_254_741_010)]);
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

#[test]
fn session_ranking_keeps_sources_apart_and_combines_hosts() -> Result<()> {
    use ExplorerMetric::{AttributedCostUsd, Calls, Sessions, TotalTokens, Turns};
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    // Same source and ID on another host is still one session.
    conn.execute_batch(
        "UPDATE usage_event SET host_id='other-host' WHERE event_key='analysis:b';
         UPDATE usage_bucket_30m SET host_id='other-host' WHERE model='beta' AND project_hash='partial';",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        metric: TotalTokens,
        group_by: ExplorerDimension::Session,
        limit: 1,
        ..Default::default()
    };
    // The Web/export projection retains its original bare-ID ranking.
    assert_eq!(dashboard.explorer(&query)?.rows[0].value, 38.);
    let top = dashboard.explorer_analysis(&query)?.report.payload;
    assert_eq!(top.rows[0].value, 36.);
    assert_eq!(top.rows[0].key, "codex:tail");
    assert!(top.rows[1].is_other);
    assert_eq!(top.rows[1].value, 38.);
    assert_eq!(
        dashboard.statistics_summary(&query.filter)?.session_count,
        3
    );
    query.limit = 8;
    let full = dashboard.explorer_analysis(&query)?.report.payload;
    assert_eq!(
        full.rows
            .iter()
            .map(|r| (r.key.as_str(), r.value))
            .collect::<Vec<_>>(),
        [
            ("codex:tail", 36.),
            ("codex:shared", 24.),
            ("claude:shared", 14.)
        ],
    );
    query.filter.host_id = Some("other-host".into());
    let scoped = dashboard.explorer_analysis(&query)?.report.payload;
    assert_eq!(scoped.rows.len(), 1);
    assert_eq!(
        (scoped.rows[0].key.as_str(), scoped.rows[0].value),
        ("codex:shared", 13.)
    );
    query.filter.host_id = None;

    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    // Supply one Claude turn and a linked call so both attribution sources participate.
    conn.execute_batch(
        "INSERT INTO usage_turn (
            turn_key, source, session_id, source_path_hash, project_hash, primary_model, started_at,
            category, has_edits, retries, one_shot, call_count, input_tokens, cache_read_tokens,
            cache_creation_tokens, output_tokens, reasoning_output_tokens, total_tokens, created_at)
         SELECT 'turn:' || event_key, source, session_id, 'fixture', project_hash, model, event_at,
                'coding', 0, 0, 1, 1, input_tokens,0,0,0,0,total_tokens,created_at
         FROM usage_event WHERE event_key='analysis:c';
         INSERT INTO usage_tool_call (
            tool_call_key, turn_key, event_key, source, session_id, source_path_hash, project_hash,
            model, occurred_at, tool_name, tool_kind, input_fingerprint, safe_preview, created_at)
         SELECT 'analysis:extra','turn:' || event_key,event_key,source,session_id,'fixture',project_hash,
                model,event_at,'Read','read','fixture','fixture',created_at
         FROM usage_event WHERE event_key='analysis:c';",
    )?;
    for attributed in [false, true] {
        query.filters.is_tool = attributed.then_some(true);
        for metric in [AttributedCostUsd, Calls, Turns, Sessions, TotalTokens] {
            query.metric = metric;
            let report = dashboard.explorer_analysis(&query)?.report;
            let expected = match metric {
                AttributedCostUsd => (0.375, 0.),
                Calls => (2., 1.),
                Turns if !attributed => (2., 1.),
                TotalTokens => (if attributed { 11. } else { 24. }, 14.),
                _ => (1., 1.),
            };
            for (key, amount) in [("codex:shared", expected.0), ("claude:shared", expected.1)] {
                let row = report.payload.rows.iter().find(|r| r.key == key).unwrap();
                assert_eq!(row.value, amount, "{metric:?} {key} {attributed}");
                let points = report.payload.series.iter().filter(|r| r.key == key);
                assert_eq!(
                    points.map(|p| p.value).sum::<f64>(),
                    if !attributed && metric == Sessions && key == "codex:shared" {
                        2.
                    } else {
                        amount
                    }
                );
            }
            if let Some(pricing) = report.pricing {
                assert_eq!(pricing.total.priced, if attributed { 3 } else { 2 });
            }
        }
    }
    Ok(())
}

#[test]
fn cost_coverage_counts_filtered_events_before_limit_but_tools_after_splitting() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    store
        .open_connection()?
        .execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    let db = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            since: Some("2026-06-01".parse()?),
            ..Default::default()
        },
        limit: 0,
        include_other: false,
        ..Default::default()
    };
    query.filters.session_id = Some(" shared ".into());
    // 午夜前的付费事件和另一个会话排除后，余下一条免费和一条未定价。
    let filtered = db.explorer_with_coverage(&query)?;
    assert_eq!(filtered.payload.rows.len(), 1);
    assert_eq!(filtered.payload.totals.value, 0.);
    assert_eq!(filtered.samples, 2);
    let pricing = filtered.pricing.unwrap();
    assert_eq!((pricing.total.priced, pricing.total.samples), (1, 2));

    query.filter.since = None;
    for (name, samples, cost) in [("Read", 1, 0.1875), ("missing", 0, 0.)] {
        query.filters.tool_name = Some(name.into());
        let report = db.explorer_with_coverage(&query)?;
        assert!(report.payload.support.supported);
        assert_eq!(report.payload.support.strategy, "attribution");
        assert_eq!(report.payload.support.level, "degraded");
        assert_eq!(report.omitted_sources, ["claude"]);
        assert_eq!(report.payload.totals.value, cost);
        assert_eq!(report.samples, samples);
        let total = report.pricing.unwrap().total;
        assert_eq!((total.priced, total.samples), (samples, samples));
    }
    Ok(())
}

#[test]
fn cost_coverage_breaks_ties_by_display_label_and_keeps_daily_prices_with_keys() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    // 两组费用相同；项目名的顺序与键相反，跨日改名后仍用全期名称。
    store.open_connection()?.execute_batch(
        "UPDATE usage_event SET project_ref = CASE event_key
             WHEN 'analysis:a' THEN 'Old'
             WHEN 'analysis:b' THEN 'Bravo'
             WHEN 'analysis:c' THEN 'Free'
             ELSE 'Alpha' END;
         UPDATE usage_event SET pricing_status='static', cost_with_cache_usd=0.375
             WHERE event_key='analysis:d';
         UPDATE usage_event SET cost_with_cache_usd=9 WHERE event_key='analysis:e';",
    )?;
    let db = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        },
        metric: ExplorerMetric::AttributedCostUsd,
        limit: 2,
        include_other: true,
        ..Default::default()
    };
    // 同一批记录按模型分组时尾项未定价，按项目分组时尾项免费。
    for (dimension, ranked, daily) in [
        (
            ExplorerDimension::Model,
            [
                ("alpha", "alpha", 0.375, 2, 2),
                ("beta", "beta", 0.375, 1, 2),
                ("__other__", "Other", 0., 0, 1),
            ],
            [
                ("2026-05-31", "alpha", "alpha", 0.375, 1, 1),
                ("2026-06-01", "__other__", "Other", 0., 0, 1),
                ("2026-06-01", "alpha", "alpha", 0., 1, 1),
                ("2026-06-01", "beta", "beta", 0.375, 1, 2),
            ],
        ),
        (
            ExplorerDimension::Project,
            [
                ("unknown", "Alpha", 0.375, 1, 2),
                ("partial", "Bravo", 0.375, 1, 2),
                ("__other__", "Other", 0., 1, 1),
            ],
            [
                ("2026-05-31", "partial", "Bravo", 0.375, 1, 1),
                ("2026-06-01", "__other__", "Other", 0., 1, 1),
                ("2026-06-01", "partial", "Bravo", 0., 0, 1),
                ("2026-06-01", "unknown", "Alpha", 0.375, 1, 2),
            ],
        ),
    ] {
        query.group_by = dimension;
        let report = db.explorer_with_coverage(&query)?;
        let data = report.payload;
        let pricing = report.pricing.unwrap();
        assert_eq!((data.totals.value, report.samples), (0.75, 5));
        assert_eq!((pricing.total.priced, pricing.total.samples), (3, 5));
        assert_eq!((data.rows.len(), pricing.rows.len()), (3, 3));
        assert_eq!((data.series.len(), pricing.series.len()), (4, 4));
        for (i, (key, label, value, priced, samples)) in ranked.into_iter().enumerate() {
            let row = &data.rows[i];
            let count = pricing.rows[i];
            assert_eq!((row.key.as_str(), row.label.as_str()), (key, label));
            assert_eq!(row.is_other, i == 2);
            assert_eq!(row.value, value);
            assert_eq!((count.priced, count.samples), (priced, samples));
        }
        for (i, (bucket, key, label, value, priced, samples)) in daily.into_iter().enumerate() {
            let point = &data.series[i];
            let count = pricing.series[i];
            assert_eq!(point.bucket, bucket);
            assert_eq!((point.key.as_str(), point.label.as_str()), (key, label));
            assert_eq!(point.is_other, i == 1);
            assert_eq!(point.value, value);
            assert_eq!((count.priced, count.samples), (priced, samples));
        }
    }
    Ok(())
}

#[test]
fn other_cost_sums_only_prices_in_the_hidden_groups() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    let dashboard = Dashboard::open(&store)?;
    for amount in [0.01, 1e-18] {
        conn.execute(
            "UPDATE usage_event SET cost_with_cache_usd=?1, pricing_status='static'
             WHERE event_key='analysis:e'",
            [amount],
        )?;
        for dimension in [ExplorerDimension::Model, ExplorerDimension::IsTool] {
            let mut query = ExplorerQuery {
                filter: QueryFilter {
                    timezone: ReportTimezone::Utc,
                    ..Default::default()
                },
                group_by: dimension,
                limit: 1,
                ..Default::default()
            };
            let report = dashboard.explorer_analysis(&query)?.report;
            let pricing = report.pricing.unwrap();
            let tail = &report.payload.rows[1];
            assert!(tail.is_other);
            assert_eq!(tail.value, amount);
            assert_eq!((pricing.rows[1].priced, pricing.rows[1].samples), (1, 3));
            let point = report.payload.series.iter().find(|p| p.is_other).unwrap();
            assert_eq!(point.value, amount);
            assert_eq!(point.value, tail.value);
            query.include_other = false;
            let hidden = dashboard.explorer_analysis(&query)?.report;
            assert_eq!(hidden.payload.rows.len(), 1);
            assert_eq!(hidden.payload.totals.value, report.payload.totals.value);
            assert!(!hidden.payload.series.iter().any(|p| p.is_other));
        }
    }
    Ok(())
}

#[test]
fn attributed_tokens_keep_whole_rows_alongside_fractional_sibling_shares() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    conn.execute_batch(
        "UPDATE usage_event SET total_tokens=9007199254740993,input_tokens=9007199254740993
         WHERE event_key='analysis:e';
         UPDATE usage_bucket_30m SET total_tokens=9007199254740993,input_tokens=9007199254740993
         WHERE model='gamma';",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            model: Some("gamma".into()),
            ..Default::default()
        },
        metric: ExplorerMetric::TotalTokens,
        group_by: ExplorerDimension::Tool,
        ..Default::default()
    };
    let exact = dashboard
        .explorer_analysis(&query)?
        .counts
        .expect("whole non-tool event");
    assert_eq!(exact.total, ExplorerCount::from(9_007_199_254_740_993));
    assert_eq!(exact.rows, [ExplorerCount::from(9_007_199_254_740_993)]);
    assert_eq!(exact.series, exact.rows);
    query.filter.model = None;
    let mixed = dashboard.explorer_analysis(&query)?;
    let exact = mixed.counts.expect("integer parts survive siblings");
    assert_eq!(exact.total, ExplorerCount::from(9_007_199_254_741_034));
    assert_eq!(
        exact
            .rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["9007199254741023", "5.5", "5.5"]
    );
    assert_eq!(
        exact
            .series
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["5.5", "5.5", "9007199254741023"]
    );
    assert_eq!(mixed.report.payload.rows[1].value, 5.5);
    assert_eq!(mixed.report.payload.rows[2].value, 5.5);
    query.limit = 1;
    let merged = dashboard.explorer_analysis(&query)?.counts.unwrap();
    assert_eq!(merged.total, exact.total);
    assert_eq!(
        merged.rows,
        [
            ExplorerCount::from(9_007_199_254_741_023),
            ExplorerCount::from(11)
        ]
    );
    assert_eq!(
        merged.series,
        [
            ExplorerCount::from(11),
            ExplorerCount::from(9_007_199_254_741_023)
        ]
    );
    query.group_by = ExplorerDimension::TokenType;
    query.filters.is_tool = Some(false);
    let components = dashboard.explorer_analysis(&query)?.counts.unwrap();
    assert_eq!(components.total, ExplorerCount::from(9_007_199_254_741_023));
    assert_eq!(
        components.rows[0],
        ExplorerCount::from(9_007_199_254_741_023)
    );
    Ok(())
}

fn paid_tools() -> ExplorerQuery {
    ExplorerQuery {
        filter: QueryFilter {
            timezone: ReportTimezone::Utc,
            model: Some("alpha".into()),
            until: Some("2026-05-31".parse().unwrap()),
            ..Default::default()
        },
        metric: ExplorerMetric::TotalTokens,
        group_by: ExplorerDimension::Tool,
        limit: 1,
        ..Default::default()
    }
}

#[test]
fn twenty_two_shares_of_fifteen_accumulate_to_exact_whole_tokens() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-siblings.sql"))?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = paid_tools();
    let read = dashboard.explorer_analysis(&query)?;
    assert_eq!(read.report.samples, 22);
    assert_eq!(read.report.payload.rows[0].key, "Read");
    assert_eq!(read.report.payload.totals.value, 15.);
    let exact = read.counts.unwrap();
    assert_eq!(exact.total, ExplorerCount::from(15));
    assert_eq!(exact.rows, [ExplorerCount::from(15)]);
    assert_eq!(exact.series, exact.rows);

    query.filter.model = None;
    query.filter.until = None;
    let both = dashboard.explorer_analysis(&query)?;
    assert!(both.report.payload.rows[1].is_other);
    let exact = both.counts.unwrap();
    assert_eq!(exact.total, ExplorerCount::from(64));
    assert_eq!(
        exact.rows,
        [ExplorerCount::from(49), ExplorerCount::from(15)]
    );
    assert_eq!(
        exact.series,
        [ExplorerCount::from(15), ExplorerCount::from(49)]
    );
    Ok(())
}

#[test]
fn two_half_tokens_above_doubles_precision_survive_ranking_and_filtering() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    conn.execute_batch(
        "UPDATE usage_event SET total_tokens=9007199254740993,input_tokens=9007199254740993
         WHERE event_key='analysis:a';
         UPDATE usage_bucket_30m SET total_tokens=9007199254740993,input_tokens=9007199254740993
         WHERE model='alpha' AND source='codex';",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = paid_tools();
    let both = dashboard.explorer_analysis(&query)?;
    assert_eq!(
        both.counts.as_ref().unwrap().total,
        ExplorerCount::from(9_007_199_254_740_993)
    );
    assert_eq!(both.report.payload.rows[0].key, "Edit");
    assert!(both.report.payload.rows[1].is_other);
    let half = "4503599627370496.5";
    let exact = both.counts.unwrap();
    assert_eq!(exact.rows.len(), 2);
    assert_eq!(exact.series.len(), 2);
    for count in exact.rows.iter().chain(&exact.series) {
        assert_eq!(count.to_string(), half);
    }
    query.filters.tool_name = Some("Read".into());
    let single = dashboard.explorer_analysis(&query)?;
    assert_eq!(single.report.samples, 1);
    let exact = single.counts.unwrap();
    assert_eq!(exact.total.to_string(), half);
    assert_eq!(exact.series, exact.rows);
    assert_eq!(exact.rows, [exact.total]);
    Ok(())
}

#[test]
fn a_quarter_token_breaks_a_large_tie_before_assigning_other() -> Result<()> {
    let (_home, store) = crossed_sessions()?;
    let conn = store.open_connection()?;
    conn.execute_batch(include_str!("fixtures/usage-analysis-tools.sql"))?;
    conn.execute_batch(
        "UPDATE usage_event SET total_tokens=9007199254740992,input_tokens=9007199254740992
         WHERE event_key='analysis:a';
         UPDATE usage_event SET total_tokens=1,input_tokens=1
         WHERE event_key='analysis:d';
         INSERT INTO usage_tool_call (
            tool_call_key, turn_key, event_key, source, session_id, source_path_hash, project_hash,
            model, occurred_at, tool_name, tool_kind, input_fingerprint, safe_preview, created_at
         )
         SELECT 'analysis:quarter-' || name,'turn:' || event_key,event_key,source,session_id,
                'fixture',project_hash,model,event_at,name,'read',name,name,created_at
         FROM usage_event CROSS JOIN (SELECT 'Read' AS name UNION ALL SELECT 'A' UNION ALL SELECT 'B' UNION ALL SELECT 'C')
         WHERE event_key='analysis:d';",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = paid_tools();
    query.filter.model = None;
    query.filter.until = None;
    query.filters.is_tool = Some(true);
    let result = dashboard.explorer_analysis(&query)?;
    assert_eq!(result.report.payload.rows[0].key, "Read");
    assert!(result.report.payload.rows[1].is_other);
    let exact = result.counts.unwrap();
    assert_eq!(exact.rows[0].to_string(), "4503599627370496.25");
    assert_eq!(exact.rows[1].to_string(), "4503599627370496.75");
    assert_eq!(exact.total.to_string(), "9007199254740993");
    assert!(exact.rows[1] > exact.rows[0]);
    Ok(())
}
