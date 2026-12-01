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
        assert!(output.contains("unresolved_product_metadata"), "{output}");
        assert_eq!(
            totals(&fixture, Some("antigravity_app"))?["totalTokens"],
            57_166
        );
        assert_eq!(
            totals(&fixture, Some("antigravity"))?["totalTokens"],
            32_821
        );
        assert_eq!(
            totals(&fixture, Some("antigravity_ide"))?["totalTokens"],
            21_126
        );
        assert_eq!(totals(&fixture, None)?["totalTokens"], 111_113);
    }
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
