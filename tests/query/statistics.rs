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
    let ranked = dashboard.ranked_sessions(&llmusage::query::TopSessionsQuery {
        sort: llmusage::query::TopSessionsSort::Cost,
        ..Default::default()
    })?;
    assert_eq!(
        (
            ranked[0].session_id.as_str(),
            ranked[0].cost_usd,
            ranked[0].priced_records
        ),
        ("codex:shared", 0.375, Some(2))
    );
    assert_eq!(
        (ranked[1].cost_usd, ranked[1].priced_records),
        (0.0, Some(0))
    );
    assert_eq!(ranked[0].output_tokens, 30);
    assert_eq!(
        dashboard.top_sessions(&Default::default())?[0].output_tokens,
        40
    );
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
    assert!(dist.periods.len() <= 120);
    assert_eq!(dist.periods[0].since, "2026-01-01");
    assert_eq!(dist.periods.last().unwrap().until, "2026-04-30");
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

#[test]
fn statistics_distribution_preserves_interleaved_group_sums_and_overflow() -> Result<()> {
    use llmusage::query::StatisticsMetric;

    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    let writer = store.open_connection()?;
    writer.execute_batch(
        "INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,created_at,pricing_status,cost_with_cache_usd) VALUES
         ('a','codex','M','2026-01-31T23:59:59.999999999Z','',9007199254740991,0,0,1,0,9007199254740993,'','static',1e18),
         ('b','pi','m','2026-01-01T00:00:00Z','',1,0,0,1,0,4,'','source_reported',1e18),
         ('c','omp','M','2026-01-01T00:00:00Z','',1,0,0,1,0,2,'','snapshot',-1e18),
         ('d','pi','m','2026-02-01T01:00:00+01:00','',8,0,0,0,0,8,'','static',0),
         ('e','pi','m','2026-01-02T00:00:00Z','',2,0,0,2,0,5,'','snapshot',0.25),
         ('f','codex','M','2026-02-01T00:30:00+01:00','',2,0,0,1,0,3,'','static',0.125),
         ('g','pi','m','2026-01-03T00:00:00Z','',3,0,0,3,0,6,'','static',-1e18),
         ('h','pi','m','2026-01-04T00:00:00Z','',4,0,0,4,0,7,'','unpriced',999)",
    )?;
    let db = Dashboard::open(&store)?;
    let filter = QueryFilter {
        timezone: llmusage::ReportTimezone::Utc,
        ..Default::default()
    };
    let dist = db.statistics_distribution(&filter, StatisticsMetric::Tokens)?;
    assert_eq!(dist.periods.len(), 2);
    let january = &dist.periods[0];
    assert_eq!(january.label, "2026-01");
    assert_eq!(january.input_tokens, 9_007_199_254_741_004);
    assert_eq!(january.output_tokens, 13);
    assert_eq!(january.metrics.total_tokens, 9_007_199_254_741_020);
    assert_eq!(january.metrics.event_count, 7);
    assert_eq!(january.metrics.priced_records, 6);
    assert_eq!(january.metrics.cost_usd, Some(0.25));
    assert_eq!(dist.periods[1].metrics.cost_usd, Some(0.0));
    // M 的 0.125 先在 codex 组内舍入；m 的 0.25 则由同组补偿求和保留。
    assert_eq!(dist.models[0].name.as_deref(), Some("M"));
    assert_eq!(dist.models[0].metrics.cost_usd, Some(0.0));
    assert_eq!(dist.models[1].name.as_deref(), Some("m"));
    assert_eq!(dist.models[1].metrics.cost_usd, Some(0.25));
    assert_eq!(dist.sources.len(), 3);
    assert_eq!(dist.sources[0].metrics.cost_usd, Some(1e18));

    writer.execute(
        "UPDATE usage_event SET total_tokens = ?1 WHERE event_key = 'a'",
        [i64::MAX],
    )?;
    assert!(matches!(
        db.statistics_distribution(&filter, StatisticsMetric::Tokens),
        Err(llmusage::LlmusageError::Db(rusqlite::Error::SqliteFailure(_, Some(message))))
            if message == "integer overflow"
    ));
    Ok(())
}

#[test]
fn both_occurrences_of_the_fall_back_hour_have_distinct_utc_bounds() -> Result<()> {
    use llmusage::query::{StatisticsMetric, StatisticsWindow};
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("
        INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
          cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
        VALUES ('early','codex','a','2026-11-01T05:20:00Z','',1,0,0,0,0,1,''),
               ('late','codex','a','2026-11-01T06:20:00Z','',2,0,0,0,0,2,'');")?;
    let window = StatisticsWindow::parse(Some("today"), Some("2026-11-01T17:00:00Z")).unwrap();
    let mut filter = QueryFilter {
        timezone: llmusage::ReportTimezone::Iana(chrono_tz::America::New_York),
        ..Default::default()
    };
    filter.apply_statistics_range("today", window.as_of().unwrap(), false);
    let dist = Dashboard::open(&store)?
        .with_statistics_window(window)
        .statistics_distribution(&filter, StatisticsMetric::Tokens)?;
    assert_eq!(dist.periods.len(), 2);
    let periods = serde_json::to_value(dist.periods)?;
    assert_eq!(periods[0]["start_at"], "2026-11-01T05:00:00Z");
    assert_eq!(periods[0]["end_at"], "2026-11-01T06:00:00Z");
    assert_eq!(periods[1]["label"], "2026-11-01T01:00:00-05:00");
    assert_eq!(periods[1]["unit"], "hour");
    Ok(())
}

#[test]
fn normal_date_and_rolling_selections_include_equivalent_offset_instants() -> Result<()> {
    use llmusage::query::{LogsQuery, StatisticsMetric, StatisticsWindow};
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,
        cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
        VALUES ('a','codex','gpt-5','s','2026-11-01T03:59:59.999999999Z','',1,0,0,0,0,1,''),
               ('b','codex','gpt-5','s','2026-11-01T04:15:00Z','',1,0,0,0,0,1,''),
               ('c','codex','gpt-5','s','2026-10-31T21:15:00-08:00','',130,0,0,0,0,130,''),
               ('d','codex','gpt-5','s','2026-11-01T01:15:00-05:00','',5,0,0,0,0,5,'');")?;
    for preset in ["today", "rolling24h", "custom"] {
        let window = StatisticsWindow::parse(Some(preset), Some("2026-11-01T12:00:00Z")).unwrap();
        let mut filter = QueryFilter {
            timezone: llmusage::ReportTimezone::Utc,
            model: Some("gpt-5".into()),
            ..Default::default()
        };
        if preset == "custom" {
            filter.since = Some("2026-11-01".parse()?);
            filter.until = filter.since;
        } else {
            filter.apply_statistics_range(preset, window.as_of().unwrap(), false);
        }
        let dashboard = Dashboard::open(&store)?.with_statistics_window(window);
        let summary = dashboard.statistics_summary(&filter)?;
        assert_eq!((summary.event_count, summary.total_tokens), (4, 137));
        let distribution = dashboard.statistics_distribution(&filter, StatisticsMetric::Tokens)?;
        assert_eq!(
            distribution
                .periods
                .iter()
                .map(|p| p.start_at.format("%H").to_string())
                .collect::<Vec<_>>(),
            ["03", "04", "05", "06"]
        );
        let logs = dashboard.logs(&LogsQuery {
            filter: filter.clone(),
            ..Default::default()
        })?;
        assert_eq!(
            logs.records
                .iter()
                .map(|r| r.event_key.as_str())
                .collect::<Vec<_>>(),
            ["d", "c", "b", "a"]
        );
    }
    Ok(())
}

#[test]
fn certified_native_reasoning_is_known_even_without_visible_output() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("
      INSERT OR REPLACE INTO meta(key,value) VALUES ('token_accounting_version.antigravity','3'),('token_accounting_version.remote.antigravity','2');
      INSERT INTO usage_event(event_key,host_id,source,model,event_at,hour_start,source_path_hash,
        input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
      VALUES ('native','local','antigravity','a','2026-01-01T00:00:00Z','','snapshot',0,0,0,0,30,30,''),
             ('hook','local','antigravity','b','2026-01-01T00:00:00Z','',NULL,0,0,0,10,10,10,''),
             ('legacy','remote','antigravity','c','2026-01-01T00:00:00Z','','old',0,0,0,5,5,5,'');")?;
    let summary = Dashboard::open(&store)?.statistics_summary(&QueryFilter::default())?;
    assert_eq!(summary.unclassified_tokens, 0);
    assert_eq!(summary.excess_tokens, 0);
    assert_eq!(
        serde_json::to_value(summary)?["separate_reasoning_tokens"],
        30
    );
    let ranked = Dashboard::open(&store)?.ranked_sessions(&Default::default())?;
    assert_eq!(ranked.iter().map(|row| row.output_tokens).sum::<i64>(), 45);
    Ok(())
}

#[test]
fn empty_dates_keep_the_latest_event_for_the_same_model() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("
        INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
        VALUES ('a','codex','A','2026-01-01T02:30:00Z','',0,0,0,0,0,0,''),
               ('fraction','codex','A','2026-01-01T02:30:00.900Z','',0,0,0,0,0,0,''),
               ('latest','codex','A','2026-01-01T03:30:00.900000001+01:00','',0,0,0,0,0,0,''),
               ('earlier','codex','A','2026-01-01T04:30:00+03:00','',0,0,0,0,0,0,''),
               ('b','codex','B','2026-02-01T02:30:00Z','',0,0,0,0,0,0,'');")?;
    let summary = Dashboard::open(&store)?.statistics_summary(&QueryFilter {
        model: Some("A".into()),
        since: Some("2026-04-01".parse()?),
        ..Default::default()
    })?;
    assert_eq!(summary.event_count, 0);
    assert_eq!(
        serde_json::to_value(summary)?["latest_matching_event_at"],
        "2026-01-01T03:30:00.900000001+01:00"
    );
    Ok(())
}

#[test]
fn half_hour_dst_change_has_disjoint_drill_bounds() -> Result<()> {
    use llmusage::query::{StatisticsMetric, StatisticsWindow};
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
        VALUES ('before','codex','a','2026-04-04T14:45:00Z','',1,0,0,0,0,1,''),
               ('after','codex','a','2026-04-04T15:15:00Z','',2,0,0,0,0,2,'');")?;
    let window = StatisticsWindow::parse(Some("today"), Some("2026-04-04T16:00:00Z")).unwrap();
    let mut filter = QueryFilter {
        timezone: llmusage::ReportTimezone::Iana(chrono_tz::Australia::Lord_Howe),
        ..Default::default()
    };
    filter.apply_statistics_range("today", window.as_of().unwrap(), false);
    let dashboard = Dashboard::open(&store)?.with_statistics_window(window);
    let dist = dashboard.statistics_distribution(&filter, StatisticsMetric::Tokens)?;
    assert_eq!(dist.periods.len(), 2);
    let [before, after] = dist.periods.as_slice() else {
        unreachable!()
    };
    assert_eq!(before.end_at.to_rfc3339(), "2026-04-04T15:00:00+00:00");
    assert_eq!(before.end_at, after.start_at);
    for (period, key) in [(before, "before"), (after, "after")] {
        let scope = llmusage::query::RecordScope::parse(
            Some(&period.start_at.to_rfc3339()),
            Some(&period.end_at.to_rfc3339()),
            None,
        )
        .unwrap();
        let log = dashboard.record_logs(&Default::default(), &scope)?;
        assert_eq!(log.records.len(), 1);
        assert_eq!(log.records[0].event_key, key);
        let subtotal = dashboard.record_summary(&filter, &scope)?;
        assert_eq!((subtotal.event_count, subtotal.session_count), (1, 1));
        assert_eq!(subtotal.total_tokens, if key == "before" { 1 } else { 2 });
        let other = QueryFilter {
            model: Some("missing".into()),
            ..filter.clone()
        };
        assert_eq!(dashboard.record_summary(&other, &scope)?.event_count, 0);
    }
    Ok(())
}

#[test]
fn recent_session_cursor_orders_nonzero_offsets_and_nanoseconds() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(tmp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
        VALUES ('a','codex','m','early','2026-10-31T09:00:00.000000001+02:00','',1,0,0,0,0,1,''),
               ('b','codex','m','late','2026-10-31T08:00:00.000000002+01:00','',1,0,0,0,0,1,'');")?;
    let dash = Dashboard::open(&store)?;
    let first = dash.recent_sessions(&Default::default(), &Default::default(), 1, None)?;
    let next = dash.recent_sessions(
        &Default::default(),
        &Default::default(),
        1,
        first.next_cursor.as_deref(),
    )?;
    assert_eq!(first.rows[0].session_id, "codex:late");
    assert_eq!(
        first.rows[0].last_event_at,
        "2026-10-31T07:00:00.000000002Z"
    );
    assert_eq!(next.rows[0].session_id, "codex:early");
    assert!(next.next_cursor.is_none());
    Ok(())
}

#[test]
fn session_analysis_counts_each_day_and_the_entire_scope_independently() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch(
        "
        INSERT INTO usage_event(event_key, source, model, event_at, hour_start, input_tokens,
            cache_creation_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens,
            total_tokens, session_id, project_hash, project_label, created_at) VALUES
        ('a','codex','A','2026-03-01T23:50:00Z','',5,0,0,0,0,5,char(9)||'shared'||char(12288),'p','Work',''),
        ('b','codex','B','2026-03-02T00:05:00Z','',0,0,2,0,0,2,'shared','p','Work',''),
        ('c','claude','','2026-03-02T08:00:00Z','',1,0,0,0,0,1,'shared','',NULL,'');",
    )?;
    let analysis = Dashboard::open(&store)?.session_analysis(&QueryFilter {
        timezone: llmusage::ReportTimezone::Utc,
        ..Default::default()
    })?;
    assert_eq!(
        (
            analysis.summary.session_count,
            analysis.summary.total_tokens
        ),
        (2, 8)
    );
    assert_eq!(
        analysis
            .days
            .iter()
            .map(|day| (day.session_count, day.event_count, day.total_tokens))
            .collect::<Vec<_>>(),
        [(1, 1, 5), (2, 2, 3)]
    );
    let dashboard = Dashboard::open(&store)?;
    let rank = dashboard.ranked_sessions(&Default::default())?;
    assert_eq!(
        (
            rank[0].session_id.as_str(),
            rank[0].active_minutes,
            rank[0].event_count
        ),
        ("codex:shared", 15, 2)
    );
    let scope = llmusage::query::RecordScope::parse(None, None, Some("codex:shared")).unwrap();
    assert_eq!(
        dashboard
            .record_logs(&Default::default(), &scope)?
            .records
            .iter()
            .map(|row| row.event_key.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
    for groups in [&analysis.projects, &analysis.models] {
        assert_eq!(
            groups.iter().map(|group| group.total_tokens).sum::<i64>(),
            8
        );
        assert_eq!(
            groups
                .iter()
                .find(|group| group.name.is_none() && !group.other)
                .unwrap()
                .total_tokens,
            1
        );
    }
    Ok(())
}

#[test]
fn recent_sessions_bounds_pages_and_applies_the_exact_record_scope() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    let writer = store.open_connection()?;
    writer.execute_batch("WITH RECURSIVE ids(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM ids WHERE n<104)
        INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,cache_creation_tokens,
            cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,session_id,created_at,pricing_status,cost_with_cache_usd)
        SELECT printf('e%03d',n),'codex','A','2026-11-01T12:00:00Z','',0,0,0,0,0,n,printf('s%03d',n),'',
            CASE WHEN n=101 THEN 'static' ELSE 'unpriced' END,1.25 FROM ids")?;
    let dashboard = Dashboard::open(&store)?;
    let filter = QueryFilter::default();
    let all = llmusage::query::RecordScope::default();
    let first = dashboard.recent_sessions(&filter, &all, 9999, None)?;
    assert_eq!(first.rows.len(), 100);
    let last = dashboard.recent_sessions(&filter, &all, 9999, first.next_cursor.as_deref())?;
    assert_eq!(last.rows.len(), 5);
    assert!(last.next_cursor.is_none());
    assert_eq!(last.rows[1].session_id, "codex:s101");
    assert_eq!(
        (last.rows[1].priced_records, last.rows[1].cost_usd),
        (1, 1.25)
    );
    assert_eq!(
        (last.rows[0].priced_records, last.rows[0].cost_usd),
        (0, 0.0)
    );
    let exact = llmusage::query::RecordScope::parse(None, None, Some("codex:s101")).unwrap();
    let one = dashboard.recent_sessions(&filter, &exact, 20, None)?;
    assert_eq!(one.rows.len(), 1);
    assert_eq!(one.rows[0].total_tokens, 101);
    writer.execute("DELETE FROM usage_event WHERE event_key='e000'", [])?;
    assert!(matches!(
        dashboard.recent_sessions(&filter, &all, 100, first.first_cursor.as_deref()),
        Err(llmusage::LlmusageError::StaleSessionCursor)
    ));
    Ok(())
}

#[test]
fn summary_and_session_drills_share_trim_and_fallback_identities() -> Result<()> {
    use llmusage::query::RecordScope;
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    let db = store.open_connection()?;
    let examples = [
        ("a", "codex", Some("A"), None, "codex:A"),
        ("b", "codex", Some("\u{3000}A\t"), None, "codex:A"),
        ("c", "codex", Some(" é "), None, "codex:é"),
        ("d", "codex", Some("\u{205f}\u{85}"), Some("p"), "codex:p"),
        ("local:codex:s:1", "codex", Some(""), None, "codex:codex:s"),
        ("local:claude:s:1", "claude", None, None, "claude:claude:s"),
        ("standalone", "pi", None, None, "standalone"),
        ("e", "pi", Some("A 中 B"), Some("ignored"), "pi:A 中 B"),
    ];
    for (key, source, id, path, _) in examples {
        db.execute("INSERT INTO usage_event(event_key,source,model,session_id,source_path_hash,event_at,hour_start,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
            VALUES(?1,?2,'m',?3,?4,'2026-12-04T23:59:59.999999999+00:00','',1,0,0,0,0,1,'')", rusqlite::params![key,source,id,path])?;
    }
    let dash = Dashboard::open(&store)?;
    let filter = QueryFilter {
        timezone: llmusage::ReportTimezone::Utc,
        ..Default::default()
    };
    let summary = dash.statistics_summary(&filter)?;
    assert_eq!((summary.session_count, summary.active_days), (7, 1));
    for (key, _, _, _, identity) in examples {
        let scope = RecordScope::parse(None, None, Some(identity)).unwrap();
        assert!(
            dash.record_logs(&Default::default(), &scope)?
                .records
                .iter()
                .any(|r| r.event_key == key),
            "{identity} should contain {key}"
        );
    }
    Ok(())
}

#[test]
fn record_series_match_top_five_and_priced_remainders_for_each_metric() -> Result<()> {
    use llmusage::query::{RecordScope, StatisticsMetric, StatisticsSplit};
    let tmp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(tmp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<7)
        INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at,pricing_status,cost_with_cache_usd)
        SELECT 'e'||i,'s'||i,'m'||i,'2026-04-01T00:00:00Z','',i,0,0,0,0,i,'',CASE WHEN i<7 THEN 'static' ELSE 'unpriced' END, CASE WHEN i<3 THEN 1 WHEN i=7 THEN 999 ELSE 0 END FROM n")?;
    let dash = Dashboard::open(&store)?;
    for metric in [
        StatisticsMetric::Tokens,
        StatisticsMetric::Records,
        StatisticsMetric::Cost,
    ] {
        for split in [
            None,
            Some(StatisticsSplit::Model),
            Some(StatisticsSplit::Source),
        ] {
            let scope = RecordScope::parse(
                Some("2026-04-01T00:00:00Z"),
                Some("2026-04-02T00:00:00Z"),
                None,
            )
            .unwrap();
            let d = dash.record_distribution(&Default::default(), metric, split, &scope)?;
            let p = &d.periods[0];
            assert_eq!(
                (p.input_tokens, p.metrics.priced_records, p.metrics.cost_usd),
                (28, 6, Some(2.0))
            );
            for (ranks, prefix) in [(&d.models, "m"), (&d.sources, "s")] {
                let expected = match metric {
                    StatisticsMetric::Tokens => [7, 6, 5, 4, 3],
                    _ => [1, 2, 3, 4, 5],
                };
                for (rank, n) in ranks.iter().zip(expected) {
                    assert_eq!(rank.name, Some(format!("{prefix}{n}")));
                    if n == 7 {
                        assert_eq!(rank.metrics.cost_usd, None);
                    }
                }
                assert_eq!(ranks.len(), 6);
                assert_eq!(ranks[5].name, None);
                assert_eq!(ranks[5].metrics.event_count, 2);
            }
            if let Some(split) = split {
                let ranks = match split {
                    StatisticsSplit::Model => d.models,
                    StatisticsSplit::Source => d.sources,
                };
                assert_eq!(d.series.len(), 6);
                for (i, point) in d.series.iter().enumerate() {
                    assert_eq!((point.period, point.rank), (0, i as u32));
                    assert_eq!(
                        serde_json::to_value(&point.metrics)?,
                        serde_json::to_value(&ranks[i].metrics)?
                    );
                }
            } else {
                assert!(d.series.is_empty());
            }
        }
    }
    Ok(())
}

fn seed_recent_sessions(writer: &rusqlite::Connection) -> Result<()> {
    writer.execute_batch(
        "INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,session_id,created_at) VALUES
            ('a','codex','A','2026-11-01T12:00:00Z','',0,0,0,0,0,1,'a',''),
            ('b','codex','A','2026-11-01T11:00:00Z','',0,0,0,0,0,2,'b','')",
    )?;
    Ok(())
}

#[test]
fn recent_sessions_reject_cursors_after_restoring_a_fork_at_the_same_revision() -> Result<()> {
    use llmusage::{LlmusageError, query::RecordScope};

    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().to_owned())?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let backup = temp.path().join("restored.db");
    {
        let writer = store.open_connection()?;
        seed_recent_sessions(&writer)?;
        writer.execute("VACUUM INTO ?1", [backup.to_str().unwrap()])?;
        writer.execute(
            "UPDATE usage_event SET total_tokens=3 WHERE event_key='b'",
            [],
        )?;
    }
    let page = |cursor: Option<&str>| {
        Dashboard::open(&store)?.recent_sessions(
            &QueryFilter::default(),
            &RecordScope::default(),
            1,
            cursor,
        )
    };
    let first = page(None)?;
    let next = first.next_cursor.as_deref().unwrap();
    assert_eq!(page(Some(next))?.rows[0].total_tokens, 3);

    // Both branches have one additional commit, hence identical v25 nonce and revision.
    std::fs::rename(&paths.db_path, temp.path().join("original.db"))?;
    std::fs::rename(backup, &paths.db_path)?;
    store.open_connection()?.execute(
        "UPDATE usage_event SET total_tokens=4 WHERE event_key='b'",
        [],
    )?;
    for old in [first.first_cursor.as_deref().unwrap(), next] {
        assert!(matches!(
            page(Some(old)),
            Err(LlmusageError::StaleSessionCursor)
        ));
    }
    let restarted = page(None)?;
    assert_eq!(
        page(restarted.next_cursor.as_deref())?.rows[0].total_tokens,
        4
    );
    Ok(())
}

// Sibling databases with the same SQLite schema cookie, v25 nonce and revision,
// but a different first session. Copy only after closing the last WAL handle.
fn session_forks(root: &std::path::Path) -> Result<(Store, Store)> {
    let original = Store::new(&AppPaths::with_root(root.join("original"))?)?;
    let restored = Store::new(&AppPaths::with_root(root.join("restored"))?)?;
    original.bootstrap()?;
    {
        let writer = original.open_connection()?;
        seed_recent_sessions(&writer)?;
    }
    std::fs::create_dir_all(&restored.paths.root_dir)?;
    std::fs::copy(&original.paths.db_path, &restored.paths.db_path)?;
    original.open_connection()?.execute(
        "UPDATE usage_event SET total_tokens=3 WHERE event_key='b'",
        [],
    )?;
    restored.open_connection()?.execute(
        "UPDATE usage_event SET event_at='2026-11-01T13:00:00Z' WHERE event_key='b'",
        [],
    )?;
    Ok((original, restored))
}

fn recent_page(
    db: &Dashboard,
    cursor: Option<&str>,
) -> llmusage::Result<llmusage::query::RecentSessionPage> {
    db.recent_sessions(&QueryFilter::default(), &Default::default(), 1, cursor)
}

fn assert_restored(db: &Dashboard, previous: &llmusage::query::RecentSessionPage) -> Result<()> {
    let restarted = recent_page(db, None)?;
    assert_eq!(restarted.rows[0].session_id, "codex:b");
    assert_eq!(
        recent_page(db, restarted.next_cursor.as_deref())?.rows[0].session_id,
        "codex:a"
    );
    for old in [&previous.first_cursor, &previous.next_cursor] {
        assert!(matches!(
            recent_page(db, Some(old.as_deref().unwrap())),
            Err(llmusage::LlmusageError::StaleSessionCursor)
        ));
    }
    Ok(())
}

#[test]
fn recent_sessions_reject_cursors_after_file_replacement_with_same_schema_cookie() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (original, restored) = session_forks(temp.path())?;
    let first = recent_page(&Dashboard::open(&original)?, None)?;
    assert_eq!(
        recent_page(&Dashboard::open(&original)?, first.next_cursor.as_deref())?.rows[0]
            .total_tokens,
        3
    );
    std::fs::rename(&original.paths.db_path, temp.path().join("original.db"))?;
    std::fs::rename(&restored.paths.db_path, &original.paths.db_path)?;
    assert_restored(&Dashboard::open(&original)?, &first)
}

#[test]
fn recent_sessions_reject_cursors_after_online_restore_into_the_same_file() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (original, restored) = session_forks(temp.path())?;
    let db = Dashboard::open(&original)?;
    let first = recent_page(&db, None)?;
    assert_eq!(first.rows[0].session_id, "codex:a");
    let mut writer = original.open_connection()?;
    writer.execute_batch(
        "INSERT INTO meta(key,value) VALUES ('unrelated','fixture'); PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    assert_eq!(
        recent_page(&Dashboard::open(&original)?, first.next_cursor.as_deref())?.rows[0]
            .total_tokens,
        3
    );
    writer.restore(
        "main",
        &restored.paths.db_path,
        None::<fn(rusqlite::backup::Progress)>,
    )?;
    assert_restored(&db, &first)?;
    drop(db);
    drop(writer);
    assert_restored(&Dashboard::open(&original)?, &first)
}

#[test]
fn recent_sessions_reject_cursors_across_a_redirected_directory() -> Result<()> {
    use llmusage::LlmusageError::StaleSessionCursor;

    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (original, _) = session_forks(root)?;
    let alias = root.join("active");
    let point_to = |name: &str| -> Result<()> {
        #[cfg(windows)]
        {
            use anyhow::Context;
            let cmd = std::path::PathBuf::from(
                std::env::var_os("SYSTEMROOT").context("missing Windows directory")?,
            )
            .join("System32")
            .join("cmd.exe");
            assert!(cmd.is_file(), "missing {}", cmd.display());
            let status = std::process::Command::new(&cmd)
                .current_dir(root)
                .args(["/d", "/c", "mklink", "/J", "active", name])
                .output()
                .with_context(|| {
                    format!("launching {} to create fixture junction", cmd.display())
                })?;
            anyhow::ensure!(
                status.status.success(),
                "fixture junction to {name} failed: {status:?}"
            );
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join(name), &alias)?;
        Ok(())
    };
    point_to("original")?;
    let mut paths = original.paths.clone();
    paths.db_path = alias.join(paths.db_path.file_name().unwrap());
    let store = Store::new(&paths)?;
    let old = Dashboard::open(&store)?;
    let bounded = Dashboard::open_with_busy_timeout(&store, std::time::Duration::from_millis(50))?;
    let first = recent_page(&old, None)?;
    assert_eq!(first.rows[0].session_id, "codex:a");
    std::fs::rename(&alias, root.join("previous"))?;
    point_to("restored")?;
    let new = Dashboard::open(&store)?;
    assert_restored(&new, &first)?;
    let second = recent_page(&new, None)?;
    for db in [&old, &bounded] {
        let forward = recent_page(db, second.next_cursor.as_deref());
        let reverse = recent_page(db, second.first_cursor.as_deref());
        let restart = recent_page(db, None);
        assert!(
            matches!(forward, Err(StaleSessionCursor))
                && matches!(reverse, Err(StaleSessionCursor))
                && matches!(restart, Err(StaleSessionCursor)),
            "redirected reader: {forward:?} {reverse:?} {restart:?}"
        );
    }
    Ok(())
}

#[test]
fn another_process_commits_session_changes_and_source_cursors_together() -> Result<()> {
    use anyhow::Context;
    use llmusage::{
        LlmusageError, SourceKind, TopSessionsQuery, TopSessionsSort, query::RecordScope,
        store::UsageRevisionObserver,
    };

    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().join("runtime"))?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let observer = UsageRevisionObserver::default();
    let db = Dashboard::open(&store)?;
    let page =
        |cursor| db.recent_sessions(&QueryFilter::default(), &RecordScope::default(), 1, cursor);
    let query = TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..Default::default()
    };
    let empty = page(None)?.first_cursor.unwrap();
    let before = observer.observe(&store)?;
    assert!(db.ranked_sessions(&query)?.is_empty());

    let source = temp.path().join("kimi");
    let file = source.join("sessions/workspace/example/agents/main/wire.jsonl");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(
        &file,
        r#"{"type":"usage.record","model":"kimi-code/k3","usageScope":"turn","usage":{"inputOther":10,"output":3},"time":1794700800000}
{"type":"usage.record","model":"kimi-code/k3","usageScope":"turn","usage":{"inputOther":20,"output":3},"time":1794701400000}
"#,
    )?;
    let mut cmd = crate::test_process::llmusage_command();
    cmd.env_clear().current_dir(temp.path());
    for key in ["SYSTEMROOT", "WINDIR", "COMSPEC", "PATH"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "TEMP",
        "TMP",
    ] {
        cmd.env(key, temp.path());
    }
    let binary = std::path::PathBuf::from(cmd.get_program());
    let status = cmd
        .env("LLMUSAGE_HOME", &paths.root_dir)
        .env("KIMI_CODE_HOME", &source)
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .args(["sync", "--source", "kimi_code"])
        .output()
        .with_context(|| format!("launching {} sync --source kimi_code", binary.display()))?;
    assert!(status.status.success(), "{status:?}");
    assert_ne!(before, observer.observe(&store)?);
    assert!(matches!(
        page(Some(&empty)),
        Err(LlmusageError::StaleSessionCursor)
    ));
    let files = store
        .cursors()
        .load_file_cursors(SourceKind::KimiCode, "local")?;
    assert_eq!(files.len(), 1);
    assert_eq!(
        files.values().next().unwrap().offset,
        file.metadata()?.len()
    );
    let rows = db.ranked_sessions(&query)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].event_count,
            rows[0].total_tokens,
            rows[0].active_minutes
        ),
        (2, 36, 10)
    );

    let current = page(None)?.first_cursor.unwrap();
    let writer = store.open_connection()?;
    writer.execute_batch("BEGIN; UPDATE usage_event SET total_tokens=1;")?;
    assert_eq!(page(Some(&current))?.rows[0].total_tokens, 36);
    writer.execute_batch("ROLLBACK")?;
    assert_eq!(page(Some(&current))?.rows[0].total_tokens, 36);
    writer.execute("UPDATE usage_event SET total_tokens=1", [])?;
    assert!(matches!(
        page(Some(&current)),
        Err(LlmusageError::StaleSessionCursor)
    ));
    assert_eq!(db.ranked_sessions(&query)?[0].total_tokens, 2);
    let latest = page(None)?.first_cursor.unwrap();
    writer.execute("DELETE FROM usage_event", [])?;
    assert!(matches!(
        page(Some(&latest)),
        Err(LlmusageError::StaleSessionCursor)
    ));
    assert!(db.ranked_sessions(&query)?.is_empty());
    Ok(())
}

#[test]
fn exact_source_and_model_summary_keeps_whole_events_and_sqlite_sum_order() -> Result<()> {
    use llmusage::models::SourceKind;

    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    let writer = store.open_connection()?;
    writer.execute_batch(
        "INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
          cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
          total_tokens,session_id,created_at,pricing_status,cost_with_cache_usd) VALUES
         ('z','codex','A','2026-01-02T00:20:00Z','',0,0,0,0,0,9007199254740993,'a','','snapshot',1e18),
         ('a','codex','A','2026-01-01T22:00:00-02:00','',0,0,0,0,0,1,'a','','static',0.125),
         ('c','codex','A','2026-01-02T00:00:00Z','',0,0,0,0,0,1,'b','','source_reported',-1e18),
         ('d','codex','A','2026-01-02T00:00:00Z','',0,0,0,0,0,1,'b','','unpriced',10),
         ('e','codex','a','2026-01-02T00:00:00Z','',0,0,0,0,0,1,'other','','static',9)",
    )?;
    let query = QueryFilter {
        source: Some(SourceKind::Codex),
        model: Some("A".into()),
        timezone: llmusage::query::ReportTimezone::Utc,
        ..Default::default()
    };
    let db = Dashboard::open(&store)?;
    let check = || -> Result<()> {
        let row = db.statistics_summary(&query)?;
        assert_eq!(row.total_tokens, 9_007_199_254_740_996);
        assert_eq!(
            (row.event_count, row.session_count, row.active_days),
            (4, 2, 1)
        );
        assert_eq!((row.priced_records, row.source_reported_records), (3, 1));
        assert_eq!(row.cost_usd, Some(0.125));
        Ok(())
    };
    check()?;
    let missing = QueryFilter {
        model: Some("missing".into()),
        ..query.clone()
    };
    let empty = db.statistics_summary(&missing)?;
    assert_eq!((empty.event_count, empty.cost_usd), (0, None));
    // A second source's accounting marker can be present before it has events.
    writer.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('token_accounting_version.antigravity','3')",
        [],
    )?;
    check()?;
    writer.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<257)
         INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,session_id,created_at)
         SELECT 'dense-'||i,'codex','dense','2026-01-02T00:20:00Z','',0,0,0,0,0,i,'dense','' FROM n"
    )?;
    let dense = db.statistics_summary(&QueryFilter {
        model: Some("dense".into()),
        ..query.clone()
    })?;
    assert_eq!((dense.event_count, dense.total_tokens), (257, 33_153));
    writer.execute(
        "UPDATE usage_event SET source_path_hash='p' WHERE event_key='c'",
        [],
    )?;
    check()?;
    writer.execute(
        "UPDATE usage_event SET source='claude', model='A' WHERE event_key='e'",
        [],
    )?;
    check()?;
    Ok(())
}

#[test]
fn distributions_without_a_granularity_keep_their_exact_serialized_form() -> Result<()> {
    use llmusage::query::{RecordScope, StatisticsMetric, StatisticsSplit, StatisticsWindow};
    let temp = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch("INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at,pricing_status,cost_with_cache_usd)
        VALUES ('a','codex','A','2026-11-01T05:20:00Z','',1,0,0,2,0,3,'','static',0.25),
               ('b','pi','B','2026-11-01T06:20:00Z','',4,0,0,0,0,4,'','unpriced',9);")?;
    let read = |range: &str, split| -> Result<String> {
        let window = StatisticsWindow::parse(Some(range), Some("2026-11-01T17:00:00Z")).unwrap();
        let mut filter = QueryFilter {
            timezone: llmusage::ReportTimezone::Iana(chrono_tz::America::New_York),
            ..Default::default()
        };
        filter.apply_statistics_range(range, window.as_of().unwrap(), false);
        let data = Dashboard::open(&store)?
            .with_statistics_window(window)
            .record_distribution(
                &filter,
                StatisticsMetric::Tokens,
                split,
                &RecordScope::default(),
            )?;
        Ok(serde_json::to_string(&data)?)
    };
    // Captured before the trend query gained an optional granularity.
    let ranks = concat!(
        r#""models":[{"name":"B","total_tokens":4,"event_count":1,"priced_records":0,"cost_usd":null},"#,
        r#"{"name":"A","total_tokens":3,"event_count":1,"priced_records":1,"cost_usd":0.25}],"#,
        r#""sources":[{"name":"pi","total_tokens":4,"event_count":1,"priced_records":0,"cost_usd":null},"#,
        r#"{"name":"codex","total_tokens":3,"event_count":1,"priced_records":1,"cost_usd":0.25}]}"#
    );
    let all = concat!(
        r#"{"periods":[{"label":"2026-11","unit":"month","start_at":"2026-11-01T04:00:00Z","#,
        r#""end_at":"2026-12-01T05:00:00Z","since":"2026-11-01","until":"2026-11-30","input_tokens":5,"#,
        r#""output_tokens":2,"total_tokens":7,"event_count":2,"priced_records":1,"cost_usd":0.25}],"#
    );
    let today = concat!(
        r#"{"series":[{"period":0,"rank":1,"total_tokens":3,"event_count":1,"priced_records":1,"cost_usd":0.25},"#,
        r#"{"period":1,"rank":0,"total_tokens":4,"event_count":1,"priced_records":0,"cost_usd":null}],"#,
        r#""periods":[{"label":"2026-11-01T01:00:00-04:00","unit":"hour","start_at":"2026-11-01T05:00:00Z","#,
        r#""end_at":"2026-11-01T06:00:00Z","since":"2026-11-01","until":"2026-11-01","input_tokens":1,"#,
        r#""output_tokens":2,"total_tokens":3,"event_count":1,"priced_records":1,"cost_usd":0.25},"#,
        r#"{"label":"2026-11-01T01:00:00-05:00","unit":"hour","start_at":"2026-11-01T06:00:00Z","#,
        r#""end_at":"2026-11-01T07:00:00Z","since":"2026-11-01","until":"2026-11-01","input_tokens":4,"#,
        r#""output_tokens":0,"total_tokens":4,"event_count":1,"priced_records":0,"cost_usd":null}],"#
    );
    assert_eq!(read("all", None)?, format!("{all}{ranks}"));
    assert_eq!(
        read("today", Some(StatisticsSplit::Model))?,
        format!("{today}{ranks}")
    );
    Ok(())
}
