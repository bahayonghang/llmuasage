use super::*;
use llmusage::{Store, query::TopSessionsSort as Sort};

fn fixture(scope: Scope, sql: &str) -> anyhow::Result<(tempfile::TempDir, Arc<Sessions>)> {
    let home = tempfile::tempdir()?;
    let paths = Arc::new(AppPaths::with_root(home.path().to_owned())?);
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch(sql)?;
    let cutoff = "2026-11-02T06:07:13Z".parse()?;
    Ok((home, Sessions::new(Reader::default(), paths, scope, cutoff)))
}

fn utc() -> Scope {
    Scope {
        timezone: "UTC".into(),
        ..Scope::default()
    }
}

#[test]
fn a_session_crossing_local_midnight_counts_on_both_days_but_only_once_overall()
-> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        Scope {
            timezone: "America/New_York".into(),
            ..Scope::default()
        },
        "INSERT INTO usage_event(event_key, source, model, session_id, event_at, hour_start,
         input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
         reasoning_output_tokens, total_tokens, created_at, pricing_status, cost_with_cache_usd) VALUES
         ('early','codex','a',' cross ','2026-11-01T03:55:00Z','',3,4,1,0,0,8,'','static',0.25),
         ('late','codex','a','cross','2026-11-01T04:05:00Z','',0,0,0,2,0,2,'','unpriced',7),
         ('last','codex','b','cross','2026-11-01T04:15:00Z','',0,0,0,3,0,3,'','unpriced',0);",
    )?;
    let result = sessions.analysis(&Cancel::default()).unwrap();
    let totals = result.summary;
    assert_eq!((totals.session_count, totals.total_tokens), (1, 13));
    assert_eq!((totals.priced_records, totals.event_count), (1, 3));
    assert_eq!(totals.cost_usd, Some(0.25));
    assert_eq!(totals.cache_read_tokens, 4);
    assert_eq!(totals.cache_read_share, Some(0.5));
    assert_eq!(
        result
            .days
            .iter()
            .map(|d| (
                d.day.as_str(),
                d.session_count,
                d.event_count,
                d.total_tokens
            ))
            .collect::<Vec<_>>(),
        [("2026-10-31", 1, 1, 8), ("2026-11-01", 1, 2, 5)]
    );
    Ok(())
}

#[test]
fn only_the_chart_is_limited_to_the_last_120_active_dates() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        utc(),
        "WITH RECURSIVE days(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM days WHERE i<120)
         INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
         cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
         SELECT i,'codex','a',date('2026-01-01','+'||(i*2)||' days')||'T12:00:00Z','',1,0,0,0,1,''
         FROM days;",
    )?;
    let data = sessions.analysis(&Cancel::default()).unwrap();
    assert_eq!(data.summary.active_days, 121);
    assert_eq!(data.summary.total_tokens, 121);
    assert_eq!(data.days.len(), 120);
    assert_eq!(data.days[0].day, "2026-01-03");
    assert_eq!(data.days[119].day, "2026-08-29");
    Ok(())
}

#[test]
fn projects_and_models_keep_unknown_separate_from_the_named_remainder() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        utc(),
        "WITH RECURSIVE rows(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM rows WHERE i<12)
         INSERT INTO usage_event(event_key,source,model,project_hash,event_at,hour_start,input_tokens,
         cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
         SELECT i,'codex',CASE WHEN i=0 THEN '' ELSE 'm'||i END, CASE WHEN i>0 THEN 'p'||i END,
         '2026-07-01T00:00:00Z','',0,0,0,0,CASE WHEN i=0 THEN 99 ELSE i END,'' FROM rows;",
    )?;
    let data = sessions.analysis(&Cancel::default()).unwrap();
    for (prefix, groups) in [("m", data.models), ("p", data.projects)] {
        let named: Vec<_> = groups.iter().filter_map(|r| r.key.as_deref()).collect();
        assert_eq!(named.len(), 10);
        assert_eq!(named[0], format!("{prefix}12"));
        assert_eq!(named[9], format!("{prefix}3"));
        let unknown = groups.iter().find(|r| !r.other && r.key.is_none()).unwrap();
        assert_eq!((unknown.total_tokens, unknown.event_count), (99, 1));
        let other = groups.iter().find(|r| r.other).unwrap();
        assert_eq!((other.total_tokens, other.event_count), (3, 2));
    }
    Ok(())
}

fn ranked() -> anyhow::Result<(tempfile::TempDir, Arc<Sessions>)> {
    fixture(
        utc(),
        "INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,
         input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,
         pricing_status,cost_with_cache_usd,created_at) VALUES
         ('b2','codex','m','b','2026-11-01T10:30:59Z','',1,0,0,0,1,'unpriced',4,''),
         ('b1','codex','m','b','2026-11-01T10:00:00Z','',1,0,0,0,1,'static',0.125,''),
         ('a1','codex','m','a','2026-11-01T10:00:00Z','',1,0,0,0,1,'unpriced',2,''),
         ('a2','codex','m','a','2026-11-01T10:31:00Z','',1,0,0,0,1,'unpriced',0,''),
         ('d','codex','m','d','2026-11-01T10:31:00Z','',1,0,0,0,1,'snapshot',0,''),
         ('c','codex','m','c','2026-11-01T10:01:00Z','',1,0,0,0,1,'source_reported',0.25,'');",
    )
}

#[test]
fn initial_activity_replays_one_commit_before_pinning_the_other_panels() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let writer = Store::new(&sessions.paths)?.open_connection()?;
    let cancel = Cancel::default();
    let mut first = true;
    let count = sessions.query(&cancel, Request::Projection, move |db, filter| {
        let count = db.session_analysis(&filter)?.summary.event_count;
        if std::mem::take(&mut first) {
            writer.execute_batch("DELETE FROM usage_event WHERE session_id='a'")?;
        }
        Ok(count)
    });
    assert_eq!(count, Ok(4));
    let rows = sessions.ranking(Sort::Tokens, &cancel).unwrap();
    assert_eq!(rows[0].session_id, "codex:b");
    assert_eq!(rows.len(), 3);
    Ok(())
}

#[test]
fn two_commits_expire_the_initial_read_without_pinning_a_failed_attempt() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let writer = Store::new(&sessions.paths)?.open_connection()?;
    let cancel = Cancel::default();
    let count = sessions.query(&cancel, Request::Projection, move |db, filter| {
        let count = db.session_analysis(&filter)?.summary.event_count;
        writer.execute_batch(
            "DELETE FROM usage_event WHERE event_key=(SELECT MIN(event_key) FROM usage_event)",
        )?;
        Ok(count)
    });
    assert_eq!(count, Err(LoadError::Changed));
    assert_eq!(sessions.check(&cancel), Err(LoadError::Changed));
    assert_eq!(sessions.analysis(&cancel).unwrap().summary.event_count, 4);
    assert_eq!(sessions.check(&cancel), Ok(()));
    Ok(())
}

#[test]
fn a_sibling_finishing_during_the_read_prevents_rebasing_the_selection() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let writer = Store::new(&sessions.paths)?.open_connection()?;
    let sibling = sessions.clone();
    let cancel = Cancel::default();
    let count = sessions.query(&cancel, Request::Projection, move |db, filter| {
        let count = db.session_analysis(&filter)?.summary.event_count;
        let rows = sibling.ranking(Sort::Tokens, &Cancel::default())?;
        assert_eq!(rows[0].session_id, "codex:a");
        writer.execute_batch("DELETE FROM usage_event WHERE session_id='a'")?;
        Ok(count)
    });
    assert_eq!(count, Err(LoadError::Changed));
    assert_eq!(sessions.check(&cancel), Err(LoadError::Changed));
    Ok(())
}

#[test]
fn duration_truncates_30m59s_before_applying_the_cap() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let rows = sessions
        .ranking(Sort::Duration, &Cancel::default())
        .unwrap();
    assert_eq!(rows[0].session_id, "codex:b");
    assert_eq!(rows[0].active_minutes, 30);
    Ok(())
}

#[test]
fn exactly_31_minutes_is_idle_not_capped_to_30() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let rows = sessions.ranking(Sort::Tokens, &Cancel::default()).unwrap();
    assert_eq!(rows[0].session_id, "codex:a");
    assert_eq!(rows[0].active_minutes, 0);
    Ok(())
}

#[test]
fn cost_ranking_keeps_coverage_and_single_event_zero_activity() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let rows = sessions.ranking(Sort::Cost, &Cancel::default()).unwrap();
    assert_eq!(rows[0].session_id, "codex:c");
    assert_eq!(rows[0].active_minutes, 0);
    assert_eq!(rows[1].session_id, "codex:b");
    assert_eq!(rows[1].cost_usd, 0.125);
    assert_eq!((rows[1].priced_records, rows[1].event_count), (Some(1), 2));
    assert_eq!(rows[2].session_id, "codex:a");
    assert_eq!(rows[2].priced_records, Some(0));
    assert_eq!(rows[3].session_id, "codex:d");
    assert_eq!((rows[3].priced_records, rows[3].cost_usd), (Some(1), 0.0));
    Ok(())
}

#[test]
fn ties_at_the_top_ten_cutoff_use_canonical_identity_not_insertion_order() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        utc(),
        "WITH RECURSIVE ids(i) AS (VALUES(11) UNION ALL SELECT i-1 FROM ids WHERE i>1)
         INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,
         cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
         SELECT i,'codex','m',printf('%02d',i),'2026-11-01T10:00:00Z','',1,0,0,0,1,'' FROM ids;",
    )?;
    for sort in [Sort::Tokens, Sort::Duration, Sort::Cost] {
        let rows = sessions.ranking(sort, &Cancel::default()).unwrap();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[0].session_id, "codex:01");
        assert_eq!(rows[9].session_id, "codex:10");
    }
    Ok(())
}

#[test]
fn both_dst_hours_fold_into_one_sunday_cell_in_the_report_zone() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        Scope {
            timezone: "America/New_York".into(),
            source: "codex".into(),
            ..Scope::default()
        },
        "INSERT INTO usage_bucket_30m(source,model,hour_start,input_tokens,cache_read_tokens,
         output_tokens,reasoning_output_tokens,total_tokens,event_count,updated_at) VALUES
         ('codex','m','2026-11-01T05:00:00Z',2,0,0,0,2,1,''),
         ('codex','m','2026-11-01T06:30:00Z',5,0,0,0,5,2,''),
         ('claude','m','2026-11-01T06:30:00Z',9,0,0,0,9,1,'');",
    )?;
    let cells = sessions.week(&Cancel::default()).unwrap();
    assert_eq!(cells.len(), 168);
    let repeated = &cells[145];
    assert_eq!((repeated.dow, repeated.hour), (6, 1));
    assert_eq!((repeated.total_tokens, repeated.event_count), (7, 3));
    assert_eq!(cells[146].event_count, 0);
    Ok(())
}

#[test]
fn bucket_failure_does_not_turn_into_zero_activity_or_hide_the_ranking() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    sessions.analysis(&Cancel::default()).unwrap();
    Store::new(&sessions.paths)?
        .open_connection()?
        .execute_batch("DROP TABLE usage_bucket_30m")?;
    let current = Sessions::new(
        sessions.reader.clone(),
        sessions.paths.clone(),
        utc(),
        sessions.cutoff,
    );
    assert_eq!(
        current.week(&Cancel::default()).unwrap_err(),
        LoadError::Failed
    );
    // A failed panel must not pin the selection before any data was shown.
    Store::new(&sessions.paths)?
        .open_connection()?
        .execute_batch("UPDATE usage_event SET total_tokens=7 WHERE session_id='c'")?;
    let rows = current.ranking(Sort::Cost, &Cancel::default()).unwrap();
    assert_eq!(rows[0].session_id, "codex:c");
    assert_eq!(rows[0].total_tokens, 7);
    Ok(())
}

#[test]
fn exact_members_follow_unicode_trim_path_and_historical_key_fallbacks() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        utc(),
        "WITH rows(k,s,id,path) AS (VALUES
         ('a','codex','　same　',NULL),('b','codex','same',NULL),
         ('c','claude','same',NULL),('d','omp','  ','file'),('e','omp',NULL,'file'),
         ('codex:old:run:1','codex',NULL,NULL),('codex:old:run:2','codex',NULL,NULL),
         ('single','opencode',NULL,NULL))
         INSERT INTO usage_event(event_key,source,model,session_id,source_path_hash,session_label,
         event_at,hour_start,input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
         total_tokens,created_at)
         SELECT k,s,'m',id,path,'codex:same','2026-11-01T10:00:00Z','',1,0,0,0,1,'' FROM rows;",
    )?;
    let cancel = Cancel::default();
    assert_eq!(sessions.analysis(&cancel).unwrap().summary.session_count, 5);
    let ranking = sessions.ranking(Sort::Tokens, &cancel).unwrap();
    for (key, members) in [
        ("codex:old:run", &["codex:old:run:2", "codex:old:run:1"][..]),
        ("codex:same", &["b", "a"]),
        ("omp:file", &["e", "d"]),
        ("claude:same", &["c"]),
        ("single", &["single"]),
    ] {
        let row = ranking.iter().find(|r| r.session_id == key).unwrap();
        let page = sessions
            .members(row.session_id.clone(), None, &cancel)
            .unwrap();
        assert_eq!(
            page.records
                .iter()
                .map(|r| r.event_key.as_str())
                .collect::<Vec<_>>(),
            members
        );
    }
    Ok(())
}

#[test]
fn ranking_and_members_intersect_the_same_filters_and_half_open_cutoff() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        Scope {
            preset: "rolling24h".into(),
            source: "codex".into(),
            model: "m".into(),
            host_id: "local".into(),
            project_hash: "p".into(),
            ..utc()
        },
        "WITH rows(k,at,m,h,p) AS (VALUES
         ('a','01T06:07:12','m','local','p'),('b','01T06:07:13','m','local','p'),
         ('c','02T06:07:12','m','local','p'),('d','02T06:07:13','m','local','p'),
         ('e','02T06:07:12','n','local','p'),('f','02T06:07:12','m','remote','p'),
         ('g','02T06:07:12','m','local','q'))
         INSERT INTO usage_event(event_key,source,model,session_id,host_id,project_hash,event_at,
         hour_start,input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,
         created_at)
         SELECT k,'codex',m,'s',h,p,'2026-11-'||at||'Z','',1,0,0,0,1,'' FROM rows;",
    )?;
    let cancel = Cancel::default();
    let ranking = sessions.ranking(Sort::Tokens, &cancel).unwrap();
    assert_eq!(ranking[0].event_count, 2);
    let page = sessions
        .members(ranking[0].session_id.clone(), None, &cancel)
        .unwrap();
    assert_eq!(
        page.records
            .iter()
            .map(|r| r.event_key.as_str())
            .collect::<Vec<_>>(),
        ["c", "b"]
    );
    Ok(())
}

const DIRECTORY: &str = "WITH RECURSIVE ids(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM ids WHERE i<62)
    INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,
        cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
    SELECT printf('e%02d',i),'codex','m',printf('s%02d',i),
        CASE i WHEN 62 THEN '2026-11-01T11:00:00.000000002+01:00' ELSE '2026-11-01T10:00:00.000000001Z' END,
        '',i,0,0,0,i,'' FROM ids;";

#[test]
fn recent_pages_cover_ties_once_and_recheck_the_same_position() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(utc(), DIRECTORY)?;
    let cancel = Cancel::default();
    let mut cursor = None;
    let mut ids = Vec::new();
    for count in [20, 20, 20, 3] {
        let page = sessions.recent(cursor.clone(), &cancel).unwrap();
        assert_eq!(page.rows.len(), count);
        if ids.len() == 20 {
            let repeated = sessions.recent(cursor, &cancel).unwrap();
            assert_eq!(repeated.rows[0].session_id, "codex:s19");
            let member = sessions
                .members(repeated.rows[0].session_id.clone(), None, &cancel)
                .unwrap();
            assert_eq!(member.records[0].event_key, "e19");
        }
        cursor = page.next_cursor;
        ids.extend(page.rows.into_iter().map(|row| row.session_id));
    }
    assert!(cursor.is_none());
    assert_eq!(
        ids,
        std::iter::once(62)
            .chain(0..62)
            .map(|i| format!("codex:s{i:02}"))
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn recent_long_history_keeps_the_rolling_cutoff_for_every_page() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        Scope {
            preset: "rolling24h".into(),
            ..utc()
        },
        "WITH RECURSIVE ids(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM ids WHERE i<23039)
         INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,
           cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
         SELECT printf('e%05d',i),'codex','m',printf('s%04d',i/16),
           CASE WHEN i%16=0 THEN '2026-11-02T06:07:13Z' ELSE '2026-11-01T06:07:13Z' END,
           '',1,0,0,0,1,'' FROM ids;",
    )?;
    let cancel = Cancel::default();
    let first = sessions.recent(None, &cancel).unwrap();
    assert_eq!(first.rows.len(), 20);
    let cursor = first.next_cursor.unwrap();
    for _ in 0..2 {
        let page = sessions.recent(Some(cursor.clone()), &cancel).unwrap();
        assert_eq!(page.rows.len(), 20);
        assert_eq!(page.rows[0].session_id, "codex:s0020");
        assert_eq!(page.rows[19].session_id, "codex:s0039");
        assert!(page.rows.iter().all(|row| row.event_count == 15));
        assert!(page.next_cursor.is_some());
    }
    let advanced = Sessions::new(
        sessions.reader.clone(),
        sessions.paths.clone(),
        sessions.scope.clone(),
        sessions.cutoff + chrono::Duration::seconds(1),
    );
    assert_eq!(
        advanced.recent(Some(cursor), &cancel).unwrap_err(),
        LoadError::Changed
    );
    Ok(())
}

#[test]
fn recent_rejects_another_database_scope_or_reordered_generation() -> anyhow::Result<()> {
    let (_one, a) = fixture(utc(), DIRECTORY)?;
    let (_two, b) = fixture(utc(), DIRECTORY)?;
    let cancel = Cancel::default();
    let cursor = a.recent(None, &cancel).unwrap().next_cursor.unwrap();
    assert_eq!(
        b.recent(Some(cursor.clone()), &cancel).unwrap_err(),
        LoadError::Changed
    );
    let other = Sessions::new(
        a.reader.clone(),
        a.paths.clone(),
        Scope {
            model: "absent".into(),
            ..utc()
        },
        a.cutoff,
    );
    assert_eq!(
        other.recent(Some(cursor.clone()), &cancel).unwrap_err(),
        LoadError::Changed
    );
    let empty = other.recent(None, &cancel).unwrap();
    assert!(empty.rows.is_empty() && empty.next_cursor.is_none());
    Store::new(&a.paths)?.open_connection()?.execute_batch(
        "UPDATE usage_event SET event_at='2026-11-01T12:00:00Z' WHERE event_key='e20'",
    )?;
    assert_eq!(
        a.recent(Some(cursor), &cancel).unwrap_err(),
        LoadError::Changed
    );
    let restarted = Sessions::new(a.reader.clone(), a.paths.clone(), utc(), a.cutoff);
    assert_eq!(
        restarted.recent(None, &cancel).unwrap().rows[0].session_id,
        "codex:s20"
    );
    Ok(())
}

#[test]
fn tied_member_pages_stay_exact_and_expire_after_external_commit() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(
        utc(),
        "WITH RECURSIVE ids(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM ids WHERE i<24)
         INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,
         cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
         SELECT printf('%02d',i),'codex','m','s','2026-11-01T10:00:00Z','',1,0,0,0,1,'' FROM ids;",
    )?;
    let cancel = Cancel::default();
    let first = sessions.members("codex:s".into(), None, &cancel).unwrap();
    assert_eq!(first.records.len(), 20);
    assert_eq!(first.records[19].event_key, "05");
    let cursor = first.next_cursor.unwrap();
    let second = sessions
        .members("codex:s".into(), Some(cursor.clone()), &cancel)
        .unwrap();
    assert_eq!(second.records.len(), 5);
    assert_eq!(second.records[0].event_key, "04");
    assert_eq!(second.records[4].event_key, "00");
    assert!(second.next_cursor.is_none());
    Store::new(&sessions.paths)?
        .open_connection()?
        .execute_batch("UPDATE usage_event SET session_id='elsewhere' WHERE event_key='03';")?;
    assert_eq!(
        sessions
            .members("codex:s".into(), Some(cursor), &cancel)
            .unwrap_err(),
        LoadError::Changed
    );
    assert_eq!(
        sessions.ranking(Sort::Cost, &cancel).unwrap_err(),
        LoadError::Changed
    );
    assert_eq!(sessions.check(&cancel), Err(LoadError::Changed));
    Ok(())
}

#[test]
fn a_missing_historical_key_cannot_broaden_a_member_request() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let result = sessions.members(String::new(), None, &Cancel::default());
    assert_eq!(result.unwrap_err(), LoadError::Failed);
    Ok(())
}

#[test]
fn no_matches_is_not_reported_as_a_read_failure() -> anyhow::Result<()> {
    let (_home, sessions) = fixture(utc(), "")?;
    let cancel = Cancel::default();
    assert_eq!(sessions.analysis(&cancel).unwrap().summary.event_count, 0);
    assert!(
        sessions
            .ranking(Sort::Duration, &cancel)
            .unwrap()
            .is_empty()
    );
    assert!(
        sessions
            .week(&cancel)
            .unwrap()
            .iter()
            .all(|cell| cell.event_count == 0)
    );
    Ok(())
}

#[test]
fn cancelling_one_sort_does_not_cancel_the_next_read() -> anyhow::Result<()> {
    let (_home, sessions) = ranked()?;
    let cancel = Cancel::default();
    cancel.cancel();
    assert_eq!(
        sessions.ranking(Sort::Tokens, &cancel).unwrap_err(),
        LoadError::Cancelled
    );
    let rows = sessions.ranking(Sort::Cost, &Cancel::default()).unwrap();
    assert_eq!(rows[0].session_id, "codex:c");
    Ok(())
}

const BOUNDARIES: &str = include_str!("sessions.sql");

#[test]
fn an_all_hosts_member_cursor_cannot_skip_records_after_filtering_to_one_host() -> anyhow::Result<()>
{
    let (_home, all) = fixture(utc(), BOUNDARIES)?;
    let cancel = Cancel::default();
    let leader = all.ranking(Sort::Tokens, &cancel).unwrap().remove(0);
    assert_eq!(leader.session_id, "codex:shared");
    assert_eq!((leader.event_count, leader.active_minutes), (24, 30));
    let key = leader.session_id;
    let first = all.members(key.clone(), None, &cancel).unwrap();
    assert_eq!(first.records.len(), 20);
    let cursor = first.next_cursor.unwrap();
    let tail = all
        .members(key.clone(), Some(cursor.clone()), &cancel)
        .unwrap();
    assert_eq!(
        tail.records
            .iter()
            .map(|r| r.event_key.as_str())
            .collect::<Vec<_>>(),
        ["shared-03", "shared-02", "shared-01", "shared-00"]
    );
    assert!(tail.next_cursor.is_none());

    let local = Sessions::new(
        all.reader.clone(),
        all.paths.clone(),
        Scope {
            host_id: "local".into(),
            ..utc()
        },
        all.cutoff,
    );
    let fresh = local.members(key.clone(), None, &cancel).unwrap();
    assert_eq!(fresh.records.len(), 12);
    assert_eq!(fresh.records[0].event_key, "shared-22");
    assert!(fresh.next_cursor.is_none());
    assert_eq!(
        local.members(key, Some(cursor), &cancel).unwrap_err(),
        LoadError::Changed
    );
    Ok(())
}
