use super::super::*;

fn seed_opencode_v2(
    fixture: &Fixture,
    id: &str,
    created: i64,
    data: &serde_json::Value,
) -> Result<()> {
    let conn = Connection::open(fixture.opencode_home.join("opencode.db"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project(id TEXT PRIMARY KEY, worktree TEXT);
         CREATE TABLE IF NOT EXISTS session_v2(id TEXT PRIMARY KEY, project_id TEXT);
         CREATE TABLE IF NOT EXISTS session_message(
            id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER,
            time_created INTEGER, time_updated INTEGER, data TEXT
         );
         INSERT OR IGNORE INTO project VALUES ('project-v2', NULL);
         INSERT OR IGNORE INTO session_v2 VALUES ('session-v2', 'project-v2');",
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO session_message VALUES (?1, 'session-v2', 'assistant', 1, ?2, ?2, ?3)",
        rusqlite::params![id, created, data.to_string()],
    )?;
    Ok(())
}

fn opencode_v2_message(created: i64, completed: Option<i64>, input: i64) -> serde_json::Value {
    let mut data = serde_json::json!({
        "model": {"id": "fixture-model", "providerID": "fixture-provider"},
        "time": {"created": created},
        "tokens": {"input": input, "output": 30, "reasoning": 7,
                   "cache": {"read": 20, "write": 40}},
        "content": []
    });
    if let Some(completed) = completed {
        data["time"]["completed"] = completed.into();
    }
    data
}

#[tokio::test]
async fn opencode_v2_imports_completed_usage_model_inline_tools_and_raw_archive() -> Result<()> {
    let fixture = Fixture::new()?;
    let created = 1776823200000;
    let completed = created + 500;
    let mut data = opencode_v2_message(created, Some(completed), 100);
    data["content"] = serde_json::json!([
        {"type": "tool", "id": "tool-shell", "name": "shell", "executed": false,
         "state": {"status": "completed", "input": {"command": "private-command"}},
         "time": {"created": created + 10, "completed": created + 20}},
        {"type": "tool", "id": "tool-skill", "name": "skill", "executed": false,
         "state": {"status": "completed", "input": {"id": "fixture-skill"}},
         "time": {"created": created + 30, "completed": created + 40}}
    ]);
    seed_opencode_v2(&fixture, "msg-v2", created, &data)?;
    let source_before = fs::read(fixture.opencode_home.join("opencode.db"))?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap_with(llmusage::store::BootstrapOptions::default().with_raw_archive(true))?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    let first = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(first.total_inserted, 1);
    let conn = store.open_connection()?;
    let row = conn.query_row(
        "SELECT model, input_tokens, output_tokens, reasoning_output_tokens,
                cache_read_tokens, cache_creation_tokens, total_tokens, event_at
         FROM usage_event WHERE event_key = 'local:opencode:msg-v2'",
        [],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        },
    )?;
    assert_eq!(row.0, "fixture-model");
    assert_eq!(
        (row.1, row.2, row.3, row.4, row.5, row.6),
        (100, 30, 7, 20, 40, 190)
    );
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(&row.7)?.timestamp_millis(),
        completed
    );
    let tools = conn.prepare(
        "SELECT tool_name, tool_kind, event_key, session_id, safe_preview FROM usage_tool_call ORDER BY tool_name",
    )?.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
        row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?)))?
      .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(tools.len(), 2);
    assert_eq!((&*tools[0].0, &*tools[0].1), ("fixture-skill", "skill"));
    assert_eq!((&*tools[1].0, &*tools[1].1), ("shell", "bash"));
    for tool in tools {
        assert_eq!(tool.2, "local:opencode:msg-v2");
        assert_eq!(tool.3, "session-v2");
        assert_eq!(tool.4, None);
    }
    let raw: String =
        conn.query_row("SELECT raw_json FROM usage_event_raw", [], |row| row.get(0))?;
    let raw: serde_json::Value = serde_json::from_str(&raw)?;
    assert_eq!(raw["time_created"], created);
    assert_eq!(raw["data"]["time"]["completed"], completed);
    let cursor = store.cursors().load_opencode_cursor("local")?;
    assert_eq!(cursor.last_time_created, completed);
    let second = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(second.total_seen, 0);
    assert_eq!(second.total_inserted, 0);
    assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 2);
    assert_eq!(
        fs::read(fixture.opencode_home.join("opencode.db"))?,
        source_before
    );
    fixture.restore_env();
    Ok(())
}

#[tokio::test]
async fn opencode_v2_defers_streaming_usage_and_recovers_lower_id_at_completion_boundary()
-> Result<()> {
    let fixture = Fixture::new()?;
    let created = 1776823200000;
    seed_opencode_v2(
        &fixture,
        "msg-a",
        created,
        &opencode_v2_message(created, None, 1),
    )?;
    seed_opencode_v2(
        &fixture,
        "msg-z",
        created + 100,
        &opencode_v2_message(created + 100, Some(created + 500), 2),
    )?;
    seed_opencode_v2(
        &fixture,
        "user-row",
        created,
        &opencode_v2_message(created, Some(created + 500), 999),
    )?;
    Connection::open(fixture.opencode_home.join("opencode.db"))?.execute(
        "UPDATE session_message SET type = 'user' WHERE id = 'user-row'",
        [],
    )?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    let first = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(first.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![92]
    );
    seed_opencode_v2(
        &fixture,
        "msg-a",
        created,
        &opencode_v2_message(created, Some(created + 500), 100),
    )?;
    let second = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(second.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![190, 92]
    );
    let cursor = store.cursors().load_opencode_cursor("local")?;
    assert_eq!(cursor.last_processed_ids.len(), 2);
    let third = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(third.total_seen, 0);
    assert_eq!(third.sources[0].changed_files, 0);
    fixture.restore_env();
    Ok(())
}

#[tokio::test]
async fn opencode_v2_replaces_legacy_cursor_without_deleting_history() -> Result<()> {
    let fixture = Fixture::new()?;
    let created = 1776823200000;
    fixture.seed_opencode("legacy-message", created, 11)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    Connection::open(fixture.opencode_home.join("opencode.db"))?
        .execute_batch("DROP TABLE message; DROP TABLE session;")?;
    seed_opencode_v2(
        &fixture,
        "v2-message",
        created - 1000,
        &opencode_v2_message(created - 1000, Some(created - 500), 100),
    )?;
    let upgraded = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(upgraded.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![190, 11]
    );
    assert_eq!(
        store
            .cursors()
            .load_opencode_cursor("local")?
            .last_time_created,
        created - 500
    );
    fixture.restore_env();
    Ok(())
}

#[tokio::test]
async fn opencode_v2_recent_window_uses_completion_and_preserves_cursor() -> Result<()> {
    let fixture = Fixture::new()?;
    let now = chrono::Utc::now().timestamp_millis();
    let old = now - chrono::Duration::days(90).num_milliseconds();
    let recent = now - chrono::Duration::days(1).num_milliseconds();
    seed_opencode_v2(
        &fixture,
        "old",
        old,
        &opencode_v2_message(old, Some(old + 100), 11),
    )?;
    seed_opencode_v2(
        &fixture,
        "recent",
        old,
        &opencode_v2_message(old, Some(recent), 22),
    )?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let bounded = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        recent_days: Some(30),
        ..Default::default()
    };
    let first = commands::sync::run_once_with_options(&app, &store, 0, &bounded, None).await?;
    assert_eq!(first.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![112]
    );
    assert_eq!(
        store
            .cursors()
            .load_opencode_cursor("local")?
            .last_time_created,
        0
    );
    let full = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    let second = commands::sync::run_once_with_options(&app, &store, 0, &full, None).await?;
    assert_eq!(second.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![101, 112]
    );
    assert_eq!(
        store
            .cursors()
            .load_opencode_cursor("local")?
            .last_time_created,
        recent
    );
    let raw_count: i64 =
        store
            .open_connection()?
            .query_row("SELECT COUNT(*) FROM usage_event_raw", [], |row| row.get(0))?;
    assert_eq!(raw_count, 0);
    fixture.restore_env();
    Ok(())
}

#[tokio::test]
async fn opencode_v2_pages_equal_completion_times_without_duplicates() -> Result<()> {
    let fixture = Fixture::new()?;
    let created = 1776823200000;
    let data = opencode_v2_message(created, Some(created + 500), 1);
    seed_opencode_v2(&fixture, "msg-0000", created, &data)?;
    let mut conn = Connection::open(fixture.opencode_home.join("opencode.db"))?;
    let tx = conn.transaction()?;
    for i in 1..1002 {
        tx.execute(
            "INSERT INTO session_message VALUES (?1, 'session-v2', 'assistant', ?2, ?3, ?3, ?4)",
            rusqlite::params![format!("msg-{i:04}"), i, created, data.to_string()],
        )?;
    }
    tx.commit()?;
    drop(conn);
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    let observed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hook_count = std::sync::Arc::clone(&observed);
    let _guard = llmusage::store::set_after_commit_shard_hook(move |store, shard| {
        if shard.source == SourceKind::Opencode && !shard.events.is_empty() {
            let committed = shard
                .opencode_cursor
                .as_deref()
                .expect("event and cursor share a shard");
            let loaded = store
                .cursors()
                .load_opencode_cursor("local")
                .expect("committed cursor");
            assert_eq!(loaded.last_time_created, committed.last_time_created);
            assert_eq!(loaded.last_processed_ids, committed.last_processed_ids);
            hook_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    let first = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(first.total_inserted, 1002);
    assert_eq!(observed.load(std::sync::atomic::Ordering::SeqCst), 2);
    let second = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(second.total_seen, 0);
    assert_eq!(usage_event_count(&app.paths.db_path)?, 1002);
    fixture.restore_env();
    Ok(())
}

#[tokio::test]
async fn opencode_empty_db_keeps_history_cursor_and_healthy_source_sync() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("history", 1776823200000, 11)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Opencode),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    let before = serde_json::to_value(store.cursors().load_opencode_cursor("local")?)?;
    let path = fixture.opencode_home.join("opencode.db");
    fs::remove_file(&path)?;
    drop(Connection::open(&path)?);
    fixture.seed_claude("healthy.jsonl", 22, "2026-04-22T02:00:00Z")?;
    let result =
        commands::sync::run_once_with_options(&app, &store, 0, &Default::default(), None).await?;
    let stats = result
        .sources
        .iter()
        .find(|s| s.source == SourceKind::Opencode)
        .unwrap();
    assert!(!stats.absent);
    assert_eq!(
        stats.last_error.as_deref(),
        Some("OpenCode SQLite DB is not initialized (no application tables)")
    );
    assert_eq!(result.total_inserted, 1);
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Claude)?,
        vec![22]
    );
    assert_eq!(
        source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
        vec![11]
    );
    assert_eq!(
        serde_json::to_value(store.cursors().load_opencode_cursor("local")?)?,
        before
    );
    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_high_water_handles_same_timestamp_ids() -> Result<()> {
    /*
     * ========================================================================
     * 步骤5：验证 OpenCode 同时间戳多主键续跑
     * ========================================================================
     * 目标：
     * 1) 首次 sync 导入第一条 assistant 记录
     * 2) 第二次插入同 time_created 但更大 id 的记录
     * 3) 第三次空跑不重复导入
     */
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let first = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(first.sources[0].events_seen, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);

        fixture.seed_opencode("msg-2", 1776823200000, 48)?;
        let second = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(second.sources[0].events_seen, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 2);

        let third = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(third.sources[0].events_seen, 0);
        assert_eq!(third.sources[0].changed_files, 0);
        assert_eq!(third.sources[0].skipped_files, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 2);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_recent_window_preserves_high_waters_and_later_recovers_old_rows() -> Result<()> {
    let fixture = Fixture::new()?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let old_ms = now_ms - chrono::Duration::days(90).num_milliseconds();
    let recent_ms = now_ms - chrono::Duration::days(1).num_milliseconds();
    fixture.seed_opencode("msg-old", old_ms, 11)?;
    fixture.seed_opencode("msg-recent", recent_ms, 22)?;
    fixture.seed_opencode_tool_part(
        "part-old",
        "msg-old",
        "session-1",
        old_ms,
        serde_json::json!({
            "id": "part-old",
            "messageID": "msg-old",
            "sessionID": "session-1",
            "type": "tool",
            "tool": "read",
            "state": { "status": "completed", "input": { "file_path": "/old/sentinel.rs" } }
        }),
    )?;
    fixture.seed_opencode_tool_part(
        "part-recent",
        "msg-recent",
        "session-1",
        recent_ms,
        serde_json::json!({
            "id": "part-recent",
            "messageID": "msg-recent",
            "sessionID": "session-1",
            "type": "tool",
            "tool": "edit",
            "state": { "status": "completed", "input": { "file_path": "/recent/sentinel.rs" } }
        }),
    )?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let bounded = commands::sync::SyncRunOptions {
            source: Some(SourceKind::Opencode),
            recent_days: Some(30),
            ..Default::default()
        };
        commands::sync::run_once_with_options(&app, &store, 0, &bounded, None).await?;

        assert_eq!(
            source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
            vec![22]
        );
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 1);
        let bounded_cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(bounded_cursor.last_time_created, 0);
        assert!(bounded_cursor.last_processed_ids.is_empty());
        assert_eq!(bounded_cursor.last_part_rowid, 0);

        let full = commands::sync::SyncRunOptions {
            source: Some(SourceKind::Opencode),
            ..Default::default()
        };
        commands::sync::run_once_with_options(&app, &store, 0, &full, None).await?;
        assert_eq!(
            source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
            vec![11, 22]
        );
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 2);
        let full_cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(full_cursor.last_time_created, recent_ms);
        assert_eq!(full_cursor.last_processed_ids, vec!["msg-recent"]);
        assert!(full_cursor.last_part_rowid > 0);

        commands::sync::run_once_with_options(&app, &store, 0, &full, None).await?;
        assert_eq!(
            source_token_totals(&app.paths.db_path, SourceKind::Opencode)?,
            vec![11, 22]
        );
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 2);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_part_scan_uses_persisted_high_water() -> Result<()> {
    /*
     * ========================================================================
     * 步骤6：验证 OpenCode part 表工具调用进入 usage_tool_call
     * ========================================================================
     * 目标：
     * 1) message + 两条 tool part（builtin read + MCP）sync 后落 usage_tool_call
     * 2) MCP 工具按 `<server>_<tool>` 归类，mcp_server 正确
     * 3) 重复 sync 幂等（part 全量重扫但 tool_call_key 去重）
     */
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;
    fixture.seed_opencode_tool_part(
        "prt-1",
        "msg-1",
        "session-1",
        1776823200050,
        serde_json::json!({
            "id": "prt-1",
            "messageID": "msg-1",
            "sessionID": "session-1",
            "type": "tool",
            "tool": "read",
            "state": { "status": "completed", "input": { "file_path": "src/lib.rs" } }
        }),
    )?;
    fixture.seed_opencode_tool_part(
        "prt-2",
        "msg-1",
        "session-1",
        1776823200060,
        serde_json::json!({
            "id": "prt-2",
            "messageID": "msg-1",
            "sessionID": "session-1",
            "type": "tool",
            "tool": "context7_query-docs",
            "state": { "status": "completed" }
        }),
    )?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let first = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(first.sources[0].changed_files, 1);
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 2);
        assert_eq!(
            opencode_mcp_servers(&app.paths.db_path)?,
            vec!["context7".to_string()]
        );
        let first_part_rowid = store
            .cursors()
            .load_opencode_cursor("local")?
            .last_part_rowid;
        assert!(first_part_rowid > 0);

        let hot = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(hot.sources[0].changed_files, 0);
        assert_eq!(hot.sources[0].skipped_files, 1);
        assert_eq!(hot.sources[0].bytes_scanned, 0);
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 2);

        fixture.seed_opencode_tool_part(
            "prt-3",
            "msg-1",
            "session-1",
            1776823200070,
            serde_json::json!({
                "id": "prt-3",
                "messageID": "msg-1",
                "sessionID": "session-1",
                "type": "tool",
                "tool": "edit",
                "state": { "status": "completed", "input": { "file_path": "src/main.rs" } }
            }),
        )?;
        let appended = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(appended.sources[0].changed_files, 1);
        assert!(appended.sources[0].bytes_scanned > 0);
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 3);
        assert!(
            store
                .cursors()
                .load_opencode_cursor("local")?
                .last_part_rowid
                > first_part_rowid
        );
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_replaced_db_resets_high_water() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        commands::sync::run(&app).await?;

        let store = Store::new(&app.paths)?;
        let first_cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(first_cursor.last_time_created, 1776823200000);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);

        fixture.replace_opencode_db("msg-replaced", 1776823100000, 48)?;
        commands::sync::run(&app).await?;

        let second_cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(second_cursor.last_time_created, 1776823100000);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 2);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_missing_db_reports_absent_without_failing_sync() -> Result<()> {
    let fixture = Fixture::new()?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;

        let summary = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;

        assert_eq!(summary.sources.len(), 1);
        assert_eq!(summary.total_seen, 0);
        assert_eq!(summary.total_inserted, 0);
        let stats = &summary.sources[0];
        assert_eq!(stats.source, SourceKind::Opencode);
        assert!(stats.absent);
        assert_eq!(stats.last_error.as_deref(), Some("OpenCode SQLite DB 缺失"));
        assert_eq!(stats.events_seen, 0);
        assert_eq!(stats.events_inserted, 0);

        let cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(cursor.sqlite_status, "missing-db");
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_channel_db_without_opencode_home_is_imported() -> Result<()> {
    let fixture = Fixture::new()?;
    unsafe {
        std::env::remove_var("OPENCODE_HOME");
    }
    let channel_db = fixture
        .home
        .join(".local")
        .join("share")
        .join("opencode")
        .join("opencode-stable.db");
    fixture.seed_opencode_at(&channel_db, "msg-stable", 1776823200000, 64)?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;

        let summary = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;

        assert_eq!(summary.total_inserted, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_explicit_db_env_is_imported() -> Result<()> {
    let fixture = Fixture::new()?;
    let explicit_db = fixture
        .home
        .join("custom-opencode")
        .join("opencode-nightly.db");
    fixture.seed_opencode_at(&explicit_db, "msg-nightly", 1776823200000, 64)?;
    unsafe {
        std::env::set_var("OPENCODE_DB", &explicit_db);
    }

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;

        let summary = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;

        assert_eq!(summary.total_inserted, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_source_db_opens_read_only_with_busy_timeout() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;
    let db_path = fixture.opencode_home.join("opencode.db");
    let conn = llmusage::parsers::opencode::open_source_db(&db_path)?;
    let timeout_ms: i64 = conn.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    assert!(
        timeout_ms >= 1000,
        "busy timeout must be at least 1s, got {timeout_ms}"
    );
    assert!(
        conn.execute("CREATE TABLE write_probe(x INTEGER)", [])
            .is_err(),
        "OpenCode source DB must open read-only"
    );
    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_malformed_tool_part_increments_parse_issues() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;
    fixture.seed_opencode_tool_part_raw(
        "prt-bad",
        "msg-1",
        "session-1",
        1776823200050,
        r#"{"type":"tool", not-json"#,
    )?;
    fixture.seed_opencode_tool_part(
        "prt-good",
        "msg-1",
        "session-1",
        1776823200060,
        serde_json::json!({
            "id": "prt-good",
            "messageID": "msg-1",
            "sessionID": "session-1",
            "type": "tool",
            "tool": "read",
            "state": { "status": "completed", "input": { "file_path": "src/lib.rs" } }
        }),
    )?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let first = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(first.sources[0].parse_issues.malformed_lines, 1);
        assert_eq!(
            first.sources[0].parse_issues.samples[0].reason,
            "opencode_tool_json"
        );
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 1);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);

        let second = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(second.sources[0].parse_issues.malformed_lines, 0);
        assert_eq!(usage_tool_call_count(&app.paths.db_path)?, 1);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_shard_commits_cursor_with_events() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let observed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed_for_hook = std::sync::Arc::clone(&observed);
        let _guard = llmusage::store::set_after_commit_shard_hook(move |store, shard| {
            if shard.source != SourceKind::Opencode {
                return;
            }
            if shard.events.is_empty() && shard.tool_calls.is_empty() {
                return;
            }
            observed_for_hook.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let cursor = shard
                .opencode_cursor
                .as_deref()
                .expect("OpenCode events/tool_calls must commit with opencode_cursor");
            let loaded = store
                .cursors()
                .load_opencode_cursor(&shard.host_id)
                .expect("load opencode cursor after commit_shard");
            assert_eq!(loaded.last_time_created, cursor.last_time_created);
            assert_eq!(loaded.last_processed_ids, cursor.last_processed_ids);
        });
        commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert!(
            observed.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "commit_shard hook must observe an OpenCode event/tool shard"
        );
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);
        let cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(cursor.last_time_created, 1776823200000);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}

#[test]
fn opencode_unreadable_db_sets_last_error_without_advancing_cursor() -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_opencode("msg-1", 1776823200000, 64)?;

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        let first_cursor = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(first_cursor.last_time_created, 1776823200000);

        fs::write(
            fixture.opencode_home.join("opencode.db"),
            b"not a sqlite database",
        )?;
        let second = commands::sync::run_once_with_options(
            &app,
            &store,
            0,
            &commands::sync::SyncRunOptions {
                source: Some(SourceKind::Opencode),
                ..Default::default()
            },
            None,
        )
        .await?;
        assert_eq!(
            second.sources[0].last_error.as_deref(),
            Some("OpenCode SQLite DB 打开失败")
        );
        assert!(!second.sources[0].absent);
        let after = store.cursors().load_opencode_cursor("local")?;
        assert_eq!(after.last_time_created, first_cursor.last_time_created);
        assert_eq!(after.last_processed_ids, first_cursor.last_processed_ids);
        assert_eq!(usage_event_count(&app.paths.db_path)?, 1);
        Ok::<_, anyhow::Error>(())
    })?;

    fixture.restore_env();
    Ok(())
}
