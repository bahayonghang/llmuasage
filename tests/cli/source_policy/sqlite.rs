use super::*;

const OPENCODE: &str = r#"
    CREATE TABLE project(id TEXT PRIMARY KEY, worktree TEXT);
    CREATE TABLE session(id TEXT PRIMARY KEY, project_id TEXT);
    CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
    INSERT INTO message VALUES ('msg', 's', 1767312000000,
      '{"role":"assistant","modelID":"gpt-5","tokens":{"input":14,"output":0},"time":{"created":1767312000000,"completed":1767312000000}}');
"#;

const ZCODE: &str = r#"
    CREATE TABLE model_usage(id TEXT PRIMARY KEY,session_id TEXT,model_id TEXT,started_at INTEGER,
        completed_at INTEGER,input_tokens INTEGER,output_tokens INTEGER,reasoning_tokens INTEGER,
        cache_creation_input_tokens INTEGER,cache_read_input_tokens INTEGER,
        provider_total_tokens INTEGER,status TEXT);
    INSERT INTO model_usage VALUES ('msg','s','gpt-5',1767312000000,1767312000000,14,0,0,0,0,NULL,'completed');
"#;

fn switch_input(source: SourceKind, sql: &str, args: &[&str], success: bool) -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let store = Store::new(&fixture.paths)?;
    let count = || -> Result<(i64, i64)> {
        Ok(store.open_connection()?.query_row(
            "SELECT COUNT(*), COALESCE(SUM(total_tokens),0) FROM usage_event WHERE source=?1",
            [source.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    let fingerprint = || -> Result<String> {
        let (path, hash): (Option<String>,String) = store.open_connection()?.query_row(
            "SELECT file_path,file_fingerprint FROM source_cursor WHERE host_id='local' AND source=?1 AND cursor_key='main'",
            [source.as_str()], |row| Ok((row.get(0)?,row.get(1)?))
        )?;
        assert!(path.is_none_or(|path| path.is_empty()));
        assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        Ok(hash)
    };
    let cursor = || -> Result<Vec<rusqlite::types::Value>> {
        const QUERY: &str = "SELECT * FROM source_cursor
            WHERE host_id='local' AND source=?1 AND cursor_key='main'";
        let conn = store.open_connection()?;
        Ok(conn.query_row(QUERY, [source.as_str()], |row| {
            (0..row.as_ref().column_count())
                .map(|i| row.get(i))
                .collect()
        })?)
    };
    let run = |name: &str, args: &[&str]| -> Result<bool> {
        let root = fixture.home.join(name);
        let path = root.join("cli/db/db.sqlite");
        fs::create_dir_all(path.parent().unwrap())?;
        let mut cmd = isolated_sync(&fixture);
        let seed = match source {
            SourceKind::Opencode => {
                cmd.env("OPENCODE_DB", &path);
                OPENCODE
            }
            SourceKind::Zcode => {
                cmd.env("ZCODE_HOME", &root);
                ZCODE
            }
            _ => unreachable!(),
        };
        if !path.exists() {
            let db = rusqlite::Connection::open(path)?;
            db.execute_batch(seed)?;
            if name == "private-b" {
                db.execute_batch(sql)?;
            }
        }
        cmd.args(args);
        let result = cmd.args(["--source", source.as_str()]).output()?;
        for stream in [&result.stdout, &result.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains(name));
        }
        Ok(result.status.success())
    };
    assert!(run("private-a", &[])?);
    assert_eq!(count()?, (1, 14));
    let a = fingerprint()?;
    let before = cursor()?;
    let status = run("private-b", args)?;
    if !success {
        assert_eq!(count()?, (1, 14), "lost {source:?} history");
        assert_eq!(cursor()?, before);
    }
    assert_eq!(status, success, "{source:?} {sql}");
    let b = fingerprint()?;
    assert_eq!(a != b, success);
    if !args.contains(&"--rebuild") {
        assert_eq!(count()?, (2, 28));
        assert!(run("private-b", &[])?);
        assert_eq!(count()?, (2, 28));
        assert_eq!(b, fingerprint()?);
        assert!(run("private-a", &[])?);
        assert_eq!(a, fingerprint()?);
        assert_eq!(count()?, (2, 28));
    } else {
        assert_eq!(count()?, (1, 14));
    }
    Ok(())
}

#[test]
fn rebuilt_opencode_must_replay_the_event_instead_of_just_its_id() -> Result<()> {
    for field in ["tokens", "time"] {
        switch_input(
            SourceKind::Opencode,
            &format!("UPDATE message SET data=json_remove(data,'$.{field}')"),
            &["--rebuild"],
            false,
        )?;
    }
    Ok(())
}

#[test]
fn rebuilt_opencode_keeps_the_parsers_implicit_assistant_role() -> Result<()> {
    for expr in [
        "json_remove(data,'$.role')",
        "json_set(data,'$.role','   ')",
    ] {
        switch_input(
            SourceKind::Opencode,
            &format!("UPDATE message SET data={expr}"),
            &["--rebuild"],
            true,
        )?;
    }
    Ok(())
}

#[test]
fn rebuilt_zcode_must_replay_a_nonempty_event_with_valid_time() -> Result<()> {
    for change in ["input_tokens=0", "started_at=9223372036854775807"] {
        switch_input(
            SourceKind::Zcode,
            &format!("UPDATE model_usage SET {change}"),
            &["--rebuild"],
            false,
        )?;
    }
    Ok(())
}

#[test]
fn rebuilt_zcode_checks_skipped_rows_before_resetting_the_ledger() -> Result<()> {
    switch_input(
        SourceKind::Zcode,
        "INSERT INTO model_usage(id,completed_at,status) VALUES (x'ff',1767312000001,'error')",
        &["--rebuild"],
        false,
    )
}

#[test]
fn bounded_rebuild_cannot_discard_opencode_history_outside_its_window() -> Result<()> {
    switch_input(
        SourceKind::Opencode,
        "",
        &["--rebuild", "--recent-days", "1"],
        false,
    )
}

#[test]
fn bounded_rebuild_cannot_discard_zcode_history_outside_its_window() -> Result<()> {
    switch_input(
        SourceKind::Zcode,
        "",
        &["--rebuild", "--recent-days", "1"],
        false,
    )
}

#[test]
fn bounded_zcode_replay_checks_skipped_rows_only_in_its_own_window() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let db = fixture.home.join("cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap())?;
    let seed = rusqlite::Connection::open(db)?;
    seed.execute_batch(ZCODE)?;
    seed.execute_batch(
        "UPDATE model_usage SET started_at=unixepoch()*1000, completed_at=unixepoch()*1000",
    )?;
    let mut cmd = isolated_sync(&fixture);
    cmd.env("ZCODE_HOME", &fixture.home)
        .args(["--source", "zcode"]);
    assert!(cmd.output()?.status.success());
    seed.execute_batch(
        "INSERT INTO model_usage(id,completed_at,status) VALUES (x'ff',1000,'error')",
    )?;
    assert!(
        cmd.args(["--rebuild", "--recent-days", "1"])
            .output()?
            .status
            .success()
    );
    let store = Store::new(&fixture.paths)?;
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Zcode)?,
        1
    );
    Ok(())
}

#[test]
fn changing_opencode_inputs_rescans_older_rows_even_with_a_matching_anchor() -> Result<()> {
    switch_input(
        SourceKind::Opencode,
        "INSERT INTO message SELECT 'older',session_id,time_created-1,data FROM message",
        &[],
        true,
    )
}

#[test]
fn changing_zcode_inputs_rescans_older_rows_even_with_a_matching_anchor() -> Result<()> {
    switch_input(
        SourceKind::Zcode,
        "INSERT INTO model_usage VALUES ('older','s','gpt-5',1767311999999,1767311999999,14,0,0,0,0,NULL,'completed')",
        &[],
        true,
    )
}
