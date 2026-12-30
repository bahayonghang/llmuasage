use super::*;

mod sqlite;
use llmusage::common::i18n::Language;
use serde_json::Value;

const ALL_OFF: &str = include_str!("../fixtures/policy/all-disabled.json");

fn sync(fixture: &ReportCliFixture, extra: &[&str]) -> Result<Vec<String>> {
    let mut args = vec!["sync", "--json-events"];
    args.extend_from_slice(extra);
    let output = super::language_commands::invoke(fixture, Language::English, &args, "off")?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = String::from_utf8(output.stdout)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    Ok(events
        .iter()
        .filter(|event| event["event"] == "source_finished")
        .map(|event| event["source"].as_str().unwrap().to_owned())
        .collect())
}

#[test]
fn empty_scope_and_explicit_one_shot_are_distinct() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    fs::create_dir_all(&fixture.paths.root_dir)?;
    let path = fixture.paths.root_dir.join("sync-policy.json");
    fs::write(&path, ALL_OFF)?;
    assert!(sync(&fixture, &[])?.is_empty());
    assert_eq!(sync(&fixture, &["--source", "codex"])?, ["codex"]);
    assert!(sync(&fixture, &[])?.is_empty());
    assert_eq!(fs::read_to_string(path)?, ALL_OFF);
    Ok(())
}

const SUBSET: &str = include_str!("../fixtures/policy/subset.json");

#[test]
fn malformed_policy_never_expands_to_defaults_or_discloses_paths() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let path = fixture.paths.root_dir.join("sync-policy.json");
    for body in [
        r#"{"version":2}"#,
        r#"{"version":1,"sources":{"enabled":null}}"#,
        r#"{"version":1,"sources":{"enabled":["codex","codex"]}}"#,
        r#"{"version":1,"sources":{"enabled":[],"enabled":["claude"]}}"#,
        r#"{"version":1,"sources":{"enabled":["private-test-location"]}}"#,
        r#"{"version":1,"sync":{"recent_days":0}}"#,
        r#"{"version":1,"sync":{"parallelism":33}}"#,
        r#"{"version":1,"ssh":{"hosts":{"demo":{"enabled":true}}}}"#,
        r#"{"version":1,"quota":{"providers":{"codex":null}}}"#,
        r#"{"version":1,"quota":{"ttl_seconds":0}}"#,
        r#"{"version":1,"sources":{"paths":{"codex":{"roots":["private-test-location"]}}}}"#,
        r#"{"version":1,"sources":{"enabled":["private-test-location"]"#,
    ] {
        fs::write(&path, body)?;
        let output =
            super::language_commands::invoke(&fixture, Language::English, &["sync"], "off")?;
        let message = String::from_utf8(output.stderr)?;
        assert!(!output.status.success(), "{body}");
        assert!(
            message.contains("sync-policy.json") && !message.contains("private-test-location"),
            "{message}"
        );
        assert_eq!(fs::read_to_string(&path)?, body);
    }
    Ok(())
}

use llmusage::{
    SourceKind,
    runtime::policy::{PolicyChange, SharedPolicy, SourceLocation},
    store::Host,
};

#[test]
fn version_one_writers_merge_different_fields_and_refuse_stale_edits() -> Result<()> {
    let first = ReportCliFixture::new()?;
    let second = ReportCliFixture::new()?;
    let other = SharedPolicy::load(&second.paths)?;
    assert_eq!(
        other.enabled_sources().len(),
        llmusage::registry::registered_parsers().len()
    );
    assert_eq!((other.recent_days(), other.parallelism()), (None, None));
    assert_eq!(other.quota_ttl_seconds(), 300);
    assert!(other.quota_enabled("grok"));
    let path = first.paths.root_dir.join("sync-policy.json");
    fs::write(&path, SUBSET)?;
    let baseline = SharedPolicy::load(&first.paths)?;
    assert_eq!(
        (baseline.recent_days(), baseline.parallelism()),
        (Some(7), Some(2))
    );
    assert!(!baseline.quota_enabled("grok"));
    let dir = first.home.join("custom-input");
    fs::create_dir_all(&dir)?;
    baseline.save(&[
        PolicyChange::Enabled([SourceKind::Claude, SourceKind::Codex].into()),
        PolicyChange::Location(
            SourceKind::Codex,
            Some(SourceLocation::Folders(vec![dir.clone()])),
        ),
        PolicyChange::RecentDays(None),
        PolicyChange::QuotaEnabled("codex".into(), false),
    ])?;
    let host = Host {
        host_id: "lab".into(),
        label: "lab".into(),
        transport: "ssh".into(),
        ssh_target: Some("sample@private-host".into()),
        command: "llmusage".into(),
        added_at: "2026-01-01T00:00:00Z".into(),
        last_contacted_at: None,
        last_error: None,
        import_watermark: None,
    };
    assert!(other.host_enabled(&host));
    assert!(!baseline.host_enabled(&host));
    let merged = baseline.save(&[
        PolicyChange::Parallelism(Some(3)),
        PolicyChange::QuotaTtl(120),
        PolicyChange::Host(host.clone(), true),
    ])?;
    assert_eq!(
        (merged.recent_days(), merged.parallelism()),
        (None, Some(3))
    );
    assert_eq!(merged.quota_ttl_seconds(), 120);
    assert!(!merged.quota_enabled("codex"));
    assert!(
        merged
            .location(SourceKind::Codex)
            .is_some_and(|location| location.paths() == [dir])
    );
    assert!(merged.host_enabled(&host));
    assert!(!merged.host_enabled(&Host {
        ssh_target: Some("other".into()),
        ..host
    }));
    let content = fs::read_to_string(&path)?;
    assert!(!content.contains("private-host"));
    let value: Value = serde_json::from_str(&content)?;
    assert_eq!(value["future"]["tag"], "preserve");
    assert_eq!(value["sources"]["future"]["keep"], 1);
    assert!(
        baseline
            .save(&[PolicyChange::Parallelism(Some(4))])
            .is_err()
    );
    assert!(merged.save(&[PolicyChange::Parallelism(Some(0))]).is_err());
    assert_eq!(fs::read_to_string(path)?, content);
    assert!(!second.paths.root_dir.join("sync-policy.json").exists());
    Ok(())
}

#[test]
fn saved_defaults_are_applied_per_field_before_confirming_a_recovery() -> Result<()> {
    use llmusage::{commands::sync::SyncStreamCapabilities, sync::SyncRunOptions};
    let fixture = ReportCliFixture::new()?;
    fs::write(fixture.paths.root_dir.join("sync-policy.json"), SUBSET)?;
    let policy = SharedPolicy::load(&fixture.paths)?;
    let defaults = policy.resolve(&SyncRunOptions::default())?;
    assert_eq!(
        (defaults.recent_days, defaults.parallelism),
        (Some(7), Some(2))
    );
    let capabilities = SyncStreamCapabilities {
        stdin_is_terminal: true,
        stdout_is_terminal: true,
        stderr_is_terminal: true,
    };
    assert!(!capabilities.can_prompt(&defaults));
    let mut explicit = SyncRunOptions {
        parallelism: Some(3),
        ..Default::default()
    };
    assert_eq!(policy.resolve(&explicit)?.recent_days, Some(7));
    explicit.parallelism = None;
    explicit.recent_days = Some(2);
    let recent = policy.resolve(&explicit)?;
    assert_eq!((recent.recent_days, recent.parallelism), (Some(2), Some(2)));
    explicit.rebuild = true;
    explicit.recent_days = None;
    assert_eq!(policy.resolve(&explicit)?.recent_days, None);
    let mut actual = sync(&fixture, &[])?;
    actual.sort();
    assert_eq!(actual, ["antigravity_ide", "claude", "codex"]);
    Ok(())
}

#[test]
fn changed_paths_and_disabled_sources_keep_history_while_other_parsers_run() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let folder = fixture.home.join("custom-projects");
    let codex = fixture.home.join("CODEX_HOME/sessions");
    fs::create_dir_all(&folder)?;
    fs::create_dir_all(&codex)?;
    fs::write(
        folder.join("session.jsonl"),
        r#"{"timestamp":"2026-04-22T02:00:00Z","message":{"model":"claude-sonnet-4","usage":{"input_tokens":60,"output_tokens":20}}}
"#,
    )?;
    fs::write(
        codex.join("rollout-test.jsonl"),
        r#"{"type":"session_meta","payload":{"model":"gpt-5"}}
{"timestamp":"2026-04-22T01:12:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":11,"output_tokens":5,"total_tokens":16},"total_token_usage":{"input_tokens":11,"output_tokens":5,"total_tokens":16}}}}
"#,
    )?;
    let policy = SharedPolicy::load(&fixture.paths)?.save(&[
        PolicyChange::Enabled([SourceKind::Claude, SourceKind::Codex].into()),
        PolicyChange::Location(
            SourceKind::Claude,
            Some(SourceLocation::Folders(vec![folder.clone()])),
        ),
        PolicyChange::Location(
            SourceKind::Codex,
            Some(SourceLocation::Folders(vec![fixture.home.join("unused")])),
        ),
    ])?;
    let store = Store::new(&fixture.paths)?;
    let counts = |source| store.source_files().counts(source, "local");
    sync(&fixture, &[])?;
    assert_eq!(counts(SourceKind::Codex)?.live, 1, "explicit env wins");
    assert_eq!(counts(SourceKind::Claude)?.live, 1, "configured projects");
    let cursors = store
        .cursors()
        .load_file_cursors(SourceKind::Claude, "local")?;
    fs::rename(&folder, fixture.home.join("archived"))?;
    let policy = policy.save(&[PolicyChange::Enabled([SourceKind::Codex].into())])?;
    assert_eq!(sync(&fixture, &[])?, ["codex"]);
    assert_eq!(counts(SourceKind::Claude)?.live, 1);
    assert_eq!(counts(SourceKind::Claude)?.missing, 0);
    let after = store
        .cursors()
        .load_file_cursors(SourceKind::Claude, "local")?;
    for (key, cursor) in cursors {
        assert_eq!(after[&key].updated_at, cursor.updated_at);
    }
    policy.save(&[
        PolicyChange::Enabled([SourceKind::Claude].into()),
        PolicyChange::Location(SourceKind::Claude, None),
    ])?;
    assert_eq!(sync(&fixture, &[])?, ["claude"]);
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Claude)?,
        1
    );
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Codex)?,
        1
    );
    Ok(())
}

#[test]
fn a_disabled_antigravity_root_is_not_discovered_or_swept() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let invalid = fixture
        .home
        .join("GEMINI_CLI_HOME/antigravity/conversations");
    fs::create_dir_all(invalid.parent().unwrap())?;
    fs::write(invalid, b"must not be opened")?;
    SharedPolicy::load(&fixture.paths)?
        .save(&[PolicyChange::Enabled([SourceKind::AntigravityIde].into())])?;
    let output = super::language_commands::invoke(
        &fixture,
        Language::English,
        &["sync", "--json-events"],
        "off",
    )?;
    let events = String::from_utf8(output.stdout)?;
    assert!(
        output.status.success() && events.contains("antigravity_ide"),
        "{events}"
    );
    assert!(
        !events.contains("discovery_incomplete") && !events.contains("antigravity_app"),
        "{events}"
    );
    Ok(())
}

#[test]
fn local_inspection_masks_locations_and_distinguishes_bad_directory() -> Result<()> {
    use llmusage::runtime::policy::LocationStatus;
    let fixture = ReportCliFixture::new()?;
    let projects = fixture.home.join("private-directory-test");
    fs::create_dir_all(&projects)?;
    let policy = SharedPolicy::load(&fixture.paths)?.save(&[PolicyChange::Location(
        SourceKind::Claude,
        Some(SourceLocation::Folders(vec![projects.clone()])),
    )])?;
    let inspect = || policy.inspect_source(SourceKind::Claude);
    assert_eq!(inspect().status, LocationStatus::Found);
    assert_eq!(inspect().legacy, Some(false));
    assert!(!format!("{:?}", inspect()).contains("private-directory-test"));
    fs::rename(&projects, fixture.home.join("moved"))?;
    assert_eq!(inspect().status, LocationStatus::Missing);
    fs::write(&projects, b"not a directory")?;
    assert_eq!(inspect().status, LocationStatus::Unreadable);
    assert!(
        policy
            .save(&[PolicyChange::Location(
                SourceKind::Pi,
                Some(SourceLocation::Folders(vec![projects.clone(), projects]))
            )])
            .is_err()
    );
    Ok(())
}

#[test]
fn multiple_session_roots_and_explicit_opencode_file_do_not_fall_through() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let mut changes = vec![PolicyChange::Enabled(
        [SourceKind::Pi, SourceKind::Cindy, SourceKind::Opencode].into(),
    )];
    for source in [SourceKind::Pi, SourceKind::Cindy] {
        let mut paths = Vec::new();
        for suffix in ["one", "two"] {
            let dir = fixture.home.join(format!("{source}-{suffix}"));
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join("session.jsonl"),
                concat!(
                    r#"{"type":"message","timestamp":"2026-01-02T00:00:00.000Z","message":{"role":"assistant","model":"gpt-5","usage":{"input":10,"output":5}}}"#,
                    "\n",
                ),
            )?;
            paths.push(dir);
        }
        changes.push(PolicyChange::Location(
            source,
            Some(SourceLocation::Folders(paths)),
        ));
    }
    let file = fixture.home.join("private-location.sqlite");
    rusqlite::Connection::open(&file)?.execute_batch(
        r#"CREATE TABLE project(id TEXT PRIMARY KEY, worktree TEXT);
        CREATE TABLE session(id TEXT PRIMARY KEY, project_id TEXT);
        CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
        INSERT INTO message VALUES ('msg', 's', 1767312000000,
          '{"id":"msg","role":"assistant","modelID":"gpt-5","tokens":{"input":14,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"time":{"created":1767312000000,"completed":1767312000000}}');"#
    )?;
    changes.push(PolicyChange::Location(
        SourceKind::Opencode,
        Some(SourceLocation::File(file.clone())),
    ));
    let policy = SharedPolicy::load(&fixture.paths)?.save(&changes)?;
    let mut command = isolated_sync(&fixture);
    let result = command.output()?;
    let output = String::from_utf8(result.stdout)?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!output.contains("private-location"));
    let store = Store::new(&fixture.paths)?;
    let count = |s: &str| {
        store
            .open_connection()?
            .query_row(
                "SELECT COUNT(*) FROM usage_event WHERE source=?1",
                [s],
                |r| r.get::<_, i64>(0),
            )
            .map_err(anyhow::Error::from)
    };
    assert_eq!(
        [count("pi")?, count("cindy")?, count("opencode")?],
        [2, 2, 1]
    );
    let path_before = fs::read(&file)?;
    let other = fixture.home.join("other");
    fs::create_dir_all(&other)?;
    fs::write(other.join("opencode.db"), b"invalid")?;
    let result = command
        .env("OPENCODE_HOME", &other)
        .env("OPENCODE_DB", &file)
        .output()?;
    assert!(result.status.success());
    assert_eq!(fs::read(&file)?, path_before);
    // The new DB is readable and initialized, but cannot replay the old ID.
    let replacement = fixture.home.join("other-source.sqlite");
    fs::copy(&file, &replacement)?;
    rusqlite::Connection::open(&replacement)?.execute("UPDATE message SET id='other'", [])?;
    let rebuilt = isolated_sync(&fixture)
        .env("OPENCODE_DB", &replacement)
        .args(["--rebuild", "--source", "opencode"])
        .output()?;
    assert!(!rebuilt.status.success());
    assert_eq!(count("opencode")?, 1);
    assert!(
        isolated_sync(&fixture)
            .args(["--rebuild", "--source", "opencode"])
            .output()?
            .status
            .success()
    );
    assert_eq!(count("opencode")?, 1);
    assert!(
        policy
            .save(&[PolicyChange::Location(
                SourceKind::Pi,
                Some(SourceLocation::Folders(vec![
                    fixture.home.join("cindy-one")
                ]))
            )])
            .is_err()
    );
    Ok(())
}

fn isolated_sync(fixture: &ReportCliFixture) -> std::process::Command {
    let mut command = test_process::llmusage_command();
    command
        .env_clear()
        .arg("--home")
        .arg(&fixture.paths.root_dir)
        .args(["sync", "--json-events"]);
    for name in ["SYSTEMROOT", "WINDIR", "SYSTEMDRIVE"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
    ] {
        command.env(key, &fixture.home);
    }
    command
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .env("LLMUSAGE_LOG", "off");
    command
}

#[test]
fn faulty_source_inventory_omits_private_paths_from_jobs_logs_and_html() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let marker = "private-location-sentinel";
    let grok = fixture.home.join(marker);
    fs::create_dir_all(&grok)?;
    fs::write(grok.join("sessions"), "not a directory")?;
    SharedPolicy::load(&fixture.paths)?.save(&[
        PolicyChange::Enabled([SourceKind::Grok].into()),
        PolicyChange::Location(SourceKind::Grok, Some(SourceLocation::Folders(vec![grok]))),
    ])?;
    let result = isolated_sync(&fixture)
        .env("LLMUSAGE_LOG", "info")
        .output()?;
    assert!(result.status.success());
    let events = String::from_utf8(result.stdout)?;
    assert!(events.contains("inventory error") && !events.contains(marker));
    assert!(!String::from_utf8_lossy(&result.stderr).contains(marker));
    let logs = fs::read_dir(&fixture.paths.logs_dir)?.collect::<std::io::Result<Vec<_>>>()?;
    assert!(!logs.is_empty());
    for entry in logs {
        assert!(!String::from_utf8_lossy(&fs::read(entry.path())?).contains(marker));
    }
    assert_bundle_omits_location(export_html(&fixture)?, marker)
}

#[test]
fn successful_grok_import_keeps_cursor_paths_out_of_html() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let marker = "private-grok-source";
    let grok = fixture.home.join(marker);
    let session = grok.join("sessions/synthetic-workspace/probe-session");
    fs::create_dir_all(&session)?;
    fs::write(
        session.join("updates.jsonl"),
        r#"{"params":{"update":{"sessionUpdate":"turn_completed","prompt_id":"p1","usage":{"inputTokens":10,"outputTokens":5,"totalTokens":15,"modelUsage":{"grok-4.6-build":{}}}},"_meta":{"agentTimestampMs":1700000001000}}}
"#,
    )?;
    SharedPolicy::load(&fixture.paths)?.save(&[
        PolicyChange::Enabled([SourceKind::Grok].into()),
        PolicyChange::Location(SourceKind::Grok, Some(SourceLocation::Folders(vec![grok]))),
    ])?;
    let result = isolated_sync(&fixture).output()?;
    assert!(result.status.success(), "{result:?}");
    let exported = export_html(&fixture)?;

    let local = Dashboard::open(&Store::new(&fixture.paths)?)?.health()?;
    assert_eq!(local.cursors.len(), 1);
    assert!(local.cursors[0].cursor_key.contains(marker));
    let snapshot: Value = serde_json::from_slice(&fs::read(exported.join("snapshot.json"))?)?;
    assert_eq!(snapshot["overview"]["total_events"], 1);
    assert_eq!(
        snapshot["projects"][0]["project_label"],
        "synthetic-workspace"
    );
    assert_eq!(snapshot["projects"][0]["total_tokens"], 15);
    let cursor = &snapshot["health"]["cursors"][0];
    assert_eq!(cursor["source"], "grok");
    assert_eq!(
        cursor["updated_at"].as_str(),
        local.cursors[0].updated_at.as_deref()
    );
    assert!(cursor.get("cursor_key").is_none());
    assert_bundle_omits_location(exported, marker)
}

fn export_html(fixture: &ReportCliFixture) -> Result<PathBuf> {
    let exported = fixture.home.join("bundle");
    let result = super::language_commands::invoke(
        fixture,
        Language::English,
        &["export", "html", "--out", exported.to_str().unwrap()],
        "off",
    )?;
    assert!(result.status.success(), "{result:?}");
    assert!(exported.join("snapshot.json").is_file());
    Ok(exported)
}

fn assert_bundle_omits_location(exported: PathBuf, marker: &str) -> Result<()> {
    for entry in walkdir::WalkDir::new(exported) {
        let entry = entry?;
        if entry.file_type().is_file() {
            assert!(!String::from_utf8_lossy(&fs::read(entry.path())?).contains(marker));
        }
    }
    Ok(())
}

#[test]
fn changed_discovery_keeps_outside_history_and_refuses_destructive_rebuild() -> Result<()> {
    for source in [SourceKind::Claude, SourceKind::Pi] {
        let fixture = ReportCliFixture::new()?;
        let original = fixture.home.join("former");
        let next = fixture.home.join("active");
        fs::create_dir_all(&original)?;
        fs::create_dir_all(&next)?;
        let claude = r#"{"timestamp":"2026-04-22T02:00:00Z","message":{"model":"claude-sonnet-4","usage":{"input_tokens":60,"output_tokens":20}}}"#;
        let pi = r#"{"type":"message","timestamp":"2026-01-02T00:00:00.000Z","message":{"role":"assistant","model":"gpt-5","usage":{"input":10,"output":5}}}"#;
        let folders = if source == SourceKind::Claude {
            fs::write(original.join("first.jsonl"), format!("{claude}\n"))?;
            vec![original.clone()]
        } else {
            fs::write(original.join("first.jsonl"), format!("{pi}\n"))?;
            fs::write(next.join("second.jsonl"), format!("{pi}\n"))?;
            vec![original.clone(), next.clone()]
        };
        let policy = SharedPolicy::load(&fixture.paths)?.save(&[
            PolicyChange::Enabled([source].into()),
            PolicyChange::Location(source, Some(SourceLocation::Folders(folders.clone()))),
        ])?;
        assert!(isolated_sync(&fixture).output()?.status.success());
        let store = Store::new(&fixture.paths)?;
        let count = || store.host_source_event_count("local", source);
        let files = || store.source_files().counts(source, "local");
        let cursors = || -> Result<_> {
            Ok(store
                .cursors()
                .load_file_cursors(source, "local")?
                .into_iter()
                .map(|(key, c)| (key, (c.offset, c.file_fingerprint, c.updated_at)))
                .collect::<std::collections::BTreeMap<_, _>>())
        };
        let before = cursors()?;
        assert_eq!(before.len(), folders.len());
        let alternate = fixture.home.join("empty-home");
        fs::create_dir_all(&alternate)?;
        if source == SourceKind::Pi {
            let command = isolated_sync(&fixture)
                .env("PI_AGENT_DIR", alternate)
                .args(["--rebuild", "--source", "pi"])
                .output()?;
            assert!(
                !command.status.success(),
                "Environment override lost history"
            );
            assert_eq!(before, cursors()?);
        }
        assert_eq!(count()? as usize, folders.len());
        // The usage writer timestamps inventories to seconds. Force the
        // subsequent sweep past the initial mark without a sleep.
        store.open_connection()?.execute(
            "UPDATE source_file SET last_seen_at='2000-01-01T00:00:00Z'",
            [],
        )?;
        let mut policy = policy;
        for setting in [Some(SourceLocation::Folders(vec![next.clone()])), None] {
            policy = policy.save(&[PolicyChange::Location(source, setting)])?;
            assert!(isolated_sync(&fixture).output()?.status.success());
            assert_eq!(files()?.missing, 0, "outside the new discovery roots");
            assert_eq!(files()?.live as usize, folders.len());
            assert_eq!(before, cursors()?);
            let rebuild = isolated_sync(&fixture)
                .args(["--rebuild", "--source", source.as_str()])
                .output()?;
            assert!(
                !rebuild.status.success(),
                "unreplayable {source} history was reset"
            );
            assert_eq!(count()? as usize, folders.len());
            assert_eq!(before, cursors()?);
        }
        policy.save(&[PolicyChange::Location(
            source,
            Some(SourceLocation::Folders(folders.clone())),
        )])?;
        assert!(
            isolated_sync(&fixture)
                .args(["--rebuild", "--source", source.as_str()])
                .output()?
                .status
                .success()
        );
        assert_eq!(count()? as usize, folders.len());
    }
    Ok(())
}

#[test]
fn invalid_grok_rebuild_redacts_the_folder_in_failed_events_and_run_history() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let marker = "not-for-display";
    let grok = fixture.home.join(marker);
    let session = grok.join("sessions/w/s");
    fs::create_dir_all(&session)?;
    fs::write(session.join("updates.jsonl"), b"[]\n")?;
    SharedPolicy::load(&fixture.paths)?.save(&[
        PolicyChange::Enabled([SourceKind::Grok].into()),
        PolicyChange::Location(SourceKind::Grok, Some(SourceLocation::Folders(vec![grok]))),
    ])?;
    let result = isolated_sync(&fixture)
        .args(["--rebuild", "--source", "grok"])
        .output()?;
    assert!(!result.status.success());
    let events = String::from_utf8(result.stdout)?;
    assert!(events.contains("failed validation") && !events.contains(marker));
    assert!(!String::from_utf8_lossy(&result.stderr).contains(marker));
    let store = Store::new(&fixture.paths)?;
    let records = store.run_log().recent_runs(1)?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, "failed");
    assert!(
        records[0]
            .error
            .as_deref()
            .is_some_and(|detail| detail.contains("failed validation"))
    );
    assert!(!format!("{records:?}").contains(marker));
    Ok(())
}

#[test]
fn unresolved_first_replacement_never_reopens_the_default_scope() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let file = fixture.paths.root_dir.join("sync-policy.json");
    let marker = fixture
        .paths
        .root_dir
        .join(".sync-policy.json.llmusage-pending");
    let saved =
        SharedPolicy::load(&fixture.paths)?.save(&[PolicyChange::Enabled(Default::default())])?;
    let before = fs::read(&file)?;
    fs::write(&marker, b"absent\n")?;
    assert!(SharedPolicy::load(&fixture.paths).is_err());
    assert!(saved.save(&[PolicyChange::Parallelism(Some(2))]).is_err());
    assert_eq!(before, fs::read(&file)?);
    fs::rename(&file, fixture.paths.root_dir.join("retained-copy"))?;
    assert!(SharedPolicy::load(&fixture.paths).is_err());
    assert!(!isolated_sync(&fixture).output()?.status.success());
    assert_eq!(fs::read(&marker)?, b"absent\n");
    Ok(())
}

#[test]
fn noncanonical_host_digests_block_ordinary_execution() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let file = fixture.paths.root_dir.join("sync-policy.json");
    let policy = serde_json::json!({"version":1,"sources":{"enabled":[]},"ssh":{"hosts":{
        "lab":{"enabled":true,"identity":"A".repeat(64)}
    }}});
    fs::write(&file, policy.to_string())?;
    assert!(SharedPolicy::load(&fixture.paths).is_err());
    assert!(!isolated_sync(&fixture).output()?.status.success());
    Ok(())
}

#[test]
fn saved_paths_cannot_rediscover_an_excluded_default_or_environment_root() -> Result<()> {
    for override_home in [false, true] {
        let fixture = ReportCliFixture::new()?;
        let user = fixture
            .home
            .join(if override_home { "external" } else { ".codex" });
        let sessions = user.join("sessions");
        fs::create_dir_all(&sessions)?;
        fs::write(
            sessions.join("rollout-other.jsonl"),
            r#"{"timestamp":"2026-04-22T02:00:00Z","message":{"model":"claude-sonnet-4","usage":{"input_tokens":60,"output_tokens":20}}}
"#,
        )?;
        let policy = serde_json::json!({"version":1,"sources":{"enabled":["claude"],
            "paths":{"claude":{"folders":[sessions]}}}});
        fs::write(
            fixture.paths.root_dir.join("sync-policy.json"),
            policy.to_string(),
        )?;
        let mut cmd = isolated_sync(&fixture);
        if override_home {
            cmd.env("CODEX_HOME", user);
        }
        let out = cmd.output()?;
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("source_started"));
    }
    Ok(())
}

#[test]
fn changed_discovery_aliases_cannot_bypass_disabled_sources() -> Result<()> {
    let fixture = ReportCliFixture::new()?;
    let codex = fixture.home.join("private-logs");
    fs::create_dir_all(codex.join("sessions"))?;
    #[cfg(windows)]
    let alias = fixture.home.join("PRIVATE-LOGS");
    #[cfg(unix)]
    let alias = {
        let alias = fixture.home.join("symlink");
        std::os::unix::fs::symlink(&codex, &alias)?;
        alias
    };
    let policy = serde_json::json!({"version":1,"sources":{"enabled":["claude"],
        "paths":{"claude":{"folders":[alias.join("sessions")]}}}});
    fs::write(
        fixture.paths.root_dir.join("sync-policy.json"),
        policy.to_string(),
    )?;
    let out = isolated_sync(&fixture).env("CODEX_HOME", codex).output()?;
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("source_started"));
    Ok(())
}
