use super::*;

#[test]
fn sqlite_worker_lock_is_exclusive() -> Result<()> {
    /*
     * ========================================================================
     * 步骤4：验证 SQLite 租约锁排他
     * ========================================================================
     * 目标：
     * 1) 第一把锁成功拿到
     * 2) 第二次尝试立刻失败
     * 3) 释放后可以再次获取
     */
    let fixture = Fixture::new()?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;

    let first = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Cli)?;
    let holder = store
        .current_worker_lock()?
        .expect("current lock holder should be visible");
    assert_eq!(holder.holder_kind, "cli");
    assert!(holder.holder_pid > 0);
    assert!(holder.acquired_at.contains('T'));
    let second = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Library);
    assert!(matches!(
        second,
        Err(llmusage::LlmusageError::LockBusy { .. })
    ));
    drop(first);
    let third = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Library)?;
    assert_eq!(third.meta().holder_kind, "library");

    fixture.restore_env();
    Ok(())
}

#[test]
fn worker_lock_heartbeat_refreshes_existing_lease() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = AppContext::discover()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;

    let lock = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Cli)?;
    let stale_updated_at = "2000-01-01T00:00:00Z";
    let valid_lease_expires_at = (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
    let conn = Connection::open(&app.paths.db_path)?;
    conn.execute(
        "UPDATE worker_lock SET updated_at = ?1, lease_expires_at = ?2",
        (stale_updated_at, &valid_lease_expires_at),
    )?;
    drop(conn);

    let heartbeat = lock.start_heartbeat(Duration::from_millis(10));
    let mut refreshed = None;
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(20));
        let conn = Connection::open(&app.paths.db_path)?;
        let row = conn.query_row(
            "SELECT updated_at, lease_expires_at FROM worker_lock",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        if row.0 != stale_updated_at && row.1 != valid_lease_expires_at {
            refreshed = Some(row);
            break;
        }
    }
    drop(heartbeat);
    drop(lock);
    assert!(
        refreshed.is_some(),
        "heartbeat should refresh updated_at and lease_expires_at before the lease can expire"
    );

    fixture.restore_env();
    Ok(())
}

#[test]
fn status_renders_lock_holder() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = AppContext::discover()?;
    llmusage::runtime::preferences::write(
        &app.paths.root_dir,
        llmusage::common::i18n::Language::English,
    )?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let _lock = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Cli)?;

    let output = test_process::llmusage_command()
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("status")
        .env("HOME", &fixture.home)
        .env("USERPROFILE", &fixture.home)
        .env("CODEX_HOME", &fixture.codex_home)
        .env("OPENCODE_HOME", &fixture.opencode_home)
        .env("RUST_LOG", "off")
        .output()
        .context("spawn llmusage status subprocess")?;
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("- Worker lock: holder=cli:"));

    fixture.restore_env();
    Ok(())
}

#[test]
fn sync_summary_table_is_stdout_only_without_ansi_or_completion_sentence() -> Result<()> {
    let fixture = Fixture::new()?;
    // Inside the summary's last-7-days window whatever the local timezone.
    let recent = (chrono::Utc::now() - chrono::Duration::hours(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    fixture.seed_codex("rollout-table.jsonl", 1_004, &recent)?;
    let usage = serde_json::json!({
        "timestamp": recent,
        "message": {
            "model": "unpriced-summary-fixture",
            "usage": {
                "input_tokens": 1004,
                "output_tokens": 2_038_572_236_u64,
                "cache_creation_input_tokens": 999_999,
                "cache_read_input_tokens": 999,
            }
        }
    });
    fixture.seed_claude_lines("demo", "summary.jsonl", &[usage.to_string()])?;

    let run_args = |args: &[&str], columns: &str| -> Result<std::process::Output> {
        test_process::llmusage_command()
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(args)
            .env("HOME", &fixture.home)
            .env("USERPROFILE", &fixture.home)
            .env("CODEX_HOME", &fixture.codex_home)
            .env("OPENCODE_HOME", &fixture.opencode_home)
            .env("RUST_LOG", "off")
            .env("COLUMNS", columns)
            .env("LLMUSAGE_PRICING_REFRESH", "off")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("spawn llmusage sync summary subprocess")
    };
    let run = |columns: &str, verbose: bool| {
        if verbose {
            run_args(&["sync", "--verbose"], columns)
        } else {
            run_args(&["sync"], columns)
        }
    };

    assert!(run_args(&["lang", "en"], "120")?.status.success());
    // Wide terminal: both sources parse on the first run.
    let wide = run("120", false)?;
    assert!(wide.status.success(), "{wide:?}");
    let wide_out = String::from_utf8_lossy(&wide.stdout);
    let wide_err = String::from_utf8_lossy(&wide.stderr);
    // stdout carries the usage summary and its one-line pipeline digest.
    assert!(wide_out.contains("Sync finished:"), "stdout={wide_out}");
    assert!(
        wide_out.contains("Usage · last 7 days"),
        "stdout={wide_out}"
    );
    assert!(wide_out.contains("│ codex"), "stdout={wide_out}");
    assert!(wide_out.contains("TOTAL"), "stdout={wide_out}");
    assert!(wide_out.contains("details: --verbose"), "stdout={wide_out}");
    // Non-TTY stdout has no ANSI control sequences.
    assert!(!wide_out.contains('\u{1b}'), "stdout={wide_out}");
    // The legacy standalone totals line is gone (replaced by the TOTAL row).
    assert!(!wide_out.contains("- totals:"), "stdout={wide_out}");
    // Progress stays on stderr: no progress copy leaks onto stdout.
    assert!(!wide_out.contains("导入"), "stdout={wide_out}");
    // The removed per-source completion sentence appears on neither stream.
    assert!(!wide_out.contains("完成，文件"), "stdout={wide_out}");
    assert!(!wide_err.contains("完成，文件"), "stderr={wide_err}");

    // Narrow `--verbose`: the pipeline table and its TOTAL row stay ANSI-free.
    let narrow = run("60", true)?;
    assert!(narrow.status.success(), "{narrow:?}");
    let narrow_out = String::from_utf8_lossy(&narrow.stdout);
    assert!(narrow_out.contains("Sync finished:"), "stdout={narrow_out}");
    assert!(narrow_out.contains("TOTAL"), "stdout={narrow_out}");
    assert!(!narrow_out.contains('\u{1b}'), "stdout={narrow_out}");

    // A repeat sync imports nothing new but still reports the week's usage,
    // and its TOTAL matches `llmusage daily --json` for the same window.
    let repeat = run("200", false)?;
    assert!(repeat.status.success(), "{repeat:?}");
    let repeat_out = String::from_utf8_lossy(&repeat.stdout);
    assert!(repeat_out.contains("0 written"), "stdout={repeat_out}");
    let total_line = repeat_out
        .lines()
        .find(|line| line.contains("TOTAL"))
        .unwrap_or_else(|| panic!("TOTAL row missing: {repeat_out}"));
    let daily = run_args(&["daily", "--json"], "200")?;
    assert!(daily.status.success(), "{daily:?}");
    let daily_json: serde_json::Value = serde_json::from_slice(&daily.stdout)?;
    let cells = |line: &str| -> Vec<String> {
        line.trim_matches('│')
            .split('│')
            .map(|s| s.trim().to_owned())
            .collect()
    };
    for (label, expected) in [
        ("codex", ["1k", "0", "0", "0", "1k"]),
        ("claude", ["1k", "2.04b", "1m", "999", "2.04b"]),
        ("Subtotal", ["2.01k", "2.04b", "1m", "999", "2.04b"]),
    ] {
        let row = repeat_out
            .lines()
            .find(|line| line.starts_with('│') && cells(line)[1] == label);
        assert_eq!(
            &cells(row.unwrap_or_else(|| panic!("{label} missing: {repeat_out}")))[2..7],
            expected
        );
    }
    assert_eq!(
        &cells(total_line)[2..7],
        ["2.01k", "2.04b", "1m", "999", "2.04b"]
    );
    for (field, exact) in [
        ("inputTokens", 2_008),
        ("outputTokens", 2_038_572_236),
        ("cacheCreationTokens", 999_999),
        ("cacheReadTokens", 999),
        ("totalTokens", 2_039_575_242),
    ] {
        assert_eq!(
            daily_json["totals"][field], exact,
            "{field} in {daily_json}"
        );
    }
    let cost = daily_json["totals"]["totalCost"]
        .as_f64()
        .context("daily totals.totalCost")?;
    assert!(
        total_line.contains(&format!("${cost:.2}*")),
        "{total_line} vs {cost}"
    );

    // `--source` narrows the window to that source: codex usage is stored,
    // but an OpenCode-only sync reports none.
    let filtered = run_args(&["sync", "--source", "opencode"], "200")?;
    assert!(filtered.status.success(), "{filtered:?}");
    let filtered_out = String::from_utf8_lossy(&filtered.stdout);
    assert!(
        filtered_out.contains("No usage in the last 7 days."),
        "stdout={filtered_out}"
    );
    assert!(!filtered_out.contains("│ codex"), "stdout={filtered_out}");

    let single_source = run_args(&["sync", "--source", "codex"], "60")?;
    assert!(single_source.status.success(), "{single_source:?}");
    let single_out = String::from_utf8(single_source.stdout)?;
    assert!(single_out.contains("Cache columns hidden"), "{single_out}");
    assert!(!single_out.contains("Subtotal"), "{single_out}");
    for line in single_out
        .lines()
        .filter(|line| line.starts_with(['┌', '├', '│', '└']))
    {
        assert!(unicode_width::UnicodeWidthStr::width(line) <= 60, "{line}");
    }
    let rows: Vec<_> = single_out
        .lines()
        .filter(|line| line.starts_with('│'))
        .map(cells)
        .collect();
    assert_eq!(rows.len(), 3, "{single_out}");
    assert_eq!(&rows[1][1..5], ["codex", "1k", "0", "1k"]);
    assert_eq!(&rows[2][2..5], ["1k", "0", "1k"]);

    fixture.restore_env();
    Ok(())
}

#[test]
fn v0_db_with_worker_lease_table_rename_to_worker_lock_succeeds() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = AppContext::discover()?;
    fs::create_dir_all(&app.paths.root_dir)?;
    let conn = Connection::open(&app.paths.db_path)?;
    conn.execute_batch(
        r#"
        CREATE TABLE worker_lease (
            lock_name TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL,
            lease_expires_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        INSERT INTO worker_lease(lock_name, owner_id, lease_expires_at, updated_at)
        VALUES ('sync-worker', 'legacy-owner', '2000-01-01T00:00:00Z', '1999-12-31T23:59:59Z');
        "#,
    )?;
    drop(conn);

    let store = Store::new(&app.paths)?;
    store.bootstrap()?;

    let conn = Connection::open(&app.paths.db_path)?;
    let worker_lock_columns = table_columns(&conn, "worker_lock")?;
    assert!(
        worker_lock_columns
            .iter()
            .any(|column| column == "holder_pid")
    );
    assert!(
        worker_lock_columns
            .iter()
            .any(|column| column == "holder_kind")
    );
    assert!(
        worker_lock_columns
            .iter()
            .any(|column| column == "acquired_at")
    );
    let legacy_table_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='worker_lease'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(legacy_table_count, 0);
    assert_eq!(
        llmusage::store::read_schema_version(&conn)?,
        llmusage::store::latest_schema_version()
    );

    let lock = store.acquire_worker_lock_with(Duration::from_millis(1), HolderKind::Cli)?;
    assert_eq!(lock.meta().holder_kind, "cli");

    fixture.restore_env();
    Ok(())
}
