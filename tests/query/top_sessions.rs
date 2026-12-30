use anyhow::Result;
use chrono::NaiveDate;
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone, TopSessionsQuery, TopSessionsSort,
    models::SourceKind, store::Store,
};
use tempfile::TempDir;

fn fixture() -> Result<(TempDir, Store)> {
    let temp = TempDir::new()?;
    let paths = AppPaths::with_root(temp.path().join(".llmusage"))?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    Ok((temp, store))
}

fn seed(store: &Store) -> Result<()> {
    let conn = store.open_connection()?;
    for row in [
        (
            "a1",
            "codex",
            "gpt-a",
            "2026-05-01T00:00:00Z",
            "alpha",
            "Alpha",
            "p1",
            "Project 1",
            50,
            5,
            0.5,
        ),
        (
            "a2",
            "codex",
            "gpt-a",
            "2026-05-01T00:10:00Z",
            "alpha",
            "Alpha",
            "p1",
            "Project 1",
            50,
            5,
            0.5,
        ),
        (
            "b1",
            "claude",
            "gpt-b",
            "2026-05-01T00:00:00Z",
            "beta",
            "Beta",
            "p2",
            "Project 2",
            50,
            4,
            0.5,
        ),
        (
            "b2",
            "claude",
            "gpt-b",
            "2026-05-01T00:10:00Z",
            "beta",
            "Beta",
            "p2",
            "Project 2",
            50,
            4,
            0.5,
        ),
        (
            "c1",
            "codex",
            "gpt-a",
            "2026-05-01T01:00:00Z",
            "gamma",
            "Gamma",
            "p1",
            "Project 1",
            20,
            2,
            3.0,
        ),
        (
            "c2",
            "codex",
            "gpt-a",
            "2026-05-01T01:30:00Z",
            "gamma",
            "Gamma",
            "p1",
            "Project 1",
            20,
            2,
            3.0,
        ),
    ] {
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, path_hash, session_id, session_label,
                source_path_hash, created_at, cost_with_cache_usd,
                cost_without_cache_usd, pricing_status
            ) VALUES (?1, ?2, ?3, ?4, ?4, 0, 0, 0, ?10, 0, ?9,
                      ?7, ?8, ?1, ?5, ?6, NULL, ?4, ?11, ?11, 'static')
            "#,
            rusqlite::params![
                row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9, row.10
            ],
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_edge_event(
    store: &Store,
    event_key: &str,
    source: &str,
    model: &str,
    event_at: &str,
    session_id: Option<&str>,
    source_path_hash: Option<&str>,
    session_label: Option<&str>,
    project_hash: Option<&str>,
    project_label: Option<&str>,
    host_id: &str,
    total_tokens: i64,
    output_tokens: i64,
    reasoning_output_tokens: i64,
    cost_usd: f64,
) -> Result<()> {
    store.open_connection()?.execute(
        r#"
        INSERT INTO usage_event(
            event_key, source, model, event_at, hour_start,
            input_tokens, cache_creation_tokens, cache_read_tokens,
            output_tokens, reasoning_output_tokens, total_tokens,
            project_hash, project_label, path_hash, session_id, session_label,
            source_path_hash, host_id, created_at, cost_with_cache_usd,
            cost_without_cache_usd, pricing_status
        ) VALUES (?1, ?2, ?3, ?4, ?4, 0, 0, 0, ?12, ?13, ?11,
                  ?8, ?9, ?1, ?5, ?7, ?6, ?10, ?4, ?14, ?14, 'static')
        "#,
        rusqlite::params![
            event_key,
            source,
            model,
            event_at,
            session_id,
            source_path_hash,
            session_label,
            project_hash,
            project_label,
            host_id,
            total_tokens,
            output_tokens,
            reasoning_output_tokens,
            cost_usd,
        ],
    )?;
    Ok(())
}

#[test]
fn top_sessions_is_empty_for_an_empty_store() -> Result<()> {
    let (_temp, store) = fixture()?;
    assert!(
        Dashboard::open(&store)?
            .top_sessions(&Default::default())?
            .is_empty()
    );
    Ok(())
}

#[test]
fn top_sessions_filters_and_sorts_stably() -> Result<()> {
    let (_temp, store) = fixture()?;
    seed(&store)?;
    let dashboard = Dashboard::open(&store)?;

    let tokens = dashboard.top_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Tokens,
        limit: 10,
        ..Default::default()
    })?;
    assert_eq!(
        tokens
            .iter()
            .map(|r| r.session_id.as_str())
            .collect::<Vec<_>>(),
        ["claude:beta", "codex:alpha", "codex:gamma"]
    );

    let duration = dashboard.top_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        limit: 10,
        ..Default::default()
    })?;
    assert_eq!(duration[0].session_id, "codex:gamma");
    assert_eq!(duration[0].active_minutes, 30);
    assert_eq!(duration[0].first_event_at, "2026-05-01T01:00:00Z");
    assert_eq!(duration[0].last_event_at, "2026-05-01T01:30:00Z");
    assert_eq!(duration[1].session_id, "claude:beta");
    assert_eq!(duration[2].session_id, "codex:alpha");
    assert_eq!(duration[1].active_minutes, duration[2].active_minutes);

    let cost = dashboard.top_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Cost,
        limit: 10,
        ..Default::default()
    })?;
    assert_eq!(cost[0].session_id, "codex:gamma");
    assert_eq!(cost[1].session_id, "claude:beta");
    assert_eq!(cost[2].session_id, "codex:alpha");
    assert_eq!(cost[1].cost_usd, cost[2].cost_usd);

    let filtered = dashboard.top_sessions(&TopSessionsQuery {
        filter: QueryFilter {
            source: Some(SourceKind::Codex),
            model: Some("gpt-a".into()),
            project_hash: Some("p1".into()),
            ..Default::default()
        },
        limit: 1,
        ..Default::default()
    })?;
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].session_id, "codex:alpha");
    assert_eq!(filtered[0].first_event_at, "2026-05-01T00:00:00Z");
    assert_eq!(filtered[0].last_event_at, "2026-05-01T00:10:00Z");

    let clamped = dashboard.top_sessions(&TopSessionsQuery {
        limit: 500,
        ..Default::default()
    })?;
    assert_eq!(clamped.len(), 3);
    Ok(())
}

#[test]
fn duration_sort_does_not_drop_active_sessions_outside_a_span_prefilter() -> Result<()> {
    let (_temp, store) = fixture()?;
    let conn = store.open_connection()?;
    for (key, session, at) in [
        ("idle-a-1", "idle-a", "2026-05-01T00:00:00Z"),
        ("idle-a-2", "idle-a", "2026-05-01T03:00:00Z"),
        ("idle-b-1", "idle-b", "2026-05-01T00:00:00Z"),
        ("idle-b-2", "idle-b", "2026-05-01T02:00:00Z"),
        ("idle-c-1", "idle-c", "2026-05-01T00:00:00Z"),
        ("idle-c-2", "idle-c", "2026-05-01T01:00:00Z"),
        ("active-1", "active", "2026-05-01T00:00:00Z"),
        ("active-2", "active", "2026-05-01T00:30:00Z"),
    ] {
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start, input_tokens,
                cache_creation_tokens, cache_read_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, path_hash, session_id,
                created_at, cost_with_cache_usd, cost_without_cache_usd, pricing_status
            ) VALUES (?1, 'codex', 'gpt-5', ?3, ?3, 1, 0, 0, 1, 0, 2,
                      ?1, ?2, ?3, 0.0, 0.0, 'static')
            "#,
            rusqlite::params![key, session, at],
        )?;
    }

    let rows = Dashboard::open(&store)?.top_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        limit: 1,
        ..Default::default()
    })?;
    assert_eq!(rows[0].session_id, "codex:active");
    assert_eq!(rows[0].active_minutes, 30);
    Ok(())
}

#[test]
fn ranked_duration_orders_exact_instants_and_preserves_scoped_metrics() -> Result<()> {
    use llmusage::query::StatisticsWindow;

    let (_temp, store) = fixture()?;
    let conn = store.open_connection()?;
    // Deliberately neither insertion nor text order. The first two and last two
    // instants of alpha have distinct spellings for the same UTC timestamp.
    for (id, at, status, cost) in [
        ("alpha", "2026-05-01T01:03:00Z", "unpriced", 99.0),
        ("beta", "2026-05-01T00:10:00Z", "static", 0.0),
        (
            "alpha",
            "2026-05-01T02:00:00.000000002+02:00",
            "static",
            0.0,
        ),
        ("beta", "2026-05-01T00:40:00Z", "static", 0.0),
        ("alpha", "2026-05-01T00:00:00.000000002Z", "snapshot", 0.25),
        ("alpha", "2026-05-01T00:01:00.000000001Z", "unpriced", 99.0),
        ("alpha", "2026-05-01T00:32:00Z", "source_reported", 0.5),
        ("beta", "2026-05-01T00:41:00Z", "static", 0.0),
        (
            "alpha",
            "2026-04-30T21:04:00.000000001-04:00",
            "static",
            0.0,
        ),
        (
            "\talpha\u{3000}",
            "2026-05-01T01:04:00.000000001Z",
            "static",
            0.0,
        ),
        ("alpha", "2026-05-01T00:00:00.000000001Z", "static", 99.0),
        ("alpha", "2026-05-02T00:00:00.000000002Z", "static", 99.0),
    ] {
        conn.execute(
            "INSERT INTO usage_event(event_key, source, model, session_id, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, created_at, pricing_status, cost_with_cache_usd)
             VALUES (?1, 'codex', 'm', ?2, ?1, ?1, 1, 0, 0, 2, 1, 3, ?1, ?3, ?4)",
            rusqlite::params![at, id, status, cost],
        )?;
    }

    let window =
        StatisticsWindow::parse(Some("rolling24h"), Some("2026-05-02T00:00:00.000000002Z"))
            .unwrap();
    let dashboard = Dashboard::open(&store)?.with_statistics_window(window);
    let query = TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        limit: 1,
        ..Default::default()
    };
    let rows = dashboard.ranked_sessions(&query)?;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    // Whole-minute gaps: 0, 0 (one ns short), 30, 31 (idle), 1, 0.
    // Both sessions have 31 active minutes; canonical id breaks the tie.
    assert_eq!(row.session_id, "codex:alpha");
    assert_eq!((row.active_minutes, row.span_minutes), (31, 63));
    assert_eq!(row.first_event_at, "2026-05-01T00:00:00.000000002Z");
    assert_eq!(row.last_event_at, "2026-05-01T01:04:00.000000001Z");
    assert_eq!(
        (row.event_count, row.total_tokens, row.output_tokens),
        (7, 21, 14)
    );
    assert_eq!((row.priced_records, row.cost_usd), (Some(5), 0.75));

    // Removing the middle event joins the 30- and 31-minute gaps into one idle gap.
    conn.execute(
        "DELETE FROM usage_event WHERE event_at='2026-05-01T00:32:00Z'",
        [],
    )?;
    let updated = dashboard.ranked_sessions(&query)?;
    assert_eq!(updated[0].session_id, "codex:beta");
    assert_eq!(updated[0].active_minutes, 31);
    Ok(())
}

#[test]
fn top_sessions_keeps_complete_serialized_row_and_identity_fallbacks() -> Result<()> {
    let (_temp, store) = fixture()?;
    for event in [
        (
            "explicit-2",
            "codex",
            "gpt-a",
            "2026-05-02T00:30:00Z",
            Some("  explicit  "),
            Some("ignored-path"),
            Some("Zulu"),
            Some("project-a"),
            Some("Project Z"),
            "host-a",
            7,
            2,
            3,
            1.0,
        ),
        (
            "explicit-1",
            "codex",
            "gpt-a",
            "2026-05-02T00:00:00Z",
            Some("explicit"),
            None,
            Some("Alpha"),
            Some("project-a"),
            Some("Project A"),
            "host-a",
            5,
            1,
            1,
            1.0e16,
        ),
        (
            "explicit-3",
            "codex",
            "gpt-a",
            "2026-05-02T01:31:00Z",
            Some("explicit"),
            None,
            None,
            Some("project-a"),
            None,
            "host-a",
            9,
            4,
            0,
            -1.0e16,
        ),
        (
            "path-event",
            "claude",
            "gpt-b",
            "2026-05-03T00:00:00Z",
            Some("  "),
            Some("path-fallback"),
            Some("Path label"),
            None,
            None,
            "host-b",
            2,
            1,
            0,
            0.0,
        ),
        (
            "codex:thread-x:turn-y:event-1",
            "codex",
            "gpt-c",
            "2026-05-04T00:00:00Z",
            None,
            None,
            None,
            None,
            None,
            "host-c",
            3,
            1,
            0,
            0.0,
        ),
        (
            "opencode:event:fallback",
            "opencode",
            "gpt-d",
            "2026-05-05T00:00:00Z",
            None,
            None,
            None,
            None,
            None,
            "host-d",
            4,
            1,
            0,
            0.0,
        ),
    ] {
        insert_edge_event(
            &store, event.0, event.1, event.2, event.3, event.4, event.5, event.6, event.7,
            event.8, event.9, event.10, event.11, event.12, event.13,
        )?;
    }

    let dashboard = Dashboard::open(&store)?;
    let filter = QueryFilter {
        source: Some(SourceKind::Codex),
        model: Some("gpt-a".to_string()),
        project_hash: Some("project-a".to_string()),
        host_id: Some("host-a".to_string()),
        since: Some(NaiveDate::from_ymd_opt(2026, 5, 2).unwrap()),
        until: Some(NaiveDate::from_ymd_opt(2026, 5, 2).unwrap()),
        timezone: ReportTimezone::Utc,
    };
    for sort in [
        TopSessionsSort::Tokens,
        TopSessionsSort::Duration,
        TopSessionsSort::Cost,
    ] {
        let rows = dashboard.top_sessions(&TopSessionsQuery {
            filter: filter.clone(),
            sort,
            limit: 50,
        })?;
        assert_eq!(
            serde_json::to_string(&rows)?,
            concat!(
                "[{\"session_id\":\"codex:explicit\",\"session_label\":\"Alpha\",",
                "\"project_label\":\"Project A\",\"source\":\"codex\",",
                "\"first_event_at\":\"2026-05-02T00:00:00Z\",",
                "\"last_event_at\":\"2026-05-02T01:31:00Z\",",
                "\"total_tokens\":21,\"output_tokens\":11,\"cost_usd\":1.0,",
                "\"span_minutes\":91,\"active_minutes\":30,\"event_count\":3}]"
            ),
            "complete serialized row changed for sort={sort:?}"
        );
    }

    let ids = dashboard
        .top_sessions(&TopSessionsQuery {
            limit: 50,
            ..TopSessionsQuery::default()
        })?
        .into_iter()
        .map(|row| row.session_id)
        .collect::<Vec<_>>();
    assert!(ids.contains(&"claude:path-fallback".to_string()));
    assert!(ids.contains(&"codex:thread-x:turn-y".to_string()));
    assert!(ids.contains(&"opencode:event:fallback".to_string()));
    Ok(())
}

#[test]
fn ranked_duration_keeps_exact_totals_cost_coverage_and_order_after_writes() -> Result<()> {
    let (_temp, store) = fixture()?;
    let writer = store.open_connection()?;
    writer.execute_batch(
        "INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,
         input_tokens,cache_creation_tokens,cache_read_tokens,output_tokens,
         reasoning_output_tokens,total_tokens,created_at,session_label,project_label,
         pricing_status,cost_with_cache_usd) VALUES
         ('b','codex','m','beta','2026-01-01T00:00:00Z','',0,0,0,1,1,1,'','','','unpriced',7),
         ('c','codex','m','beta','2026-01-01T00:20:00Z','',0,0,0,1,1,1,'','','','unpriced',7),
         ('a1','codex','m','alpha','2026-01-01T00:20:00Z','',0,0,0,2,1,2,'','Z','','source_reported',-1e18),
         ('a2','codex','m','alpha','2026-01-01T00:00:00Z','',0,0,0,3,2,9007199254740993,'','','Z','static',1e18),
         ('a3','codex','m','alpha','2026-01-01T01:10:00+01:00','',0,0,0,5,3,5,'','A','A','snapshot',0.125),
         ('a4','codex','m','alpha','2026-01-01T00:10:00Z','',0,0,0,7,3,7,'','','','source_reported',0)",
    )?;
    let db = Dashboard::open(&store)?;
    let query = TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        limit: 1,
        ..Default::default()
    };
    let rows = db.ranked_sessions(&query)?;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.session_id, "codex:alpha");
    assert_eq!(row.session_label.as_deref(), Some("A"));
    assert_eq!(row.project_label.as_deref(), Some("A"));
    assert_eq!(
        (row.total_tokens, row.output_tokens),
        (9_007_199_254_741_007, 17)
    );
    assert_eq!((row.active_minutes, row.span_minutes), (20, 20));
    assert_eq!((row.priced_records, row.cost_usd), (Some(4), 0.125));

    writer.execute(
        "UPDATE usage_event SET event_at='2026-01-01T00:21:00Z' WHERE event_key='c'",
        [],
    )?;
    let rows = db.ranked_sessions(&query)?;
    assert_eq!(rows[0].session_id, "codex:beta");
    assert_eq!((rows[0].priced_records, rows[0].cost_usd), (Some(0), 0.0));

    // The scan still validates a session falling outside the returned top row.
    writer.execute(
        "UPDATE usage_event SET total_tokens=9223372036854775807 WHERE event_key='a2'",
        [],
    )?;
    assert!(matches!(
        db.ranked_sessions(&query),
        Err(llmusage::LlmusageError::Db(_))
    ));
    Ok(())
}

#[test]
fn ranked_duration_preserves_cost_for_same_instant_aliases() -> Result<()> {
    let (_temp, store) = fixture()?;
    let z = "2026-01-01T00:00:00.123456789Z";
    let zero = "2026-01-01T00:00:00.123456789+00:00";
    let east = "2026-01-01T01:00:00.123456789+01:00";
    let a = 2_f64.powi(120);
    let b = 2_f64.powi(60);
    // 同刻按 v24 身份、时间原文和标签累计 a, b, 1, -b, -a, 0.125。
    // 直接按插入顺序累计会让补偿项先抵消 b，再加 1，费用变成 1.125。
    for (key, id, time, label, cost) in [
        ("6", "\torder-sum", z, "z", a),
        ("5", "order-sum", zero, "z", b),
        ("4", "order-sum", z, "b", -b),
        ("3", " order-sum ", z, "a", 1.0),
        ("2", "order-sum\u{3000}", z, "a", -a),
        ("1", "\u{3000}order-sum", east, "a", 0.125),
    ] {
        insert_edge_event(
            &store,
            key,
            "codex",
            "m",
            time,
            Some(id),
            None,
            Some(label),
            Some("p"),
            None,
            "local",
            1,
            1,
            0,
            cost,
        )?;
    }

    let rows = Dashboard::open(&store)?.ranked_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..Default::default()
    })?;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.session_id, "codex:order-sum");
    assert_eq!((row.event_count, row.priced_records), (6, Some(6)));
    assert_eq!(row.session_label.as_deref(), Some("a"));
    assert_eq!(row.first_event_at, zero);
    assert_eq!(row.last_event_at, east);
    assert_eq!(row.cost_usd, 0.125);
    Ok(())
}

#[test]
fn ranked_duration_keeps_non_epoch_instants_as_adjacency_breaks() -> Result<()> {
    let (_temp, store) = fixture()?;
    for time in [
        "2016-12-31T23:50:00Z",
        "2016-12-31T23:59:60Z",
        "2017-01-01T00:10:00Z",
    ] {
        insert_edge_event(
            &store,
            time,
            "codex",
            "m",
            time,
            Some("clock"),
            None,
            None,
            None,
            None,
            "local",
            1,
            0,
            0,
            0.0,
        )?;
    }
    let rows = Dashboard::open(&store)?.ranked_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..Default::default()
    })?;
    // SQLite unixepoch cannot represent second 60. Both adjacent gaps are absent.
    assert_eq!((rows[0].active_minutes, rows[0].span_minutes), (0, 20));
    assert_eq!(rows[0].event_count, 3);
    Ok(())
}

#[test]
fn duration_matches_session_report_and_terminal_projection() -> Result<()> {
    use llmusage::{query::reports::load_session_report, tui::report_table::render_session_table};

    let (_temp, store) = fixture()?;
    seed(&store)?;
    let ranked = Dashboard::open(&store)?.ranked_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..Default::default()
    })?;
    let report = load_session_report(&store.open_connection()?, &Default::default(), None)?;
    assert_eq!(ranked.len(), 3);
    assert_eq!(report.sessions.len(), 3);
    let text = render_session_table(&report.sessions, Some(&report.totals), false);
    for row in ranked {
        let session = report
            .sessions
            .iter()
            .find(|s| s.session_id == row.session_id)
            .unwrap();
        assert_eq!(row.active_minutes, session.active_minutes);
        assert_eq!(row.span_minutes, session.span_minutes);
        assert_eq!(row.total_tokens, session.totals.total_tokens);
    }
    // Session labels may be shortened at the current terminal width. Numeric
    // cells stay intact, with active/span omitted in the compact projection.
    assert_eq!(text.matches("$1.00").count(), 2, "{text}");
    assert!(text.contains("$6.00"), "{text}");
    if text.contains("Active/Span") {
        assert_eq!(text.matches("10m/10m").count(), 2, "{text}");
        assert!(text.contains("30m/30m"), "{text}");
    }
    Ok(())
}

#[test]
fn ranked_duration_keeps_sqlite_time_boundaries_and_binary_label_order() -> Result<()> {
    let (_temp, store) = fixture()?;
    let long = "长标签".repeat(100);
    let early = format!("{long}A");
    let late = format!("{long}Ω");
    for (id, time, label) in [
        ("clock\u{3000}", "2026-01-01T00:00:00Z", &late),
        ("\u{2003}clock", "2026-01-01T01:00:00+01:00", &early),
        ("clock", "2026-01-01T00:10:00Z", &late),
        ("clock", "2025-12-31T19:10:00-05:00", &early),
        ("midnight", "2026-01-01T23:55:00Z", &early),
        ("midnight", "2026-01-01T24:00:00Z", &late),
        ("midnight", "2026-01-02T00:05:00Z", &early),
        ("short", "短Z", &early),
    ] {
        insert_edge_event(
            &store,
            time,
            "codex",
            "m",
            time,
            Some(id),
            None,
            Some(label),
            None,
            Some(label),
            "local",
            1,
            0,
            0,
            0.0,
        )?;
    }
    let query = TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..Default::default()
    };
    let dashboard = Dashboard::open(&store)?;
    let rows = dashboard.ranked_sessions(&query)?;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].session_id, "codex:clock");
    assert_eq!(rows[0].event_count, 4);
    assert_eq!(rows[0].first_event_at, "2026-01-01T00:00:00Z");
    assert_eq!(rows[0].last_event_at, "2026-01-01T00:10:00Z");
    assert_eq!(rows[0].session_label.as_ref(), Some(&early));
    assert_eq!(rows[0].project_label.as_ref(), Some(&early));
    // SQLite accepts 24:00:00. The interval on either side still contributes.
    assert_eq!(rows[1].active_minutes, 10);
    // The old substr(MIN(instant || event_at), 31) may be empty, but not NULL.
    assert_eq!(rows[2].first_event_at, "");
    assert_eq!(rows[2].last_event_at, "");
    store.open_connection()?.execute(
        "UPDATE usage_event SET event_at='invalid' WHERE session_id='short'",
        [],
    )?;
    assert!(matches!(
        dashboard.ranked_sessions(&query),
        Err(llmusage::LlmusageError::Db(_))
    ));
    Ok(())
}

#[test]
fn ranked_duration_rechecks_unicode_identity_on_every_snapshot() -> Result<()> {
    let (_temp, store) = fixture()?;
    let writer = store.open_connection()?;
    writer.execute_batch(
        "INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,
         input_tokens,cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
         total_tokens,created_at,source_path_hash,pricing_status,cost_with_cache_usd) VALUES
         ('a','codex','m',' clock ','2026-01-01T00:00:00Z','',0,0,0,0,0,1,'',NULL,'static',1e18),
         ('b','codex','m','clock','2025-12-31T19:20:00-05:00','',0,0,0,0,0,2,'',NULL,'snapshot',-1e18),
         ('c','codex','m','   ','2026-01-01T00:10:00Z','',0,0,0,0,0,3,'','clock','source_reported',0.125),
         ('d','codex','m','other','2026-01-01T00:40:00Z','',0,0,0,0,0,4,'',NULL,'static',0)",
    )?;
    let db = Dashboard::open(&store)?;
    let ranked = || {
        db.ranked_sessions(&TopSessionsQuery {
            sort: TopSessionsSort::Duration,
            ..Default::default()
        })
    };
    let before = ranked()?;
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].session_id, "codex:clock");
    assert_eq!(before[0].active_minutes, 20);
    assert_eq!((before[0].total_tokens, before[0].cost_usd), (6, 0.125));
    // The same dashboard must reconsider compatibility after external writes.
    // A tab and full-width spaces change the v24 key, including a fallback.
    writer.execute(
        "UPDATE usage_event SET session_id=?1 WHERE event_key='c'",
        ["\u{3000}"],
    )?;
    writer.execute(
        "UPDATE usage_event SET session_id=?1 WHERE event_key='d'",
        ["\tclock\u{3000}"],
    )?;
    let merged = ranked()?;
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].session_id, "codex:clock");
    assert_eq!(merged[0].event_count, 4);
    assert_eq!((merged[0].total_tokens, merged[0].active_minutes), (10, 40));
    writer.execute_batch(
        "UPDATE usage_event SET session_id=NULL WHERE event_key='c';
         UPDATE usage_event SET session_id='other' WHERE event_key='d'",
    )?;
    assert_eq!(
        serde_json::to_string(&ranked()?)?,
        serde_json::to_string(&before)?
    );
    Ok(())
}
