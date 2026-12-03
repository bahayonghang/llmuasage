use anyhow::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use llmusage::{AppPaths, Dashboard, LogsQuery, QueryFilter, store::Store};
use tempfile::TempDir;

fn fixture() -> Result<(TempDir, Store)> {
    let temp = TempDir::new()?;
    let paths = AppPaths::with_root(temp.path().join(".llmusage"))?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let conn = store.open_connection()?;
    for (key, session, label, at) in [
        ("event-a", "session-a", "Alpha Work", "2026-05-01T00:00:00Z"),
        ("event-b", "session-b", "Beta Work", "2026-05-01T01:00:00Z"),
        ("event-c", "session-c", "Gamma Work", "2026-05-01T02:00:00Z"),
    ] {
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start, input_tokens,
                cache_creation_tokens, cache_read_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, path_hash, session_id,
                session_label, created_at, cost_with_cache_usd,
                cost_without_cache_usd, pricing_status
            ) VALUES (?1, 'codex', 'gpt-5', ?4, ?4, 1, 0, 0, 1, 0, 2,
                      ?1, ?2, ?3, ?4, 0.0, 0.0, 'static')
            "#,
            rusqlite::params![key, session, label, at],
        )?;
        conn.execute(
            "INSERT INTO usage_event_raw(event_key, raw_json, created_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![key, format!(r#"{{"event":"{key}"}}"#), at],
        )?;
    }
    Ok((temp, store))
}

#[test]
fn logs_support_session_and_single_event_detail() -> Result<()> {
    let (_temp, store) = fixture()?;
    let dashboard = Dashboard::open(&store)?;

    let exact = dashboard.logs(&LogsQuery {
        session: Some("SESSION-A".into()),
        ..Default::default()
    })?;
    assert_eq!(exact.records.len(), 1);
    assert_eq!(exact.records[0].event_key, "event-a");

    // This other session mentions the complete canonical key in its label.
    store.open_connection()?.execute(
        "UPDATE usage_event SET session_label = 'Beta Work references CODEX:SESSION-A' WHERE event_key = 'event-b'",
        [],
    )?;
    let canonical = dashboard.logs(&LogsQuery {
        session: Some("CODEX:SESSION-A".into()),
        ..Default::default()
    })?;
    assert_eq!(canonical.records.len(), 1);
    assert_eq!(canonical.records[0].event_key, "event-a");

    let label = dashboard.logs(&LogsQuery {
        session: Some("beta".into()),
        ..Default::default()
    })?;
    assert_eq!(label.records.len(), 1);
    assert_eq!(label.records[0].event_key, "event-b");

    store.open_connection()?.execute(
        "UPDATE usage_event SET session_id = 'SESSION-A' WHERE event_key = 'event-c'",
        [],
    )?;
    let selected = dashboard.logs(&LogsQuery {
        session: Some("codex:session-a".into()),
        ..Default::default()
    })?;
    assert_eq!(selected.records.len(), 1);
    assert_eq!(selected.records[0].event_key, "event-a");

    store.open_connection()?.execute_batch(
        "UPDATE usage_event SET session_id = NULL WHERE event_key = 'event-a';
         UPDATE usage_event SET session_label = 'Mentions event-a' WHERE event_key = 'event-b';",
    )?;
    let fallback_key = dashboard.logs(&LogsQuery {
        session: Some("event-a".into()),
        ..Default::default()
    })?;
    assert_eq!(fallback_key.records.len(), 1);
    assert_eq!(fallback_key.records[0].event_key, "event-a");

    store.open_connection()?.execute_batch(
        "UPDATE usage_event SET session_id = 'codex:raw-id' WHERE event_key = 'event-b';
         UPDATE usage_event SET session_label = 'codex:deploy notes' WHERE event_key = 'event-c';",
    )?;
    for (query, expected) in [("codex:raw-id", "event-b"), ("codex:deploy", "event-c")] {
        let page = dashboard.logs(&LogsQuery {
            session: Some(query.into()),
            ..Default::default()
        })?;
        assert_eq!(page.records.len(), 1, "{query}");
        assert_eq!(page.records[0].event_key, expected);
    }
    let detail = dashboard.logs(&LogsQuery {
        page_size: 500,
        cursor: Some("ignored-in-detail-mode".into()),
        include_total: true,
        event_key: Some("event-a".into()),
        ..Default::default()
    })?;
    assert_eq!(detail.records.len(), 1);
    assert_eq!(detail.total, None);
    assert_eq!(detail.next_cursor, None);
    assert_eq!(
        detail.records[0].raw_json.as_deref(),
        Some(r#"{"event":"event-a"}"#)
    );
    Ok(())
}

#[test]
fn logs_page_size_clamps_and_paginates_with_next_cursor() -> Result<()> {
    let (_temp, store) = fixture()?;
    let dashboard = Dashboard::open(&store)?;

    store.open_connection()?.execute("UPDATE usage_event SET pricing_status='future-provider', cost_with_cache_usd=123 WHERE event_key='event-c'", [])?;
    let default_page = dashboard.logs(&LogsQuery {
        page_size: 0,
        ..Default::default()
    })?;
    assert!(default_page.records.len() <= 50);
    assert_eq!(default_page.records.len(), 3);
    assert_eq!(default_page.records[0].pricing_status, "unpriced");

    let max_page = dashboard.logs(&LogsQuery {
        page_size: 1000,
        ..Default::default()
    })?;
    assert!(max_page.records.len() <= 500);
    assert_eq!(max_page.records.len(), 3);

    let first = dashboard.logs(&LogsQuery {
        page_size: 1,
        ..Default::default()
    })?;
    assert_eq!(first.records.len(), 1);
    assert_eq!(first.records[0].event_key, "event-c");
    let next_cursor = first
        .next_cursor
        .as_deref()
        .expect("page_size=1 must yield a next cursor");

    let second = dashboard.logs(&LogsQuery {
        page_size: 1,
        cursor: Some(next_cursor.to_string()),
        ..Default::default()
    })?;
    assert_eq!(second.records.len(), 1);
    assert_eq!(second.records[0].event_key, "event-b");
    Ok(())
}

#[test]
fn logs_reject_cursor_with_empty_event_key() -> Result<()> {
    let (_temp, store) = fixture()?;
    let dashboard = Dashboard::open(&store)?;
    let cursor = URL_SAFE_NO_PAD.encode(br#"{"event_at":"2026-05-01T00:00:00Z","event_key":""}"#);

    let error = dashboard
        .logs(&LogsQuery {
            cursor: Some(cursor),
            ..Default::default()
        })
        .expect_err("empty cursor fields must fail");
    assert!(error.to_string().contains("invalid logs cursor"), "{error}");
    Ok(())
}

#[test]
fn historical_timestamp_spellings_page_by_instant_then_event_key() -> Result<()> {
    let (_temp, store) = fixture()?;
    store.open_connection()?.execute_batch(
        "UPDATE usage_event SET event_at = CASE event_key
            WHEN 'event-a' THEN '2026-11-01T03:00:00.000000001-02:00'
            WHEN 'event-b' THEN '2026-11-01T07:00:00+02:00'
            ELSE '2026-11-01T05:00:00+00:00' END;",
    )?;
    let dashboard = Dashboard::open(&store)?;
    let mut query = LogsQuery {
        page_size: 2,
        ..Default::default()
    };
    let first = dashboard.logs(&query)?;
    assert_eq!(
        first
            .records
            .iter()
            .map(|row| row.event_key.as_str())
            .collect::<Vec<_>>(),
        ["event-a", "event-c"]
    );
    query.cursor = first.next_cursor;
    let last = dashboard.logs(&query)?;
    assert_eq!(last.records.len(), 1);
    assert_eq!(last.records[0].event_key, "event-b");
    assert!(last.next_cursor.is_none());
    Ok(())
}

#[test]
fn record_drill_keeps_only_the_exact_session_and_half_open_instants() -> Result<()> {
    use llmusage::query::{RecordScope, StatisticsMetric, StatisticsSplit};
    let (_temp, store) = fixture()?;
    let db = store.open_connection()?;
    db.execute_batch(
        "UPDATE usage_event SET event_at = CASE event_key
        WHEN 'event-a' THEN '2026-10-31T22:20:00.000000001-08:00'
        WHEN 'event-b' THEN '2026-11-01T06:20:00.100Z' ELSE '2026-11-01T06:20:00.010Z' END;
        UPDATE usage_event SET session_id = 'session-a' WHERE event_key='event-b';
        UPDATE usage_event SET session_label = 'codex:session-a' WHERE event_key='event-c';",
    )?;
    let scope = RecordScope::parse(
        Some("2026-11-01T06:20:00.000000001Z"),
        Some("2026-11-01T06:20:00.100Z"),
        Some("codex:session-a"),
    )
    .unwrap();
    let dashboard = Dashboard::open(&store)?;
    let filter = QueryFilter {
        since: Some("2026-11-01".parse()?),
        until: Some("2026-11-01".parse()?),
        timezone: llmusage::ReportTimezone::Utc,
        ..Default::default()
    };
    let page = dashboard.record_logs(
        &LogsQuery {
            filter: filter.clone(),
            ..Default::default()
        },
        &scope,
    )?;
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.records[0].event_key, "event-a");
    let distribution = dashboard.record_distribution(
        &filter,
        StatisticsMetric::Records,
        Some(StatisticsSplit::Model),
        &scope,
    )?;
    assert_eq!(distribution.series.len(), 1);
    assert_eq!(distribution.series[0].metrics.event_count, 1);
    assert_eq!(distribution.models[0].metrics.total_tokens, 2);
    Ok(())
}
