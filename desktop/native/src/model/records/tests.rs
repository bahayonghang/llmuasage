use super::*;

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
         ('omp:with-path','omp','routed','  ','2026-11-01T06:45:00Z',1,2,3,4,0,9,'source_reported',0.25,'','','local','','stable-path');",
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
            "model-name-".repeat(12),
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
    tx.commit()?;
    Ok((home, paths))
}

fn first(scope: Scope) -> Request {
    Request::First(scope, "2026-11-02T06:07:13Z".parse().unwrap())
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
fn history_and_archive_reject_a_moved_revision_until_restart() -> anyhow::Result<()> {
    let (_home, paths) = edge()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let newest = reader
        .records(&paths, first(Scope::default()), &cancel)
        .unwrap();
    let historical = newest.next().unwrap();
    let second = reader
        .records(&paths, Request::At(historical.clone()), &cancel)
        .unwrap();
    assert_eq!(
        reader.check_records(&paths, historical.selection.clone(), &cancel),
        Ok(())
    );
    assert_eq!(second.rows[0].event_key, "codex:tied:38:00");
    let refreshed = reader
        .records(&paths, Request::At(historical.clone()), &cancel)
        .unwrap();
    assert_eq!(refreshed.rows[0].event_key, "codex:tied:38:00");
    assert_eq!(
        refreshed.position.selection.cutoff,
        "2026-11-02T06:07:13Z".parse::<DateTime<Utc>>()?
    );
    let db = llmusage::Store::new(&paths)?.open_connection()?;
    db.execute(
        "UPDATE usage_event SET total_tokens=10 WHERE event_key='codex:boundary:3'",
        [],
    )?;
    assert_eq!(
        reader.check_records(&paths, historical.selection.clone(), &cancel),
        Err(LoadError::Changed)
    );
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
