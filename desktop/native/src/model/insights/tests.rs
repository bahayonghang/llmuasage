use super::*;
use llmusage::{
    Dashboard, Fixture, QueryFilter, SeedEvent, SourceKind,
    query::{StatisticsWindow, TrendLimit},
};

fn cutoff() -> DateTime<Utc> {
    "2026-11-02T05:00:00Z".parse().unwrap()
}

fn day() -> Scope {
    Scope {
        preset: "custom".into(),
        since: "2026-11-01".into(),
        until: "2026-11-01".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    }
}

#[test]
fn overview_keeps_zero_events_and_per_record_diagnostics_across_accounting_versions()
-> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture
        .store()
        .mark_current_token_accounting(SourceKind::AntigravityApp)?;
    fixture
        .store()
        .set_meta_value("token_accounting_version.codex", "2")?;
    let seed = || SeedEvent {
        event_at: "2026-11-01T01:00:00-05:00",
        session_id: Some("one"),
        model: "private-model",
        ..Default::default()
    };
    // Native v3 has disjoint output and reasoning. The historical rows have
    // +3 and -3 channel gaps: neither may disappear in the aggregate.
    fixture.seed_event(SeedEvent {
        event_key: "native",
        source: "antigravity_app",
        source_path_hash: Some("db"),
        input_tokens: 8,
        cache_read_tokens: 10,
        cache_creation_tokens: 2,
        output_tokens: 6,
        reasoning_output_tokens: 4,
        total_tokens: 30,
        pricing_status: "static",
        ..seed()
    })?;
    fixture.seed_event(SeedEvent {
        event_key: "old-short",
        input_tokens: 0,
        output_tokens: 7,
        reasoning_output_tokens: 2,
        total_tokens: 10,
        pricing_status: "source_reported",
        cost_with_cache_usd: 0.125,
        ..seed()
    })?;
    fixture.seed_event(SeedEvent {
        event_key: "old-long",
        session_id: Some(" one "),
        input_tokens: 0,
        output_tokens: 7,
        total_tokens: 4,
        ..seed()
    })?;
    fixture.seed_event(SeedEvent {
        event_key: "zero",
        session_id: Some("two"),
        input_tokens: 0,
        total_tokens: 0,
        ..seed()
    })?;
    fixture.seed_event(SeedEvent {
        event_key: "outside",
        event_at: "2026-11-02T05:00:00Z",
        ..seed()
    })?;
    let reader = Reader::default();
    let summary = reader
        .summary(fixture.paths(), &day(), cutoff(), &Cancel::default())
        .unwrap();
    assert_eq!(
        (summary.events, summary.sessions, summary.tokens),
        (4, 3, 44)
    );
    assert_eq!(
        (
            summary.input,
            summary.output,
            summary.cache_read,
            summary.cache_creation
        ),
        (8, 20, 10, 2)
    );
    assert_eq!(summary.cache_read_share, Some(0.5));
    assert_eq!((summary.reasoning, summary.separate_reasoning), (6, 4));
    assert_eq!((summary.unclassified, summary.excess), (3, 3));
    assert_eq!((summary.priced, summary.cost), (2, Some(0.125)));
    assert!(summary.legacy);

    let web = Dashboard::open(fixture.store())?
        .with_statistics_window(
            StatisticsWindow::parse(Some("custom"), Some("2026-11-02T05:00:00Z")).unwrap(),
        )
        .statistics_summary(&QueryFilter {
            timezone: llmusage::ReportTimezone::Iana("America/New_York".parse()?),
            since: Some("2026-11-01".parse()?),
            until: Some("2026-11-01".parse()?),
            ..Default::default()
        })?;
    assert_eq!(
        (web.total_tokens, web.session_count, web.event_count),
        (44, 3, 4)
    );
    assert_eq!((web.unclassified_tokens, web.excess_tokens), (3, 3));
    assert_eq!(
        (web.cost_usd, web.cache_read_share),
        (Some(0.125), Some(0.5))
    );
    Ok(())
}

#[test]
fn repeated_hour_gap_and_remainder_are_distinct_from_measured_zero() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (source, model, at, value) in [
        ("codex", "Other", "01:05:00-04:00", 30),
        ("claude", "B", "01:05:00-05:00", 24),
        ("omp", "C", "01:30:00-05:00", 12),
        ("pi", "D", "01:30:00-05:00", 9),
        ("opencode", "E", "01:40:00-05:00", 7),
        ("antigravity", "F", "01:50:00-05:00", 4),
        ("antigravity_ide", "G", "05:15:00-05:00", 0),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: model,
            model,
            source,
            event_at: &format!("2026-11-01T{at}"),
            input_tokens: value,
            total_tokens: value,
            ..Default::default()
        })?;
    }
    let reader = Reader::default();
    let cancel = Cancel::default();
    let summary = reader
        .summary(fixture.paths(), &day(), cutoff(), &cancel)
        .unwrap();
    assert_eq!(summary.tokens, 86);
    let data = reader
        .insights(
            fixture.paths(),
            day(),
            cutoff(),
            TrendGranularity::Auto,
            summary.clone(),
            &cancel,
        )
        .unwrap();
    let points: Vec<_> = data
        .bands
        .iter()
        .map(|band| {
            (
                band.start.format("%H:%M %:z").to_string(),
                (band.end - band.start).num_hours(),
                band.reading.map(|r| r.total),
            )
        })
        .collect();
    assert_eq!(
        points,
        [
            ("01:00 -04:00".into(), 1, Some(30)),
            ("01:00 -05:00".into(), 1, Some(56)),
            ("02:00 -05:00".into(), 3, None),
            ("05:00 -05:00".into(), 1, Some(0)),
        ]
    );
    assert_eq!(data.bands[2].width, 0.5);
    let models: Vec<_> = data
        .models
        .iter()
        .map(|r| (r.name.as_deref(), r.metrics.total_tokens))
        .collect();
    assert_eq!(
        models,
        [
            (Some("Other"), 30),
            (Some("B"), 24),
            (Some("C"), 12),
            (Some("D"), 9),
            (Some("E"), 7),
            (None, 4)
        ]
    );
    let sources: Vec<_> = data
        .sources
        .iter()
        .map(|r| (r.name.as_deref(), r.metrics.total_tokens))
        .collect();
    assert_eq!(
        sources,
        [
            (Some("codex"), 30),
            (Some("claude"), 24),
            (Some("omp"), 12),
            (Some("pi"), 9),
            (Some("opencode"), 7),
            (None, 4)
        ]
    );
    assert_eq!(data.sources[5].metrics.event_count, 2);

    fixture.seed_event(SeedEvent {
        event_key: "late",
        event_at: "2026-11-01T10:00:00Z",
        ..Default::default()
    })?;
    assert_eq!(
        reader
            .insights(
                fixture.paths(),
                day(),
                cutoff(),
                TrendGranularity::Auto,
                summary,
                &cancel
            )
            .unwrap_err(),
        LoadError::Changed
    );
    let refreshed = reader
        .summary(fixture.paths(), &day(), cutoff(), &cancel)
        .unwrap();
    let updated = reader
        .insights(
            fixture.paths(),
            day(),
            cutoff(),
            TrendGranularity::Auto,
            refreshed,
            &cancel,
        )
        .unwrap();
    assert_eq!(updated.bands[3].reading.unwrap().total, 1);
    Ok(())
}

#[test]
fn rolling_partial_hours_keep_all_dimensions_and_the_web_price_basis() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let seed = || SeedEvent {
        event_at: "2026-11-01T10:00:00Z",
        source: "claude",
        model: "lab",
        project_hash: "north",
        input_tokens: 0,
        output_tokens: 3,
        total_tokens: 3,
        pricing_status: "snapshot",
        ..Default::default()
    };
    for event in [
        SeedEvent {
            event_key: "start",
            event_at: "2026-10-31T02:30:00-04:00",
            ..seed()
        },
        SeedEvent {
            event_key: "last",
            event_at: "2026-11-01T01:29:59-05:00",
            ..seed()
        },
        SeedEvent {
            event_key: "cutoff",
            event_at: "2026-11-01T01:30:00-05:00",
            ..seed()
        },
        SeedEvent {
            event_key: "source",
            event_at: "2026-11-01T05:00:00Z",
            source: "codex",
            ..seed()
        },
        SeedEvent {
            event_key: "project",
            event_at: "2026-11-01T05:00:00Z",
            project_hash: "south",
            ..seed()
        },
        SeedEvent {
            event_key: "model",
            event_at: "2026-11-01T05:00:00Z",
            model: "other",
            ..seed()
        },
    ] {
        fixture.seed_event(event)?;
    }
    let scope = Scope {
        preset: "rolling24h".into(),
        timezone: "America/New_York".into(),
        source: "claude".into(),
        host_id: "local".into(),
        project_hash: "north".into(),
        model: "lab".into(),
        ..Default::default()
    };
    let clock = "2026-11-01T06:30:00Z";
    let reader = Reader::default();
    let cancel = Cancel::default();
    let summary = reader
        .summary(fixture.paths(), &scope, clock.parse()?, &cancel)
        .unwrap();
    assert_eq!((summary.events, summary.priced, summary.tokens), (2, 2, 6));
    assert_eq!((summary.cost, summary.cache_read_share), (Some(0.0), None));
    let data = reader
        .insights(
            fixture.paths(),
            scope,
            clock.parse()?,
            TrendGranularity::Auto,
            summary,
            &cancel,
        )
        .unwrap();
    assert_eq!(data.peak(Basis::Composition), 3);
    assert_eq!(
        data.bands[0].start.to_rfc3339(),
        "2026-10-31T02:30:00-04:00"
    );
    assert_eq!(data.bands[2].end.to_rfc3339(), "2026-11-01T01:30:00-05:00");
    assert_eq!(data.bands[1].width, 23.0 / 24.0);
    assert_eq!(data.bands[2].reading.unwrap().output, 3);
    let web = Dashboard::open(fixture.store())?
        .with_statistics_window(StatisticsWindow::parse(Some("rolling24h"), Some(clock)).unwrap())
        .record_distribution(
            &QueryFilter {
                timezone: llmusage::ReportTimezone::Iana("America/New_York".parse()?),
                source: Some(SourceKind::Claude),
                host_id: Some("local".into()),
                model: Some("lab".into()),
                project_hash: Some("north".into()),
                ..Default::default()
            },
            StatisticsMetric::Tokens,
            None,
            &Default::default(),
        )?;
    assert_eq!(web.periods.len(), 2);
    assert_eq!(web.periods[0].start_at, data.bands[0].start);
    assert_eq!(web.periods[1].end_at, data.bands[2].end);
    for row in [
        &web.models[0],
        &web.sources[0],
        &data.models[0],
        &data.sources[0],
    ] {
        assert_eq!(row.metrics.total_tokens, 6);
        assert_eq!(row.metrics.cost_usd, Some(0.0));
    }
    Ok(())
}

#[test]
fn overview_rejects_the_right_revision_for_the_wrong_scope_or_anchor() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        event_at: "2026-11-01T09:30:00Z",
        model: "one",
        ..Default::default()
    })?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let paths = fixture.paths();
    let scope = Scope {
        preset: "rolling24h".into(),
        timezone: "UTC".into(),
        ..Default::default()
    };
    let anchor = cutoff();
    let summary = reader.summary(paths, &scope, anchor, &cancel).unwrap();
    assert_eq!(summary.tokens, 1);
    // The range, filtered model and shifted hour have identical totals here.
    for (selection, at) in [
        (
            Scope {
                model: "one".into(),
                ..scope.clone()
            },
            anchor,
        ),
        (scope.clone(), anchor + chrono::Duration::hours(1)),
    ] {
        assert_eq!(
            reader
                .insights(
                    paths,
                    selection,
                    at,
                    TrendGranularity::Auto,
                    summary.clone(),
                    &cancel
                )
                .unwrap_err(),
            LoadError::Changed
        );
    }
    let valid = reader
        .insights(
            paths,
            scope,
            anchor,
            TrendGranularity::Auto,
            summary,
            &cancel,
        )
        .unwrap();
    assert_eq!(valid.bands[0].reading.unwrap().total, 1);
    Ok(())
}

#[test]
fn overview_retry_never_bootstraps_a_missing_store() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        event_at: "2026-11-01T09:30:00Z",
        ..Default::default()
    })?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let summary = reader
        .summary(fixture.paths(), &day(), cutoff(), &cancel)
        .unwrap();
    assert_eq!(summary.events, 1);
    // A profile junction may now point at a directory with no database.
    // An old chart retry cannot authorize a second writer in that directory.
    let empty = tempfile::tempdir()?;
    let moved = AppPaths::with_root(empty.path().to_path_buf())?;
    let result = reader.insights(
        &moved,
        day(),
        cutoff(),
        TrendGranularity::Auto,
        summary,
        &cancel,
    );
    assert!(!moved.db_path.exists(), "retry created a new database");
    assert_eq!(result.unwrap_err(), LoadError::Changed);
    Ok(())
}

#[test]
fn a_quarter_of_history_is_daily_and_other_granularities_keep_its_totals() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (key, at, total) in [
        ("first", "2026-08-03T12:00:00Z", 5),
        ("middle", "2026-09-06T12:00:00Z", 7),
        ("last", "2026-10-31T12:00:00Z", 11),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: key,
            event_at: at,
            input_tokens: total,
            total_tokens: total,
            ..Default::default()
        })?;
    }
    let scope = Scope {
        timezone: "UTC".into(),
        ..Scope::default()
    };
    let reader = Reader::default();
    let cancel = Cancel::default();
    let summary = reader
        .summary(fixture.paths(), &scope, cutoff(), &cancel)
        .unwrap();
    for (granularity, unit, first) in [
        (TrendGranularity::Auto, TrendUnit::Day, "2026-08-04"),
        (TrendGranularity::Week, TrendUnit::Week, "2026-08-10"),
        (TrendGranularity::Month, TrendUnit::Month, "2026-09-01"),
        // 90 days cannot be read by the hour.
        (TrendGranularity::Hour, TrendUnit::Day, "2026-08-04"),
    ] {
        let data = reader
            .insights(
                fixture.paths(),
                scope.clone(),
                cutoff(),
                granularity,
                summary.clone(),
                &cancel,
            )
            .unwrap();
        assert_eq!(data.unit, Some(unit));
        assert_eq!(
            data.bands[0].end.date_naive().to_string(),
            first,
            "{granularity:?}"
        );
        let total: u64 = data
            .bands
            .iter()
            .filter_map(|b| b.reading)
            .map(|r| r.total)
            .sum();
        assert_eq!(total, summary.tokens);
        assert_eq!(
            data.options[0].limit,
            Some(TrendLimit::TooLong { max_days: 7 })
        );
    }
    Ok(())
}

#[test]
fn an_empty_selection_is_a_normal_result_but_missing_periods_are_a_change() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        event_at: "2026-11-01T09:30:00Z",
        ..Default::default()
    })?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    for (since, until, unit) in [
        ("", "", None),
        ("2026-11-01", "", None),
        ("", "2026-11-01", None),
        ("2026-11-01", "2026-11-02", Some(TrendUnit::Hour)),
    ] {
        let scope = Scope {
            preset: "custom".into(),
            since: since.into(),
            until: until.into(),
            model: "missing".into(),
            timezone: "UTC".into(),
            ..Scope::default()
        };
        let read = |summary| {
            reader.insights(
                fixture.paths(),
                scope.clone(),
                cutoff(),
                TrendGranularity::Auto,
                summary,
                &cancel,
            )
        };
        let summary = reader
            .summary(fixture.paths(), &scope, cutoff(), &cancel)
            .unwrap();
        assert_eq!(summary.events, 0);
        let data = read(summary.clone()).unwrap();
        assert!(data.bands.is_empty());
        assert_eq!(data.unit, unit, "{since} to {until}");
        assert_eq!(
            data.options[0].limit,
            unit.is_none().then_some(TrendLimit::NoRecords)
        );
        let nonempty = Summary {
            events: 1,
            ..summary
        };
        assert_eq!(read(nonempty).unwrap_err(), LoadError::Changed);
    }
    Ok(())
}

/// One hour of records, read by the hour.
fn hour(events: &[(u64, u64, u64)]) -> anyhow::Result<(Summary, Insights)> {
    let fixture = Fixture::new()?;
    for (index, &(total, input, output)) in events.iter().enumerate() {
        fixture.seed_event(SeedEvent {
            event_key: &format!("event-{index}"),
            event_at: "2026-11-01T01:30:00-05:00",
            input_tokens: input as i64,
            output_tokens: output as i64,
            total_tokens: total as i64,
            ..Default::default()
        })?;
    }
    let reader = Reader::default();
    let cancel = Cancel::default();
    let summary = reader
        .summary(fixture.paths(), &day(), cutoff(), &cancel)
        .unwrap();
    let data = reader
        .insights(
            fixture.paths(),
            day(),
            cutoff(),
            TrendGranularity::Auto,
            summary.clone(),
            &cancel,
        )
        .unwrap();
    assert_eq!(data.bands.len(), 1);
    Ok((summary, data))
}

#[test]
fn opposite_record_gaps_cancel_in_a_period_but_stay_in_the_diagnostics() -> anyhow::Result<()> {
    // One record is missing 3 Tokens from its parts, the other has 3 too many.
    let (summary, data) = hour(&[(10, 0, 7), (4, 0, 7)])?;
    let reading = data.bands[0].reading.unwrap();
    assert_eq!(reading.total, 14);
    assert_eq!(reading.parts(Basis::Composition), [0, 0, 14]);
    assert_eq!(reading.excess(), 0);
    assert_eq!(data.peak(Basis::Composition), 14);
    assert_eq!((summary.unclassified, summary.excess), (3, 3));
    Ok(())
}

#[test]
fn parts_above_the_recorded_total_set_the_height_without_changing_the_total() -> anyhow::Result<()>
{
    let (_, data) = hour(&[(20, 15, 12)])?;
    let reading = data.bands[0].reading.unwrap();
    assert_eq!(reading.parts(Basis::Composition), [0, 15, 12]);
    assert_eq!((reading.total, reading.excess()), (20, 7));
    assert_eq!(data.peak(Basis::Composition), 27);
    assert_eq!(data.peak(Basis::InputOutput), 27);
    Ok(())
}

#[test]
fn excluding_the_cache_rescales_to_input_and_output() -> anyhow::Result<()> {
    let (_, data) = hour(&[(1_000, 30, 12)])?;
    let reading = data.bands[0].reading.unwrap();
    assert_eq!(reading.parts(Basis::Composition), [958, 30, 12]);
    assert_eq!(reading.parts(Basis::InputOutput), [0, 30, 12]);
    assert_eq!(data.peak(Basis::Composition), 1_000);
    assert_eq!(data.peak(Basis::InputOutput), 42);
    Ok(())
}
