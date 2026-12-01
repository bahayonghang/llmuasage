use super::{source_history_snapshot, *};
use crate::{Fixture as GrokFixture, assert_grok_totals, grok_turn_usage_line};

fn turns(count: usize, total: i64) -> String {
    (1..=count)
        .map(|turn| {
            grok_turn_usage_line(
                &format!("p{turn}"),
                1_700_000_000_000 + turn as i64 * 1000,
                &format!(r#"{{"inputTokens":10,"outputTokens":5,"totalTokens":{total}}}"#),
            )
        })
        .collect()
}

fn context_turns(count: i64, start: i64) -> String {
    (1..=count).map(|turn| {
        let record = serde_json::json!({"params":{"update":{"sessionUpdate":"user_message_chunk"},
            "_meta":{"agentTimestampMs":start+turn*1_000, "totalTokens":15*turn}}});
        format!("{record}\n")
    }).collect()
}

#[tokio::test]
async fn grok_rebuild_requires_coverage_of_context_only_history() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let start = 1_700_000_000_000;
    let original = context_turns(34, start);
    let dir = fixture.seed_grok("old", &original, None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 34, 510)?;
    store.set_meta_value("token_accounting_version.grok", "3")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    options.rebuild = true;
    let mirrored = original
        .lines()
        .map(|estimate| format!("{estimate}\n{}", turns(1, 15)))
        .collect::<String>();
    for incomplete in [
        context_turns(1, start),
        mirrored,
        format!("{original}{}", turns(1, 15)),
    ] {
        fs::write(dir.join("updates.jsonl"), incomplete)?;
        commands::sync::run_once_with_options(&app, &store, 0, &options, None)
            .await
            .expect_err("each stored context turn needs coverage");
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(3));
    }
    // The completions are timestamped at the observed context turns.
    let mut mixed = String::new();
    for (estimate, completion) in original.lines().zip(turns(34, 15).lines()) {
        mixed.push_str(&format!("{estimate}\n{completion}\n"));
    }
    fs::write(dir.join("updates.jsonl"), mixed)?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 34, 510)?;
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(4));
    Ok(())
}

#[tokio::test]
async fn grok_bounded_sync_cannot_add_precise_usage_to_stored_context() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let start = chrono::Utc::now().timestamp_millis() - 60_000;
    let original = context_turns(1, start);
    let dir = fixture.seed_grok("recent", &original, None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 1, 15)?;
    let complete = grok_turn_usage_line(
        "p",
        start + 1_000,
        r#"{"inputTokens":5,"outputTokens":2,"totalTokens":7}"#,
    );
    fs::write(dir.join("updates.jsonl"), format!("{original}{complete}"))?;
    options.recent_days = Some(7);
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 1, 15)?;
    options.recent_days = None;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 1, 7)?;
    Ok(())
}

#[tokio::test]
async fn empty_grok_ledger_cannot_replace_context_history() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let dir = fixture.seed_grok("context", &context_turns(1, 1_700_000_000_000), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    for count in [
        None,
        Some(serde_json::json!(-1)),
        Some(serde_json::json!("0")),
        Some(serde_json::json!(0)),
    ] {
        let mut empty =
            serde_json::json!({"sessionId":"context", "turns":[], "session":{"totalTokens":0}});
        if let Some(value) = count {
            empty["session"]["turnCount"] = value;
        }
        fs::write(dir.join("usage.json"), serde_json::to_vec(&empty)?)?;
        let result = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
        let expected = if empty["session"]["turnCount"].as_u64() == Some(0) {
            "grok_previous_turn_missing_or_changed"
        } else {
            "grok_ledger_turn_count"
        };
        assert!(
            result.sources[0]
                .parse_issues
                .samples
                .iter()
                .any(|issue| issue.reason == expected),
            "{empty}"
        );
        assert_grok_totals(&app.paths.db_path, 1, 15)?;
    }
    Ok(())
}

#[tokio::test]
async fn grok_rebuild_needs_the_observed_context_before_its_completion() -> Result<()> {
    let time = 1_700_000_010_000_i64;
    for update in [
        serde_json::json!({}),
        serde_json::json!({"sessionUpdate":"user_message_chunk"}),
    ] {
        let fixture = GrokFixture::new()?;
        let context = format!(
            "{}\n",
            serde_json::json!({"params":{"update":update,"_meta":{"totalTokens":100,"agentTimestampMs":time}}})
        );
        let dir = fixture.seed_grok("old", &context, None, None)?;
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let mut options = commands::sync::SyncRunOptions {
            source: Some(SourceKind::Grok),
            ..Default::default()
        };
        commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
        store.set_meta_value("token_accounting_version.grok", "3")?;
        assert_grok_totals(&app.paths.db_path, 1, 100)?;
        let old = source_history_snapshot(&store, SourceKind::Grok)?;
        options.rebuild = true;
        let completion = |stamp| {
            grok_turn_usage_line(
                "p",
                stamp,
                r#"{"inputTokens":10,"outputTokens":5,"totalTokens":15}"#,
            )
        };
        let earlier = completion(time - 10_000);
        let same_time = completion(time);
        for stream in [
            format!("{earlier}{context}"),
            format!("{same_time}{context}"),
            format!("{context}{earlier}"),
            format!("{same_time}{context}{same_time}"),
        ] {
            fs::write(dir.join("updates.jsonl"), stream)?;
            commands::sync::run_once_with_options(&app, &store, 0, &options, None)
                .await
                .expect_err("a future context cannot own an earlier record");
            assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
            assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(3));
        }
        fs::write(
            dir.join("updates.jsonl"),
            format!("{context}{}", completion(time + 1)),
        )?;
        commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
        assert_grok_totals(&app.paths.db_path, 1, 15)?;
    }
    Ok(())
}

#[tokio::test]
async fn grok_rebuild_can_extend_a_reproduced_context_turn() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let start = 1_700_000_010_000;
    let old = context_turns(1, start);
    let dir = fixture.seed_grok("old", &old, None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "3")?;
    options.rebuild = true;
    let tail = format!(
        r#"{{"params":{{"update":{{"sessionUpdate":"agent_message_chunk"}},"_meta":{{"totalTokens":150,"agentTimestampMs":{}}}}}}}"#,
        start + 8_000
    ) + "\n";
    fs::write(dir.join("updates.jsonl"), &tail)?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .expect_err("a new maximum is insufficient");
    assert_grok_totals(&app.paths.db_path, 1, 15)?;
    fs::write(dir.join("updates.jsonl"), format!("{old}{tail}"))?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 1, 150)?;
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(4));
    Ok(())
}

#[tokio::test]
async fn grok_first_window_keeps_full_replay_available() -> Result<()> {
    for initial_version in [None, Some(3)] {
        let fixture = GrokFixture::new()?;
        let start = chrono::Utc::now().timestamp_millis() - 60_000;
        let recent = grok_turn_usage_line(
            "recent",
            start,
            r#"{"inputTokens":5,"outputTokens":2,"totalTokens":7}"#,
        );
        fixture.seed_grok("combined", &format!("{}{recent}", turns(1, 15)), None, None)?;
        let app = AppContext::discover()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        if initial_version.is_some() {
            store.set_meta_value("token_accounting_version.grok", "3")?;
        }
        let options = commands::sync::SyncRunOptions {
            source: Some(SourceKind::Grok),
            ..Default::default()
        };
        let window = commands::sync::SyncRunOptions {
            source: options.source,
            rebuild: true,
            recent_days: Some(7),
            ..Default::default()
        };
        commands::sync::run_once_with_options(&app, &store, 0, &window, None).await?;
        assert_grok_totals(&app.paths.db_path, 1, 7)?;
        assert_eq!(
            store.token_accounting_version(SourceKind::Grok)?,
            initial_version
        );
        commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
        assert_grok_totals(&app.paths.db_path, 2, 22)?;
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(4));
        store.set_meta_value("token_accounting_version.grok", "3")?;
        let old = source_history_snapshot(&store, SourceKind::Grok)?;
        commands::sync::run_once_with_options(&app, &store, 0, &window, None)
            .await
            .expect_err("the stale nonempty profile needs a full migration");
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert!(store.has_legacy_token_accounting(SourceKind::Grok)?);
        store.clear_token_accounting_version(SourceKind::Grok)?;
        assert!(store.has_legacy_token_accounting(SourceKind::Grok)?);
    }
    Ok(())
}

#[tokio::test]
async fn damaged_grok_input_cannot_replace_34_old_rows() -> Result<()> {
    let fixture = GrokFixture::new()?;
    fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 34, 510)?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    fixture.seed_codex("rollout-other.jsonl", 17, "2026-04-22T00:00:00Z")?;
    let codex = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Codex),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &codex, None).await?;
    let other = source_history_snapshot(&store, SourceKind::Codex)?;
    fixture.append_grok_updates("old", "broken json\n")?;
    let rebuild = commands::sync::SyncRunOptions {
        rebuild: true,
        ..options
    };
    let error = commands::sync::run_once_with_options(&app, &store, 0, &rebuild, None)
        .await
        .expect_err("reject damaged Grok replay");
    assert!(error.to_string().contains("Grok"), "{error}");
    let full = commands::sync::SyncRunOptions {
        source: None,
        ..rebuild
    };
    let error = commands::sync::run_once_with_options(&app, &store, 0, &full, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Grok"), "{error}");
    assert_eq!(source_history_snapshot(&store, SourceKind::Codex)?, other);
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
    Ok(())
}

#[tokio::test]
async fn grok_rebuild_rechecks_files_before_publishing() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let dir = fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    options.rebuild = true;
    for cancel_instead in [false, true] {
        let (mut tx, mut rx) = tokio::sync::mpsc::channel(64);
        let cancel = CancellationToken::new();
        let alter = async {
            while let Some(event) = rx.recv().await {
                if matches!(
                    event,
                    SyncEvent::SourceStarted {
                        source: SourceKind::Grok,
                        ..
                    }
                ) {
                    if cancel_instead {
                        cancel.cancel();
                    } else {
                        fs::write(dir.join("updates.jsonl"), turns(34, 25))?;
                    }
                    return Ok::<_, anyhow::Error>(());
                }
            }
            anyhow::bail!("Grok did not stage its inputs")
        };
        let sync =
            commands::sync::run_once_with_cancel(&app, &store, 0, &options, Some(&mut tx), &cancel);
        let (altered, outcome) = tokio::join!(biased; alter, sync);
        altered?;
        assert!(
            outcome.is_err() || cancel.is_cancelled(),
            "accepted invalidated snapshot"
        );
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
    }
    Ok(())
}

#[tokio::test]
async fn missing_grok_root_is_diagnosed_without_certifying_or_changing_history() -> Result<()> {
    let fixture = GrokFixture::new()?;
    fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    let command = "llmusage sync --rebuild --source grok";
    let current_inputs = crate::test_process::llmusage_command()
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .args(["sync", "--source", "grok"])
        .output()?;
    let stdout = String::from_utf8(current_inputs.stdout)?;
    assert!(current_inputs.status.success(), "{stdout}");
    assert_eq!(
        stdout.lines().filter(|line| line.trim() == command).count(),
        1,
        "{stdout}"
    );
    assert!(!stdout.contains("GROK_HOME"), "{stdout}");
    fs::rename(fixture.home.join(".grok"), fixture.home.join("saved-grok"))?;
    fixture.seed_codex("rollout-test.jsonl", 42, "2026-04-22T00:00:00Z")?;
    for marker in [None, Some(2)] {
        match marker {
            None => store.clear_token_accounting_version(SourceKind::Grok)?,
            Some(v) => store.set_meta_value("token_accounting_version.grok", &v.to_string())?,
        }
        let old = source_history_snapshot(&store, SourceKind::Grok)?;
        for extra in [None, Some("--recent-days=7")] {
            let mut cmd = crate::test_process::llmusage_command();
            cmd.env("LLMUSAGE_PRICING_REFRESH", "off").arg("sync");
            cmd.args(extra);
            let run = cmd.output()?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(run.status.success(), "{text}");
            for fact in [
                "34",
                "GROK_HOME",
                "~/.grok/sessions",
                "--rebuild --source grok",
            ] {
                assert!(text.contains(fact), "missing {fact}: {text}");
            }
            assert!(text.find("GROK_HOME") < text.find(command), "{text}");
            assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
            assert_eq!(store.token_accounting_version(SourceKind::Grok)?, marker);
        }
        assert_eq!(
            store.host_source_event_count("local", SourceKind::Codex)?,
            1
        );
        options.rebuild = true;
        for source in [None, Some(SourceKind::Grok)] {
            options.source = source;
            let err = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("GROK_HOME"), "{err}");
            assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
            assert_eq!(store.token_accounting_version(SourceKind::Grok)?, marker);
        }
    }
    options.allow_lossy_rebuild = true;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 0, 0)?;
    assert_eq!(
        store.token_accounting_version(SourceKind::Grok)?,
        Some(expected_token_accounting_version(SourceKind::Grok))
    );
    Ok(())
}

#[tokio::test]
async fn grok_commit_failure_rolls_back_then_full_rebuild_replays_local_inputs() -> Result<()> {
    let fixture = GrokFixture::new()?;
    fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    store.set_meta_value("token_accounting_version.devbox.grok", "1")?;
    let conn = store.open_connection()?;
    conn.execute_batch("
        INSERT INTO usage_event_raw SELECT event_key, '{}', created_at FROM usage_event WHERE source='grok';
        INSERT INTO usage_turn(turn_key,source,primary_model,started_at,category,input_tokens,output_tokens,total_tokens,created_at)
          VALUES ('old-turn','grok','grok','2025-01-01','tooling',1,1,2,'2025-01-01');
        INSERT INTO usage_tool_call(tool_call_key,turn_key,event_key,source,occurred_at,tool_name,tool_kind,created_at)
          VALUES ('old-tool','old-turn','local:grok:old:usage:p1','grok','2025-01-01','read','builtin','2025-01-01');
        INSERT INTO usage_event(host_id,event_key,source,model,event_at,hour_start,project_hash,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
          VALUES ('devbox','devbox:grok:old','grok','remote','2025-01-01','2025-01-01','',8,0,0,2,0,10,'2025-01-01');
        CREATE TABLE fixture_parent (id INTEGER PRIMARY KEY);
        CREATE TABLE fixture_child (id INTEGER REFERENCES fixture_parent(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER reject_grok_commit AFTER UPDATE ON meta WHEN NEW.key='token_accounting_version.grok'
           BEGIN INSERT INTO fixture_child VALUES (1); END;")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    fixture.seed_grok("old", &turns(35, 15), None, None)?;
    options.rebuild = true;
    for source in [Some(SourceKind::Grok), None] {
        options.source = source;
        let error = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("FOREIGN KEY constraint failed"),
            "{error}"
        );
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
    }
    conn.execute("DROP TRIGGER reject_grok_commit", [])?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Grok)?,
        35
    );
    assert_eq!(
        store.host_source_event_count("devbox", SourceKind::Grok)?,
        1
    );
    for table in ["usage_event", "usage_bucket_30m"] {
        assert_eq!(
            conn.query_row(
                &format!(
                    "SELECT SUM(total_tokens) FROM {table} WHERE source='grok' AND host_id='local'"
                ),
                [],
                |row| row.get::<_, i64>(0)
            )?,
            525
        );
    }
    assert_eq!(
        store.token_accounting_version_for_host("devbox", SourceKind::Grok)?,
        Some(1)
    );
    assert_eq!(
        store.token_accounting_version(SourceKind::Grok)?,
        Some(expected_token_accounting_version(SourceKind::Grok))
    );
    options.rebuild = false;
    options.source = Some(SourceKind::Grok);
    let summary = commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_eq!(
        (
            summary.sources[0].changed_files,
            summary.sources[0].events_inserted
        ),
        (0, 0)
    );
    Ok(())
}

#[tokio::test]
async fn grok_rebuild_rejects_incomplete_present_inputs_even_with_loss_consent() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let dir = fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    options.rebuild = true;
    options.allow_lossy_rebuild = true;
    for (name, content) in [
        ("events.jsonl", "not json\n"),
        ("summary.json", "[]"),
        ("updates.jsonl", "{\"partial\":"),
    ] {
        fs::write(dir.join(name), content)?;
        let err = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
            .await
            .expect_err("corrupt file cannot be waived");
        assert!(err.to_string().contains("Grok"), "{err}");
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
        fs::remove_file(dir.join(name))?;
    }
    fixture.seed_grok("old", &turns(10, 100), None, None)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("updates.jsonl"))?;
        let err = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Grok"), "{err}");
        assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
        assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
        drop(locked);
    }
    options.recent_days = Some(7);
    let err = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("--recent-days"), "{err}");
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
    Ok(())
}

#[tokio::test]
async fn grok_rebuild_checks_legacy_turn_identities_before_certification() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let full = turns(34, 15);
    fixture.seed_grok("old", &full, None, None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    let conn = store.open_connection()?;
    for i in 1..=34 {
        let v3 = format!("local:grok:old:usage:p{i}");
        assert_eq!(
            conn.execute(
                "UPDATE usage_event SET event_key=?1 WHERE event_key=?2",
                [&v3, &format!("{v3}:{}", 1_700_000_000_000_i64 + i * 1000)]
            )?,
            1
        );
    }
    store.set_meta_value("token_accounting_version.grok", "3")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    fixture.seed_grok("old", &turns(33, 15), None, None)?;
    options.rebuild = true;
    let error = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .expect_err("truncated but valid input discarded one historical turn");
    assert!(error.to_string().contains("Grok"), "{error}");
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(3));
    fixture.seed_grok("old", &full, None, None)?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 34, 510)?;
    assert_eq!(
        store.token_accounting_version(SourceKind::Grok)?,
        Some(expected_token_accounting_version(SourceKind::Grok))
    );
    Ok(())
}

#[tokio::test]
async fn missing_grok_sidecar_cannot_waive_truncated_completions() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let dir = fixture.seed_grok("old", &turns(34, 15), None, Some("{}"))?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "2")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    fs::remove_file(dir.join("signals.json"))?;
    fs::write(dir.join("updates.jsonl"), turns(32, 15))?;
    options.rebuild = true;
    options.allow_lossy_rebuild = true;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .expect_err("the missing metadata cannot explain two missing completions");
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(2));
    fs::write(dir.join("updates.jsonl"), turns(34, 15))?;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 34, 510)?;
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, Some(4));
    Ok(())
}

#[tokio::test]
async fn grok_correct_root_restores_coverage_and_loss_consent_replays_remaining_inputs()
-> Result<()> {
    let fixture = GrokFixture::new()?;
    let original = fixture.seed_grok("old", &turns(34, 15), Some("{}"), None)?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let mut options = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    store.set_meta_value("token_accounting_version.grok", "3")?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    let alternate = fixture.home.join("alternate-grok");
    fixture.seed_grok_under(&alternate, "other", &turns(1, 20), None, None)?;
    unsafe {
        std::env::set_var("GROK_HOME", &alternate);
    }
    options.rebuild = true;
    let error = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("outside=2"), "{error}");
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    unsafe {
        std::env::remove_var("GROK_HOME");
    }
    fs::remove_file(original.join("updates.jsonl"))?;
    fixture.seed_grok("survivor", &turns(2, 20), None, None)?;
    let error = commands::sync::run_once_with_options(&app, &store, 0, &options, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("missing=1"), "{error}");
    assert_eq!(source_history_snapshot(&store, SourceKind::Grok)?, old);
    options.allow_lossy_rebuild = true;
    commands::sync::run_once_with_options(&app, &store, 0, &options, None).await?;
    assert_grok_totals(&app.paths.db_path, 2, 40)?;
    assert_eq!(
        store.token_accounting_version(SourceKind::Grok)?,
        Some(expected_token_accounting_version(SourceKind::Grok))
    );
    Ok(())
}

#[tokio::test]
async fn bounded_full_rebuild_keeps_current_grok_history_and_syncs_other_sources() -> Result<()> {
    let fixture = GrokFixture::new()?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let now = chrono::Utc::now();
    fixture.seed_codex("rollout-recent.jsonl", 42, &now.to_rfc3339())?;
    let window = commands::sync::SyncRunOptions {
        rebuild: true,
        recent_days: Some(7),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &window, None).await?;
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Codex)?,
        1
    );
    assert_eq!(store.token_accounting_version(SourceKind::Grok)?, None);
    fixture.seed_grok("old", &turns(34, 15), None, None)?;
    let grok = commands::sync::SyncRunOptions {
        source: Some(SourceKind::Grok),
        ..Default::default()
    };
    commands::sync::run_once_with_options(&app, &store, 0, &grok, None).await?;
    let old = source_history_snapshot(&store, SourceKind::Grok)?;
    let recent = grok_turn_usage_line(
        "today",
        now.timestamp_millis(),
        r#"{"inputTokens":10,"outputTokens":5,"totalTokens":15}"#,
    );
    fixture.append_grok_updates("old", &recent)?;
    commands::sync::run_once_with_options(&app, &store, 0, &window, None).await?;
    assert_grok_totals(&app.paths.db_path, 35, 525)?;
    assert_eq!(
        source_history_snapshot(&store, SourceKind::Grok)?.cursors,
        old.cursors
    );
    assert_eq!(
        store.token_accounting_version(SourceKind::Grok)?,
        Some(expected_token_accounting_version(SourceKind::Grok))
    );
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Codex)?,
        1
    );
    Ok(())
}
