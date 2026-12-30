use anyhow::Result;
use llmusage::{AppPaths, Dashboard, QueryFilter, Store};

#[test]
fn host_breakdown_keeps_exact_latest_spelling_for_each_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(dir.path().to_owned())?)?;
    store.bootstrap()?;
    store.open_connection()?.execute_batch(
        "WITH samples(host_id, source, model, stamp) AS (VALUES
            ('local', 'codex', 'A', '2026-01-31T23:45:00.000000002-12:00'),
            ('local', 'codex', 'B', '2026-02-01T11:45:00.000000001Z'),
            ('local', 'codex', 'B', '2026-02-02T01:30:00+14:00'),
            ('removed', 'codex', 'A', '2024-01-01T09:00:00.500-01:00'),
            ('removed', 'claude', 'A', '2024-01-01T10:00:00.5+00:00'),
            ('calendar', 'codex', 'A', '2026-02-28T23:30:00-01:00'),
            ('calendar', 'codex', 'A', '2026-02-31T00:00:00Z'),
            ('julian', 'codex', 'A', '02451544.5'),
            ('julian', 'codex', 'A', '1999-12-31T12:00:00Z'),
            ('utc', 'codex', 'A', '2024-01-01T10:00:00Z'),
            ('utc', 'codex', 'A', '2024-01-01T10:00:00.000000001Z'),
            ('utc', 'codex', 'A', '2024-01-01T10:00:00.000000001+00:00'),
            ('legacy', 'codex', 'A', '2023-01-01T00:00:00Z'),
            ('legacy', 'codex', 'A', 'not-a-time'))
         INSERT INTO usage_event(event_key, host_id, source, model, event_at, hour_start,
            input_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens,
            total_tokens, created_at)
         SELECT host_id || stamp, host_id, source, model, stamp, stamp, 1,0,0,0,1,''
         FROM samples;
         INSERT INTO usage_bucket_30m(host_id, source, model, hour_start, input_tokens,
            cache_read_tokens, output_tokens, reasoning_output_tokens, total_tokens,
            event_count, updated_at)
         SELECT host_id, source, model, hour_start, 1,0,0,0,1,1,'' FROM usage_event;",
    )?;
    let db = Dashboard::open(&store)?;
    let all = QueryFilter {
        timezone: llmusage::ReportTimezone::Utc,
        ..Default::default()
    };
    let hosts = db.host_breakdown(&all)?;
    // 同一时刻沿用来源、原文的索引顺序，不能改为选字典序最大的时间戳。
    assert_eq!(
        hosts
            .iter()
            .map(|h| (
                h.host_id.as_str(),
                h.event_count,
                h.last_event_at.as_deref()
            ))
            .collect::<Vec<_>>(),
        [
            ("local", 3, Some("2026-01-31T23:45:00.000000002-12:00")),
            ("utc", 3, Some("2024-01-01T10:00:00.000000001+00:00")),
            // Z 保留原日期，不把 2 月 31 日改成 3 月 3 日；偏移换算后为 3 月 1 日。
            ("calendar", 2, Some("2026-02-28T23:30:00-01:00")),
            // 无时区后缀的数字由 SQLite 按儒略日解释，对应 2000-01-01 00:00 UTC。
            ("julian", 2, Some("02451544.5")),
            ("legacy", 2, Some("2023-01-01T00:00:00Z")),
            ("removed", 2, Some("2024-01-01T10:00:00.5+00:00")),
        ]
    );
    let narrowed = db.host_breakdown(&QueryFilter {
        model: Some("B".into()),
        ..all
    })?;
    assert_eq!(narrowed.len(), 1);
    assert_eq!(
        narrowed[0].last_event_at.as_deref(),
        Some("2026-02-01T11:45:00.000000001Z")
    );
    Ok(())
}

#[test]
fn filter_options_keep_rank_and_identity_including_historical_hosts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::new(&AppPaths::with_root(dir.path().to_owned())?)?;
    store.bootstrap()?;
    let conn = store.open_connection()?;
    conn.execute_batch(
        "INSERT INTO host(host_id,label,transport,added_at) VALUES ('h','Edge','local','');
         INSERT INTO usage_bucket_30m(host_id, source, model, hour_start, project_hash,
            project_label, input_tokens, cache_read_tokens, output_tokens, reasoning_output_tokens,
            total_tokens, updated_at) VALUES
            ('h',      'codex','Z','a','x','Early',0,0,0,0,7,''),
            ('h',      'claude','Z','b','x','Late',0,0,0,0,6,''),
            ('removed','codex','B','c','b','Twin',0,0,0,0,8,''),
            ('local',  'codex','A','d','a','Twin',0,0,0,0,8,''),
            ('local',  'codex','Z','e','n',NULL,0,0,0,0,2,''),
            ('removed','codex','Z','f','','Empty',0,0,0,0,2,'');",
    )?;
    let db = Dashboard::open(&store)?;
    let all = QueryFilter::default();
    assert_eq!(db.source_options(&all)?, ["codex", "claude"]);
    assert_eq!(db.model_options(&all)?, ["Z", "A", "B"]);
    assert_eq!(
        db.host_options(&all)?,
        [
            ("h".into(), "Edge".into()),
            ("local".into(), "local".into()),
            ("removed".into(), "removed".into())
        ]
    );
    let projects = db.project_options(&all)?;
    assert_eq!(projects.len(), 4);
    assert_eq!(projects[0], ("x".into(), "Late".into()));
    // The full report does not specify an order within a tied label and sum.
    let mut twins = projects[1..3].to_vec();
    twins.sort();
    assert_eq!(
        twins,
        [("a".into(), "Twin".into()), ("b".into(), "Twin".into())]
    );
    assert_eq!(projects[3], ("n".into(), "unknown-project".into()));
    let narrowed = QueryFilter {
        project_hash: Some("b".into()),
        ..all
    };
    assert_eq!(db.model_options(&narrowed)?, ["B"]);
    assert_eq!(
        db.host_options(&narrowed)?,
        [("removed".into(), "removed".into())]
    );
    assert_eq!(
        db.project_options(&narrowed)?,
        [("b".into(), "Twin".into())]
    );
    Ok(())
}
