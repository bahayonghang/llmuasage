use anyhow::Result;
use llmusage::{AppPaths, Dashboard, QueryFilter, Store};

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
