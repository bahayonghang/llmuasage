use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use llmusage::common::i18n::Language;

fn native_db(
    fixture: &ReportCliFixture,
    product: &str,
    name: &str,
    source: i64,
    samples: &[&str],
) -> Result<PathBuf> {
    let archive: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/antigravity-app-native.json"))?;
    let root = fixture
        .home
        .join("GEMINI_CLI_HOME")
        .join(product)
        .join("conversations");
    fs::create_dir_all(&root)?;
    let path = root.join(name);
    let db = Connection::open(&path)?;
    db.execute_batch("CREATE TABLE trajectory_meta(source INTEGER); CREATE TABLE gen_metadata(idx INTEGER PRIMARY KEY,data BLOB); CREATE TABLE steps(idx INTEGER PRIMARY KEY,metadata BLOB);")?;
    db.execute("INSERT INTO trajectory_meta VALUES (?1)", [source])?;
    for (sequence, category) in samples.iter().enumerate() {
        let sample = archive["samples"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["category"] == *category)
            .unwrap();
        for (table, field) in [
            ("gen_metadata", "data_base64"),
            ("steps", "metadata_base64"),
        ] {
            for row in sample[table].as_array().unwrap() {
                let idx = 100 * sequence as i64 + row["idx"].as_i64().unwrap();
                db.execute(
                    &format!("INSERT INTO {table} VALUES (?1,?2)"),
                    params![idx, STANDARD.decode(row[field].as_str().unwrap())?],
                )?;
            }
        }
    }
    Ok(path)
}

fn run(fixture: &ReportCliFixture, args: &[&str]) -> Result<String> {
    let output = super::language_commands::invoke(fixture, Language::English, args, "off")?;
    anyhow::ensure!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn totals(fixture: &ReportCliFixture, source: Option<&str>) -> Result<serde_json::Value> {
    let mut args = vec!["daily", "--json", "--all"];
    if let Some(source) = source {
        args.extend(["--source", source]);
    }
    let report: serde_json::Value = serde_json::from_str(&run(fixture, &args)?)?;
    Ok(report["totals"].clone())
}

#[test]
fn antigravity_empty_cli_databases_complete_without_attribution_notices() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    for (name, sql) in [
        ("unspecified.db", ""),
        ("absent.db", "DROP TABLE trajectory_meta"),
        ("no-row.db", "DELETE FROM trajectory_meta"),
    ] {
        let path = native_db(
            &fixture,
            "antigravity-cli",
            name,
            0,
            &["cli_unspecified_empty"],
        )?;
        Connection::open(path)?.execute_batch(sql)?;
    }
    let summary = run(&fixture, &["sync", "--source", "antigravity"])?;
    assert!(!summary.contains("accounting="), "{summary}");
    assert_eq!(totals(&fixture, Some("antigravity"))?["totalTokens"], 0);
    Ok(())
}

#[test]
fn antigravity_cli_explains_only_usage_attributed_by_directory() -> Result<()> {
    const REASON: &str = "product_metadata_absent_root_attribution";
    for sql in [
        "",
        "DROP TABLE trajectory_meta",
        "DELETE FROM trajectory_meta",
    ] {
        let fixture = ReportCliFixture::new()?;
        let path = native_db(&fixture, "antigravity-cli", "usage.db", 0, &["cli_normal"])?;
        Connection::open(&path)?.execute_batch(sql)?;
        native_db(&fixture, "antigravity-ide", "other.db", 1, &["ide_normal"])?;
        let summary = run(&fixture, &["sync", "--source", "antigravity"])?;
        assert_eq!(
            summary
                .matches("attributed using the CLI directory")
                .count(),
            1,
            "{summary}"
        );
        assert!(!summary.contains(REASON), "{summary}");
        assert_eq!(totals(&fixture, Some("antigravity_ide"))?["totalTokens"], 0);
        let status = run(&fixture, &["source-status"])?;
        assert!(status.contains(&format!("{REASON} usage.db")), "{status}");

        // A changed SQLite snapshot makes the verbose run replay the same usage.
        Connection::open(&path)?.execute_batch("PRAGMA user_version=1")?;
        let verbose = run(&fixture, &["sync", "--verbose", "--source", "antigravity"])?;
        assert!(verbose.contains(&format!("{REASON} usage.db")), "{verbose}");
        assert!(
            !verbose.contains(&*fixture.home.to_string_lossy()),
            "{verbose}"
        );
        assert!(!verbose.contains("@0"), "{verbose}");
        Connection::open(&path)?.execute_batch("PRAGMA user_version=2")?;
        let stream = run(
            &fixture,
            &["sync", "--json-events", "--source", "antigravity"],
        )?;
        let events = stream
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<serde_json::Result<Vec<_>>>()?;
        let stats = &events
            .iter()
            .find(|e| e["event"] == "source_finished")
            .unwrap()["stats"];
        assert_eq!(stats["events_seen"], 1);
        assert_eq!(stats["inserted_usage"]["reasoning_output_tokens"], 826);
        let issues = &stats["parse_issues"];
        assert_eq!(issues["accounting_anomaly_lines"], 1);
        assert_eq!(issues["samples"][0]["reason"], REASON);
        assert_eq!(issues["samples"][0]["offset"], 0);
        assert_eq!(
            issues["samples"][0]["path_hash"].as_str().unwrap().len(),
            64
        );
        let unchanged = run(&fixture, &["sync", "--source", "antigravity"])?;
        assert!(!unchanged.contains("attributed using"), "{unchanged}");
        let report: serde_json::Value = serde_json::from_str(&run(
            &fixture,
            &["daily", "--all", "--source", "antigravity", "--json"],
        )?)?;
        assert_eq!(report["daily"].as_array().unwrap().len(), 1);
        let cli = &report["totals"];
        for (channel, expected) in [
            ("inputTokens", 31_721),
            ("cacheCreationTokens", 0),
            ("cacheReadTokens", 0),
            ("outputTokens", 274),
            ("totalTokens", 32_821),
        ] {
            assert_eq!(cli[channel], expected, "{channel}: {cli}");
        }
    }
    Ok(())
}

#[test]
fn antigravity_cli_ignores_directory_hints_outside_the_imported_requests() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    native_db(&fixture, "antigravity-cli", "copy.db", 0, &["cli_normal"])?;
    let bounded = run(
        &fixture,
        &["sync", "--source", "antigravity", "--recent-days", "1"],
    )?;
    assert!(!bounded.contains("attributed using"), "{bounded}");
    assert_eq!(totals(&fixture, Some("antigravity"))?["totalTokens"], 0);
    // Same native request with stronger product evidence in the IDE directory.
    native_db(
        &fixture,
        "antigravity-ide",
        "original.db",
        1,
        &["cli_normal"],
    )?;
    let full = run(&fixture, &["sync"])?;
    assert!(!full.contains("attributed using"), "{full}");
    assert_eq!(totals(&fixture, Some("antigravity"))?["totalTokens"], 0);
    assert_eq!(
        totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
        32_821
    );
    Ok(())
}

#[test]
fn antigravity_cli_preserves_history_and_samples_distinct_read_faults() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let path = native_db(&fixture, "antigravity-cli", "ok.db", 0, &["cli_normal"])?;
    run(&fixture, &["sync", "--source", "antigravity"])?;
    for (table, column) in [("gen_metadata", "data"), ("steps", "metadata")] {
        for i in 0..9 {
            let name = format!("{table}-{i}.db");
            let path = native_db(&fixture, "antigravity-cli", &name, 0, &[])?;
            Connection::open(path)?.execute(
                &format!("INSERT INTO {table}(idx,{column}) VALUES (1,x'ff')"),
                [],
            )?;
        }
    }
    native_db(&fixture, "antigravity-cli", "unknown-product.db", 999, &[])?;
    Connection::open(path.with_file_name("unknown-schema.db"))?
        .execute_batch("CREATE TABLE unknown_schema(id INTEGER)")?;
    fs::write(
        path.with_file_name("corrupt.db"),
        b"invalid SQLite database",
    )?;
    let verbose = run(&fixture, &["sync", "--verbose", "--source", "antigravity"])?;
    assert!(verbose.contains("metadata_unreadable"), "{verbose}");
    assert!(verbose.contains("incomplete_snapshot"), "{verbose}");
    assert!(verbose.contains("malformed=18"), "{verbose}");
    assert!(verbose.contains("Samples shown: 2/18"), "{verbose}");
    assert_eq!(
        verbose.matches("invalid_generation_metadata").count(),
        1,
        "{verbose}"
    );
    assert_eq!(
        verbose.matches("invalid_step_metadata").count(),
        1,
        "{verbose}"
    );
    assert!(!verbose.contains("product_metadata_absent"), "{verbose}");
    assert_eq!(
        totals(&fixture, Some("antigravity"))?["totalTokens"],
        32_821
    );
    Ok(())
}

#[test]
fn antigravity_app_native_sync_reports_the_five_token_channels_once() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    native_db(&fixture, "antigravity", "live.db", 1, &["app_live"])?;
    for (count, thinking) in [(1, 804), (0, 0)] {
        let stream = run(
            &fixture,
            &["sync", "--json-events", "--source", "antigravity_app"],
        )?;
        let events: Vec<serde_json::Value> = stream
            .lines()
            .map(serde_json::from_str)
            .collect::<serde_json::Result<_>>()?;
        let finished = events
            .iter()
            .find(|e| e["event"] == "source_finished" && e["source"] == "antigravity_app")
            .expect("App completion");
        assert_eq!(finished["stats"]["events_inserted"], count);
        assert_eq!(
            finished["stats"]["inserted_usage"]["reasoning_output_tokens"],
            thinking
        );
        let app = totals(&fixture, Some("antigravity_app"))?;
        for (field, expected) in [
            ("inputTokens", 18_100),
            ("cacheCreationTokens", 0),
            ("cacheReadTokens", 37_091),
            ("outputTokens", 1_171),
            ("totalTokens", 57_166),
        ] {
            assert_eq!(app[field], expected, "{field} in {app}");
        }
        assert_eq!(totals(&fixture, None)?["totalTokens"], 57_166);
    }
    Ok(())
}
#[test]
fn antigravity_family_replays_only_the_verified_app_prefix_and_new_cli_call() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    native_db(
        &fixture,
        "antigravity-cli",
        "continued.db",
        17,
        &["app_live", "cli_normal"],
    )?;
    run(&fixture, &["sync", "--source", "antigravity"])?;
    assert_eq!(
        totals(&fixture, Some("antigravity"))?["totalTokens"],
        89_987
    );

    let original = native_db(&fixture, "antigravity", "original.db", 1, &["app_live"])?;
    fs::copy(&original, original.with_file_name("duplicate.db"))?;
    native_db(
        &fixture,
        "antigravity",
        "vscode.db",
        22,
        &["app_root_vscode"],
    )?;
    native_db(&fixture, "antigravity-ide", "ide.db", 1, &["ide_normal"])?;
    let filtered = super::language_commands::invoke(
        &fixture,
        Language::English,
        &["sync", "--source", "antigravity_app"],
        "off",
    )?;
    assert!(
        format!(
            "{}{}",
            String::from_utf8_lossy(&filtered.stdout),
            String::from_utf8_lossy(&filtered.stderr)
        )
        .contains("unfiltered full sync")
    );
    assert_eq!(
        totals(&fixture, Some("antigravity"))?["totalTokens"],
        89_987
    );
    assert_eq!(totals(&fixture, Some("antigravity_app"))?["totalTokens"], 0);

    for args in [&["sync"][..], &["sync"][..], &["sync", "--rebuild"][..]] {
        let output = run(&fixture, args)?;
        assert!(!output.contains("unresolved_product_metadata"), "{output}");
        assert_eq!(
            totals(&fixture, Some("antigravity_app"))?["totalTokens"],
            75_068
        );
        assert_eq!(
            totals(&fixture, Some("antigravity"))?["totalTokens"],
            32_821
        );
        assert_eq!(
            totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
            21_126
        );
        assert_eq!(totals(&fixture, None)?["totalTokens"], 129_015);
    }
    // With enum 22 attributed and cursor-tracked, a follow-up sync skips unchanged files.
    let second = run(&fixture, &["sync", "--json-events"])?;
    for source in ["antigravity_app", "antigravity", "antigravity_ide"] {
        let finished: serde_json::Value = second
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .find(|event: &serde_json::Value| {
                event["event"] == "source_finished" && event["source"] == source
            })
            .expect("source_finished");
        assert_eq!(
            finished["stats"]["changed_files"], 0,
            "{source}: {finished}"
        );
        assert_eq!(
            finished["stats"]["bytes_scanned"], 0,
            "{source}: {finished}"
        );
    }
    Ok(())
}
#[test]
fn antigravity_unresolved_metadata_keeps_boundary_and_prints_safe_basename() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let app_unspecified = native_db(
        &fixture,
        "antigravity",
        "unspecified.db",
        0,
        &["app_root_vscode"],
    )?;
    native_db(
        &fixture,
        "antigravity-ide",
        "foreign_vscode.db",
        22,
        &["app_root_vscode"],
    )?;

    let sync_out = run(&fixture, &["sync"])?;
    assert!(
        sync_out.contains("unresolved_product_metadata"),
        "{sync_out}"
    );
    assert!(sync_out.contains("unspecified.db"), "{sync_out}");
    assert!(sync_out.contains("foreign_vscode.db"), "{sync_out}");
    assert!(
        !sync_out.contains("[location unavailable]"),
        "expected resolved basenames, got:\n{sync_out}"
    );
    assert_eq!(totals(&fixture, None)?["totalTokens"], 0);

    let status_out = run(&fixture, &["source-status"])?;
    assert!(
        status_out.contains("unresolved_product_metadata"),
        "{status_out}"
    );
    assert!(status_out.contains("unspecified.db"), "{status_out}");
    assert!(status_out.contains("foreign_vscode.db"), "{status_out}");
    assert!(
        !status_out.contains("[location unavailable]"),
        "expected resolved basenames in source-status, got:\n{status_out}"
    );

    // Unresolved DBs stay untracked, so removing one never blocks a valid App DB.
    fs::remove_file(app_unspecified)?;
    native_db(&fixture, "antigravity", "valid.db", 1, &["app_live"])?;
    let after = run(&fixture, &["sync", "--source", "antigravity_app"])?;
    assert!(!after.contains("unresolved_product_metadata"), "{after}");
    assert_eq!(
        totals(&fixture, Some("antigravity_app"))?["totalTokens"],
        57_166
    );
    Ok(())
}
#[test]
fn antigravity_app_legacy_history_requires_an_unbounded_rebuild() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    native_db(&fixture, "antigravity", "live.db", 1, &["app_live"])?;
    run(&fixture, &["sync", "--source", "antigravity_app"])?;
    // Simulate a profile whose stored rows predate the certified decoder.
    Store::new(&fixture.paths)?.set_meta_value("token_accounting_version.antigravity_app", "2")?;
    let result = super::language_commands::invoke(
        &fixture,
        Language::English,
        &[
            "sync",
            "--rebuild",
            "--source",
            "antigravity_app",
            "--recent-days",
            "1",
        ],
        "off",
    )?;
    assert!(!result.status.success(), "{result:?}");
    assert_eq!(
        Store::new(&fixture.paths)?
            .token_accounting_version(llmusage::models::SourceKind::AntigravityApp)?,
        Some(2)
    );
    assert_eq!(
        totals(&fixture, Some("antigravity_app"))?["totalTokens"],
        57_166
    );
    Ok(())
}
#[test]
fn antigravity_unresolved_tracked_owner_keeps_history_until_independently_reproduced() -> Result<()>
{
    let fixture = ReportCliFixture::new()?;
    let former = native_db(&fixture, "antigravity-cli", "session.db", 17, &["app_live"])?;
    run(&fixture, &["sync"])?;
    Connection::open(&former)?.execute("UPDATE trajectory_meta SET source=1", [])?;
    native_db(&fixture, "antigravity-ide", "other.db", 1, &["ide_normal"])?;
    let incomplete = run(&fixture, &["sync"])?;
    assert!(incomplete.contains("incomplete_snapshot"));
    assert_eq!(
        totals(&fixture, Some("antigravity"))?["totalTokens"],
        57_166
    );
    assert_eq!(
        totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
        21_126
    );
    native_db(&fixture, "antigravity", "live.db", 1, &["app_live"])?;
    run(&fixture, &["sync"])?;
    assert_eq!(totals(&fixture, Some("antigravity"))?["totalTokens"], 0);
    assert_eq!(
        totals(&fixture, Some("antigravity_app"))?["totalTokens"],
        57_166
    );
    Ok(())
}
#[test]
fn antigravity_source_filter_preserves_a_prior_provider_only_request_key() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let cli = native_db(
        &fixture,
        "antigravity-cli",
        "inherited.db",
        17,
        &["app_live"],
    )?;
    // A projection of the native sample with only its message/provider IDs.
    // Replace the field 11 wire tag by an unknown tag, preserving all lengths.
    let alias = b"fixture-app_live-11-2";
    let db = Connection::open(cli)?;
    for (table, field) in [("gen_metadata", "data"), ("steps", "metadata")] {
        let mut blob: Vec<u8> =
            db.query_row(&format!("SELECT {field} FROM {table}"), [], |r| r.get(0))?;
        let offsets: Vec<_> = blob
            .windows(alias.len())
            .enumerate()
            .filter_map(|(i, b)| (b == alias).then_some(i))
            .collect();
        assert!(!offsets.is_empty());
        for i in offsets {
            assert_eq!(blob[i - 2], 0x5a);
            blob[i - 2] = 0x6a;
        }
        db.execute(&format!("UPDATE {table} SET {field}=?1"), [blob])?;
    }
    drop(db);
    run(&fixture, &["sync", "--source", "antigravity"])?;
    native_db(&fixture, "antigravity", "original.db", 1, &["app_live"])?;
    let blocked = super::language_commands::invoke(
        &fixture,
        Language::English,
        &["sync", "--source", "antigravity_app"],
        "off",
    )?;
    assert!(!blocked.status.success());
    assert_eq!(totals(&fixture, None)?["totalTokens"], 57_166);
    run(&fixture, &["sync"])?;
    assert_eq!(
        totals(&fixture, Some("antigravity_app"))?["totalTokens"],
        57_166
    );
    assert_eq!(totals(&fixture, None)?["totalTokens"], 57_166);
    Ok(())
}

#[test]
fn shared_policy_does_not_replay_or_sweep_excluded_family_ledgers() -> Result<()> {
    use llmusage::{
        SourceKind,
        runtime::policy::{PolicyChange, SharedPolicy},
    };

    let fixture = ReportCliFixture::new()?;
    let cli = native_db(&fixture, "antigravity-cli", "cli.db", 17, &["cli_normal"])?;
    let app = native_db(&fixture, "antigravity", "app.db", 1, &["app_live"])?;
    let policy = SharedPolicy::load(&fixture.paths)?;
    let all = policy.save(&[PolicyChange::Enabled(policy.enabled_sources().clone())])?;
    run(&fixture, &["sync"])?;
    let store = Store::new(&fixture.paths)?;
    let capture = |source| -> Result<_> {
        let files = store.source_files().counts(source, "local")?;
        let cursors = store.cursors().load_file_cursors(source, "local")?;
        let rows = store.host_source_event_count("local", source)?;
        let mut cursors = cursors
            .into_iter()
            .map(|(key, c)| (key, c.file_fingerprint, c.updated_at))
            .collect::<Vec<_>>();
        cursors.sort();
        Ok((
            files.live,
            files.missing,
            cursors,
            rows,
            store.token_accounting_version(source)?,
        ))
    };
    let excluded = [SourceKind::Antigravity, SourceKind::AntigravityApp];
    let before = excluded
        .map(capture)
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    assert!(
        before
            .iter()
            .all(|v| v.0 == 1 && v.1 == 0 && !v.2.is_empty() && v.3 > 0)
    );
    fs::rename(cli, fixture.home.join("offline.db"))?;
    fs::write(app, b"invalid sqlite")?;
    native_db(&fixture, "antigravity-ide", "ide.db", 1, &["ide_normal"])?;
    let policy = all.save(&[PolicyChange::Enabled(
        [
            SourceKind::AntigravityIde,
            SourceKind::Claude,
            SourceKind::Codex,
        ]
        .into(),
    )])?;
    for _ in 0..2 {
        let result = run(&fixture, &["sync", "--json-events"])?;
        assert!(!result.contains("antigravity_app") && !result.contains("incomplete_snapshot"));
        assert_eq!(
            totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
            21126
        );
        let after = excluded
            .map(capture)
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(before, after);
    }
    let saved = policy.save(&[
        PolicyChange::Enabled(Default::default()),
        PolicyChange::RecentDays(Some(1)),
    ])?;
    store.set_meta_value("token_accounting_version.antigravity_ide", "2")?;
    let invalid = super::language_commands::invoke(
        &fixture,
        Language::English,
        &[
            "sync",
            "--source",
            "antigravity_ide",
            "--rebuild",
            "--recent-days",
            "1",
        ],
        "off",
    )?;
    assert!(!invalid.status.success());
    assert_eq!(
        store.token_accounting_version(SourceKind::AntigravityIde)?,
        Some(2)
    );
    // Repair checks all product roots, even when ordinary sync is disabled.
    // Restore the excluded inputs before asking for an explicit repair.
    fs::rename(
        fixture.home.join("offline.db"),
        fixture
            .home
            .join("GEMINI_CLI_HOME/antigravity-cli/conversations/cli.db"),
    )?;
    let bad = fixture
        .home
        .join("GEMINI_CLI_HOME/antigravity/conversations/app.db");
    fs::rename(&bad, fixture.home.join("bad-copy"))?;
    native_db(&fixture, "antigravity", "app.db", 1, &["app_live"])?;
    run(
        &fixture,
        &["sync", "--source", "antigravity_ide", "--rebuild"],
    )?;
    assert_eq!(
        store.token_accounting_version(SourceKind::AntigravityIde)?,
        Some(3)
    );
    assert!(saved.enabled_sources().is_empty());
    let now = SharedPolicy::load(&fixture.paths)?;
    assert!(now.enabled_sources().is_empty());
    assert_eq!(now.recent_days(), Some(1));
    assert_eq!(
        totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
        21126
    );
    Ok(())
}
