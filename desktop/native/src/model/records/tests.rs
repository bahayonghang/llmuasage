use super::*;

#[path = "matrix.rs"]
mod matrix;

// The event identities, times, ties and accounting cases in spec-69-accounting.py.
// Insert oldest/newest out of order; expected order below is not a sort of the input.
fn edge() -> anyhow::Result<(tempfile::TempDir, AppPaths)> {
    let home = tempfile::tempdir()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
    let store = llmusage::Store::new(&paths)?;
    store.bootstrap()?;
    let mut db = store.open_connection()?;
    let tx = db.transaction()?;
    tx.execute_batch(
        "INSERT INTO usage_event(event_key, source, model, session_id, event_at,
         input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
         reasoning_output_tokens, total_tokens, pricing_status, cost_with_cache_usd,
         hour_start, created_at, host_id, project_hash, source_path_hash) VALUES
         ('codex:exact','codex','gpt-5',' shared ','2026-11-01T05:15:00Z',60,40,0,30,10,130,'static',0.125,'','','local','north',NULL),
         ('codex:second-hour','codex','gpt-5','shared','2026-11-01T06:15:00Z',0,0,3,0,0,5,'unpriced',0,'','','local','north',NULL),
         ('claude:same-id','claude','sonnet','shared','2026-11-01T06:15:00Z',0,0,0,0,0,0,'snapshot',0,'','','lab','south',NULL),
         ('omp:with-path','omp','=synthetic,\"routed\"','  ','2026-11-01T06:45:00Z',1,2,3,4,0,9,'source_reported',0.25,'','','local','','stable-path');",
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO usage_event(event_key, source, model, session_id, event_at, hour_start,
             input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
             reasoning_output_tokens, total_tokens, created_at, project_hash, host_id)
             VALUES (?1,?2,?3,?4,?5,'',?6,0,0,0,0,?6,'','north','local')",
        )?;
        for source in ["codex", "claude"] {
            for part in [1, 2] {
                insert.execute((
                    format!("{source}:archive:run:{part}"),
                    source,
                    "legacy",
                    None::<&str>,
                    format!("2026-11-01T07:0{part}:00Z"),
                    1,
                ))?;
            }
        }
        insert.execute((
            "single-event-fallback",
            "opencode",
            format!("long-{}", "model-name-".repeat(12)),
            None::<&str>,
            "2026-11-01T08:00:00Z",
            1,
        ))?;
        for (i, at) in ["01T03:55:00", "01T04:05:00", "02T04:59:59", "02T05:00:00"]
            .into_iter()
            .enumerate()
        {
            insert.execute((
                format!("codex:cross:{i}"),
                "codex",
                "gpt-5",
                "cross",
                format!("2026-11-{at}Z"),
                1,
            ))?;
        }
        for i in 0..55 {
            for j in 0..if i == 0 { 25 } else { 1 } {
                insert.execute((
                    format!("codex:tied:{i:02}:{j:02}"),
                    "codex",
                    "ties",
                    format!("tied-{i:02}"),
                    "2026-11-01T10:10:00Z",
                    55 - i,
                ))?;
            }
        }
        for (i, at) in ["01T06:07:12", "01T06:07:13", "02T06:07:12", "02T06:07:13"]
            .into_iter()
            .enumerate()
        {
            insert.execute((
                format!("codex:boundary:{i}"),
                "codex",
                "bounds",
                "boundary",
                format!("2026-11-{at}Z"),
                1 << i,
            ))?;
        }
    }
    tx.execute_batch(
        "UPDATE usage_event SET hour_start=substr(event_at,1,14) ||
            CASE WHEN substr(event_at,15,2)<'30' THEN '00' ELSE '30' END || ':00Z';
         INSERT INTO usage_bucket_30m(host_id, source, model, hour_start, project_hash,
             input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
             reasoning_output_tokens, total_tokens, event_count, updated_at)
         SELECT host_id, source, model, hour_start, project_hash, SUM(input_tokens),
             SUM(cache_read_tokens), SUM(cache_creation_tokens), SUM(output_tokens),
             SUM(reasoning_output_tokens), SUM(total_tokens), COUNT(*), ''
         FROM usage_event GROUP BY host_id, source, model, hour_start, project_hash;",
    )?;
    tx.commit()?;
    Ok((home, paths))
}

fn first(scope: Scope) -> Request {
    Request::First(
        scope,
        "2026-11-02T06:07:13Z".parse().unwrap(),
        Drill::default(),
    )
}

#[test]
fn import_pin_race_uses_a_fresh_interrupt_under_the_original_deadline() -> anyhow::Result<()> {
    use std::sync::Mutex;

    for (writes, cancel_retry) in [(1, false), (1, true), (2, false)] {
        let (_home, paths) = edge()?;
        let reader = Reader::default();
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let seen = attempts.clone();
        let probe = move |store: &llmusage::Store, task: &super::super::Task| {
            let mut trace = seen.lock().unwrap();
            trace.push(task.retry_state());
            if trace.len() <= writes {
                // A different connection commits after the initial observation,
                // before the first page pins its WAL snapshot.
                let db = store.open_connection().unwrap();
                assert_eq!(db.execute(
                    "UPDATE usage_event SET total_tokens=total_tokens+1 WHERE event_key='codex:boundary:3'",
                    [],
                ).unwrap(), 1);
            } else if cancel_retry {
                stop.cancel();
            }
        };
        assert!(reader.state.before_pin.set(Box::new(probe)).is_ok());
        let result = reader.import_records(&paths, first(Scope::default()), &cancel);
        let trace = attempts.lock().unwrap();
        assert_eq!(trace.len(), 2);
        assert_eq!(trace[0].0, trace[1].0, "retry reset the read deadline");
        assert!(
            !trace[0].1 && !trace[1].1,
            "reused interrupt {trace:?}, error {:?}",
            result.as_ref().err()
        );
        if cancel_retry {
            assert!(matches!(result, Err(LoadError::Cancelled)));
        } else if writes == 2 {
            assert!(matches!(result, Err(LoadError::Changed)));
        } else {
            let page = result.unwrap();
            assert_eq!(page.rows.len(), PAGE_SIZE as usize);
            assert!(page.next().is_some());
        }
    }
    Ok(())
}

#[test]
fn both_first_pages_keep_the_filter_and_ignore_uncommitted_rows() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let request = || {
        first(Scope {
            model: "bounds".into(),
            source: "codex".into(),
            project_hash: "north".into(),
            host_id: "local".into(),
            ..Scope::default()
        })
    };
    reader.records(&paths, request(), &cancel).unwrap();
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute_batch("BEGIN IMMEDIATE; DELETE FROM usage_event WHERE model='bounds'")?;
    let blocked = Reader::default().import_records(&paths, request(), &cancel);
    assert!(matches!(blocked, Err(LoadError::Locked)));
    for page in [
        reader.records(&paths, request(), &cancel).unwrap(),
        reader.import_records(&paths, request(), &cancel).unwrap(),
    ] {
        let totals = &page.position.selection.totals;
        assert_eq!((totals.event_count, totals.total_tokens), (4, 15));
        assert_eq!(page.rows.len(), 4);
        assert_eq!(page.rows[0].event_key, "codex:boundary:3");
        assert!(page.next().is_none());
    }
    db.execute_batch("ROLLBACK")?;
    Ok(())
}

#[test]
fn five_pages_replace_rows_in_stable_order_and_reconcile_to_the_full_selection()
-> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let mut expected = [
        "codex:boundary:3",
        "codex:boundary:2",
        "codex:cross:3",
        "codex:cross:2",
    ]
    .map(String::from)
    .to_vec();
    expected.extend((1..55).rev().map(|i| format!("codex:tied:{i:02}:00")));
    expected.extend((0..25).rev().map(|j| format!("codex:tied:00:{j:02}")));
    expected.extend(
        [
            "single-event-fallback",
            "codex:archive:run:2",
            "claude:archive:run:2",
            "codex:archive:run:1",
            "claude:archive:run:1",
            "omp:with-path",
            "codex:second-hour",
            "claude:same-id",
            "codex:boundary:1",
            "codex:boundary:0",
            "codex:exact",
            "codex:cross:1",
            "codex:cross:0",
        ]
        .map(String::from),
    );
    let mut page = reader
        .records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    let mut tokens = 0;
    for (i, keys) in expected.chunks(20).enumerate() {
        if i > 0 {
            page = reader
                .records(&paths, Request::At(page.next().unwrap()), &cancel)
                .unwrap();
        }
        let totals = &page.position.selection.totals;
        assert_eq!(
            (
                totals.event_count,
                totals.session_count,
                totals.total_tokens
            ),
            (96, 63, 3028)
        );
        assert_eq!((totals.priced_records, totals.cost_usd), (3, Some(0.375)));
        assert_eq!(page.rows.len(), [20, 20, 20, 20, 16][i]);
        for (row, key) in page.rows.iter().zip(keys) {
            assert_eq!(row.event_key, *key);
            tokens += row.total_tokens;
        }
    }
    assert_eq!(tokens, 3028);
    assert!(page.next().is_none());
    Ok(())
}

#[test]
fn precise_rolling_cutoff_and_all_dimensions_apply_to_rows_and_totals() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute_batch(
        "UPDATE usage_event SET event_at='2026-11-01T02:07:13.000000001-04:00'
           WHERE event_key='codex:boundary:0';
         UPDATE usage_event SET event_at='2026-11-02T06:07:12.999999999Z'
           WHERE event_key='codex:boundary:2';",
    )?;
    let scope = Scope {
        preset: "rolling24h".into(),
        timezone: "America/New_York".into(),
        model: "bounds".into(),
        source: "codex".into(),
        project_hash: "north".into(),
        host_id: "local".into(),
        ..Scope::default()
    };
    let reader = Reader::default();
    let cancel = Cancel::default();
    let page = reader
        .records(&paths, first(scope.clone()), &cancel)
        .unwrap();
    let totals = &page.position.selection.totals;
    assert_eq!((totals.event_count, totals.total_tokens), (3, 7));
    assert_eq!(
        page.rows
            .iter()
            .map(|r| r.event_key.as_str())
            .collect::<Vec<_>>(),
        ["codex:boundary:2", "codex:boundary:0", "codex:boundary:1"]
    );
    for field in ["host", "project", "source", "model"] {
        let mut other = scope.clone();
        match field {
            "host" => other.host_id = "lab".into(),
            "project" => other.project_hash = "south".into(),
            "source" => other.source = "claude".into(),
            _ => other.model = "absent".into(),
        }
        let empty = reader.records(&paths, first(other), &cancel).unwrap();
        assert!(empty.rows.is_empty());
        assert_eq!(empty.position.selection.totals.event_count, 0);
    }
    Ok(())
}

#[test]
fn spring_forward_chart_and_calendar_drill_share_the_rolling_cutoff() -> anyhow::Result<()> {
    let fixture = llmusage::Fixture::new()?;
    for (event_key, event_at, tokens) in [
        ("early", "2026-03-07T07:17:22Z", 1),
        ("start", "2026-03-07T07:17:23Z", 2),
        ("before-jump", "2026-03-08T06:59:59Z", 4),
        ("after-jump", "2026-03-08T07:00:01Z", 8),
        ("cutoff", "2026-03-08T07:17:23Z", 16),
    ] {
        fixture.seed_event(llmusage::SeedEvent {
            event_key,
            event_at,
            input_tokens: tokens,
            total_tokens: tokens,
            ..Default::default()
        })?;
    }
    let scope = Scope {
        preset: "rolling24h".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    };
    let cutoff = "2026-03-08T07:17:23Z".parse()?;
    let reader = Reader::default();
    let paths = fixture.paths();
    let cancel = Cancel::default();
    let summary = reader.summary(paths, &scope, cutoff, &cancel).unwrap();
    assert_eq!(summary.tokens, 14);
    let first = Request::First(scope, cutoff, Drill::default());
    let page = reader.records(paths, first, &cancel).unwrap();
    let parent = page.position.selection;
    assert_eq!(parent.totals.total_tokens, 14);
    let chart = reader
        .record_chart(paths, parent.clone(), Chart::default(), &cancel)
        .unwrap();
    assert_eq!(
        chart
            .periods
            .iter()
            .map(|p| (p.label.as_str(), p.metrics.total_tokens))
            .collect::<Vec<_>>(),
        [
            ("2026-03-07T02:00:00-05:00", 2),
            ("2026-03-08T01:00:00-05:00", 4),
            ("2026-03-08T03:00:00-04:00", 8),
        ]
    );
    let calendar = reader
        .record_calendar(paths, parent.clone(), &cancel)
        .unwrap();
    assert_eq!(calendar.days[1].date, "2026-03-08");
    assert_eq!(calendar.days[1].total_tokens, 12);
    let drill = Request::Drill(parent, calendar.day(1).unwrap());
    let day = reader.records(paths, drill, &cancel).unwrap();
    assert_eq!(
        day.rows
            .iter()
            .map(|row| row.event_key.as_str())
            .collect::<Vec<_>>(),
        ["after-jump", "before-jump"]
    );
    Ok(())
}

#[test]
fn repeated_hour_keeps_its_exact_members_after_a_named_drill() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let scope = Scope {
        preset: "today".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    };
    let reader = Reader::default();
    let cancel = Cancel::default();
    let page = reader
        .records(
            &paths,
            Request::First(
                scope.clone(),
                "2026-11-01T17:00:00Z".parse()?,
                Drill::default(),
            ),
            &cancel,
        )
        .unwrap();
    let parent = &page.position.selection;
    let chart = reader
        .record_chart(&paths, parent.clone(), Chart::default(), &cancel)
        .unwrap();
    let first_hour = &chart.periods[1];
    let second_hour = &chart.periods[2];
    assert_eq!(first_hour.label, "2026-11-01T01:00:00-04:00");
    assert_eq!(second_hour.label, "2026-11-01T01:00:00-05:00");
    let drill = |period, keys: &[&str], tokens, sessions, priced, cost| {
        let period = parent.period(period).unwrap();
        let subset = reader
            .records(&paths, Request::Drill(parent.clone(), period), &cancel)
            .unwrap();
        let hour = subset.position.selection;
        assert_eq!(hour.scope, scope);
        assert_eq!(hour.cutoff, parent.cutoff);
        assert_eq!(hour.totals.event_count, keys.len() as i64);
        assert_eq!(hour.totals.total_tokens, tokens);
        assert_eq!(hour.totals.session_count, sessions);
        assert_eq!(
            (hour.totals.priced_records, hour.totals.cost_usd),
            (priced, cost)
        );
        assert_eq!(
            subset
                .rows
                .iter()
                .map(|r| r.event_key.as_str())
                .collect::<Vec<_>>(),
            keys
        );
        hour
    };
    drill(first_hour, &["codex:exact"], 130, 1, 1, Some(0.125));
    let hour = drill(
        second_hour,
        &[
            "omp:with-path",
            "codex:second-hour",
            "claude:same-id",
            "codex:boundary:1",
            "codex:boundary:0",
        ],
        17,
        4,
        2,
        Some(0.25),
    );
    assert!(hour.period(first_hour).is_none());
    let named = hour.named(StatisticsSplit::Source, "codex").unwrap();
    let child = reader
        .records(&paths, Request::Drill(hour, named), &cancel)
        .unwrap();
    let selection = &child.position.selection;
    assert_eq!(selection.scope, scope);
    assert_eq!(
        (
            selection.totals.total_tokens,
            selection.totals.session_count
        ),
        (8, 2)
    );
    assert_eq!(selection.totals.cost_usd, None);
    assert_eq!(
        child
            .rows
            .iter()
            .map(|r| r.event_key.as_str())
            .collect::<Vec<_>>(),
        ["codex:second-hour", "codex:boundary:1", "codex:boundary:0"]
    );
    assert!(selection.named(StatisticsSplit::Source, "claude").is_none());
    assert!(selection.named(StatisticsSplit::Model, "  ").is_none());
    assert_eq!(
        reader.record_archive(&paths, selection.clone(), "codex:exact".into(), &cancel),
        Err(LoadError::Changed)
    );
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute(
        "UPDATE usage_event SET total_tokens=11 WHERE event_key='omp:with-path'",
        [],
    )?;
    assert!(matches!(
        reader.record_chart(&paths, selection.clone(), Chart::default(), &cancel),
        Err(LoadError::Changed)
    ));
    Ok(())
}

#[test]
fn calendar_limits_to_one_year_and_intersects_rolling_and_empty_days() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let mut scope = Scope {
        timezone: "America/New_York".into(),
        ..Scope::default()
    };
    let all = reader
        .records(&paths, first(scope.clone()), &cancel)
        .unwrap();
    let selection = &all.position.selection;
    let calendar = reader
        .record_calendar(&paths, selection.clone(), &cancel)
        .unwrap();
    assert_eq!(calendar.days.len(), 365);
    assert_eq!(calendar.days[0].date, "2025-11-03");
    assert_eq!(calendar.days[364].date, "2026-11-02");
    assert_eq!(calendar.days[363].total_tokens, 3014);
    assert!(calendar.day(365).is_none());
    assert!(calendar.day(0).is_none());

    scope.preset = "rolling24h".into();
    let rolling = reader.records(&paths, first(scope), &cancel).unwrap();
    let selection = &rolling.position.selection;
    let calendar = reader
        .record_calendar(&paths, selection.clone(), &cancel)
        .unwrap();
    assert_eq!(calendar.days.len(), 2);
    assert_eq!(calendar.days[0].total_tokens, 2882);
    assert_eq!(calendar.days[1].total_tokens, 5);
    let day = reader
        .records(
            &paths,
            Request::Drill(selection.clone(), calendar.day(1).unwrap()),
            &cancel,
        )
        .unwrap();
    assert_eq!(day.rows[0].event_key, "codex:boundary:2");
    assert_eq!(day.rows[1].event_key, "codex:cross:3");
    assert_eq!(day.position.selection.totals.event_count, 2);
    assert_eq!(day.position.selection.cutoff, selection.cutoff);
    Ok(())
}

#[test]
fn history_and_archive_reject_a_moved_revision_until_restart() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let newest = reader
        .records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    let importing = reader
        .import_records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    assert_eq!(importing.rows.len(), 20);
    assert_eq!(
        importing.position.selection.totals.total_tokens,
        newest.position.selection.totals.total_tokens
    );
    let active = importing.next().unwrap();
    let next = reader
        .import_records(&paths, Request::At(active.clone()), &cancel)
        .unwrap();
    assert_eq!(next.rows[0].event_key, "codex:tied:38:00");
    let historical = newest.next().unwrap();
    let second = reader
        .records(&paths, Request::At(historical.clone()), &cancel)
        .unwrap();
    assert_eq!(
        reader.check_records(&paths, historical.selection.clone(), &cancel),
        Ok(())
    );
    assert_eq!(second.rows[0].event_key, "codex:tied:38:00");
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute_batch("BEGIN; UPDATE usage_bucket_30m SET total_tokens=0; ROLLBACK;")?;
    let refreshed = reader
        .records(&paths, Request::At(historical.clone()), &cancel)
        .unwrap();
    assert_eq!(refreshed.rows[0].event_key, "codex:tied:38:00");
    assert_eq!(
        refreshed.position.selection.cutoff,
        "2026-11-02T06:07:13Z".parse::<DateTime<Utc>>()?
    );
    db.execute(
        "UPDATE usage_event SET total_tokens=10 WHERE event_key='codex:boundary:3'",
        [],
    )?;
    assert_eq!(
        reader.check_records(&paths, historical.selection.clone(), &cancel),
        Err(LoadError::Changed)
    );
    assert!(matches!(
        reader.import_records(&paths, Request::At(active), &cancel),
        Err(LoadError::Changed)
    ));
    for at in [newest.position, historical, second.next().unwrap()] {
        assert!(matches!(
            reader.records(&paths, Request::At(at), &cancel),
            Err(LoadError::Changed)
        ));
    }
    assert!(matches!(
        reader.record_archive(
            &paths,
            second.position.selection,
            second.rows[0].event_key.clone(),
            &cancel
        ),
        Err(LoadError::Changed)
    ));
    let fresh = reader
        .records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    assert_eq!(fresh.rows[0].total_tokens, 10);
    assert_eq!(fresh.position.selection.totals.total_tokens, 3030);
    Ok(())
}

#[test]
fn archive_is_opt_in_and_missing_differs_from_unreadable() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute_batch(
        "INSERT INTO usage_event_raw(event_key,raw_json,created_at)
         VALUES ('claude:same-id','{\"event\":\"free\"}',''),
                ('codex:exact',X'FF','');",
    )?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let scope = Scope {
        preset: "custom".into(),
        since: "2026-11-01".into(),
        until: "2026-11-01".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    };
    let mut page = reader.records(&paths, first(scope), &cancel).unwrap();
    let totals = &page.position.selection.totals;
    assert_eq!((totals.event_count, totals.total_tokens), (92, 3014));
    while let Some(at) = page.next() {
        page = reader.records(&paths, Request::At(at), &cancel).unwrap();
    }
    assert!(page.rows.iter().all(|row| row.raw_json.is_none()));
    let archive = |key: &str| {
        reader.record_archive(
            &paths,
            page.position.selection.clone(),
            key.to_owned(),
            &cancel,
        )
    };
    assert_eq!(archive("codex:exact"), Err(LoadError::Failed));
    assert_eq!(archive("codex:second-hour"), Ok(None));
    assert_eq!(
        archive("claude:same-id"),
        Ok(Some(r#"{"event":"free"}"#.into()))
    );
    // The event exists but is outside this report day.
    assert_eq!(archive("codex:cross:3"), Err(LoadError::Changed));
    let closed = Cancel::default();
    closed.cancel();
    assert_eq!(
        reader.record_archive(
            &paths,
            page.position.selection.clone(),
            "claude:same-id".into(),
            &closed
        ),
        Err(LoadError::Cancelled)
    );
    db.execute(
        "UPDATE usage_event_raw SET raw_json='{}' WHERE event_key='codex:exact'",
        [],
    )?;
    assert_eq!(archive("codex:exact"), Err(LoadError::Changed));
    let reloaded = reader
        .records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    assert_eq!(
        reader.record_archive(
            &paths,
            reloaded.position.selection,
            "codex:exact".into(),
            &cancel
        ),
        Ok(Some("{}".into()))
    );
    Ok(())
}

#[test]
fn clipped_days_and_model_drills_keep_project_identity_and_all_event_keys() -> anyhow::Result<()> {
    let fixture = llmusage::Fixture::new()?;
    for (key, at, tokens, project, model) in [
        (
            "too-early",
            "2026-03-07T07:17:22.999999999Z",
            1,
            "west",
            "alpha",
        ),
        ("start", "2026-03-07T07:17:23Z", 2, "west", "alpha"),
        ("before", "2026-03-08T06:59:59Z", 4, "west", "alpha"),
        ("after", "2026-03-08T07:00:00Z", 8, "west", "alpha"),
        ("end", "2026-03-08T07:17:22.999999999Z", 16, "west", "beta"),
        ("cutoff", "2026-03-08T07:17:23Z", 32, "west", "alpha"),
        ("other-id", "2026-03-08T07:00:00Z", 64, "east", "alpha"),
    ] {
        fixture.seed_event(llmusage::SeedEvent {
            event_key: key,
            event_at: at,
            project_hash: project,
            project_label: "Same",
            session_id: Some(project),
            session_label: Some("Same"),
            model,
            input_tokens: tokens,
            total_tokens: tokens,
            ..Default::default()
        })?;
    }
    let scope = Scope {
        preset: "rolling24h".into(),
        timezone: "America/New_York".into(),
        project_hash: "west".into(),
        ..Scope::default()
    };
    let cutoff = "2026-03-08T07:17:23Z".parse()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let paths = fixture.paths();
    let load = |request, keys: &[&str], tokens| {
        let page = reader.records(paths, request, &cancel).unwrap();
        let selected = page.position.selection;
        assert_eq!(selected.scope, scope);
        assert_eq!(selected.cutoff, cutoff);
        assert_eq!(selected.totals.total_tokens, tokens);
        assert_eq!(selected.totals.event_count, keys.len() as i64);
        assert_eq!(selected.totals.session_count, 1);
        assert_eq!(selected.totals.cost_usd, None);
        assert_eq!(
            page.rows
                .iter()
                .map(|r| r.event_key.as_str())
                .collect::<Vec<_>>(),
            keys
        );
        selected
    };
    let all = load(
        Request::First(scope.clone(), cutoff, Drill::default()),
        &["end", "after", "before", "start"],
        30,
    );
    let calendar = reader.record_calendar(paths, all.clone(), &cancel).unwrap();
    load(
        Request::Drill(all.clone(), calendar.day(0).unwrap()),
        &["start"],
        2,
    );
    let day = load(
        Request::Drill(all.clone(), calendar.day(1).unwrap()),
        &["end", "after", "before"],
        28,
    );
    let chart = reader
        .record_chart(paths, day.clone(), Chart::default(), &cancel)
        .unwrap();
    assert_eq!(chart.periods.len(), 2);
    assert_eq!(chart.periods[0].end_at, chart.periods[1].start_at);
    assert_eq!(chart.periods[1].end_at, cutoff);
    let after_jump = day.period(&chart.periods[1]).unwrap();
    load(
        Request::Drill(day.clone(), after_jump),
        &["end", "after"],
        24,
    );
    let alpha = day.named(StatisticsSplit::Model, "alpha").unwrap();
    load(Request::Drill(day, alpha), &["after", "before"], 12);
    Ok(())
}
