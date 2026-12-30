//! C4 remote lifecycle: unreachable hosts must not break local sync, missing
//! sweep, or lossy rebuild guards. No real SSH; shard streams are injected.

use std::{collections::BTreeMap, fs, path::PathBuf, process::Stdio};

use anyhow::{Context, Result};
use llmusage::{
    app::AppContext,
    commands::{self, source_status::host_lifecycle_status},
    models::{ParseIssues, SourceKind, UsageEvent, UsageTokens},
    parsers::{SourceSyncStats, SyncEvent},
    remote::{
        MemoryShardSource, ScriptedShardSource, ShardRecord, encode_record,
        source_accounting_versions,
    },
    store::{FileCursor, Host, Store, SyncShard},
};
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::sync::mpsc;

struct Fixture {
    _root: TempDir,
    home: PathBuf,
    env: crate::test_env::ScopedEnv,
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = TempDir::new()?;
        let home = root.path().join("home");
        fs::create_dir_all(&home)?;
        let env = crate::test_env::ScopedEnv::capture(&[
            "HOME",
            "USERPROFILE",
            "CODEX_HOME",
            "CCR_ROOT",
            "OPENCODE_HOME",
            "OPENCODE_DB",
            "KIMI_CODE_HOME",
            "PI_AGENT_DIR",
            "LLMUSAGE_CINDY_SESSION_DIRS",
            "GROK_HOME",
            "ZCODE_HOME",
            "GEMINI_CLI_HOME",
            "DSH_HOME",
        ]);
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("USERPROFILE", &home);
            std::env::set_var("CODEX_HOME", home.join(".codex"));
            std::env::set_var("CCR_ROOT", home.join(".ccr"));
            std::env::set_var("OPENCODE_HOME", home.join(".opencode"));
            std::env::remove_var("OPENCODE_DB");
            std::env::remove_var("KIMI_CODE_HOME");
            std::env::remove_var("PI_AGENT_DIR");
            std::env::set_var(
                "LLMUSAGE_CINDY_SESSION_DIRS",
                home.join("cindy-sessions-absent"),
            );
            std::env::remove_var("GROK_HOME");
            std::env::remove_var("ZCODE_HOME");
            std::env::remove_var("GEMINI_CLI_HOME");
            std::env::remove_var("DSH_HOME");
        }
        fs::create_dir_all(home.join(".codex"))?;
        Ok(Self {
            _root: root,
            home,
            env,
        })
    }

    fn restore_env(&self) {
        self.env.restore();
    }

    fn app(&self) -> Result<AppContext> {
        AppContext::with_cli_home(Some(self.home.join(".llmusage")))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.restore_env();
    }
}

fn usage_event(key: &str, at: &str) -> UsageEvent {
    UsageEvent {
        event_key: key.to_string(),
        source: SourceKind::Codex,
        provider_label: String::new(),
        model: "gpt-5".to_string(),
        event_at: at.to_string(),
        hour_start: at.to_string(),
        tokens: UsageTokens {
            input_tokens: 1,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 1,
            reasoning_output_tokens: 0,
            total_tokens: 2,
        },
        project: None,
        session: None,
        source_cost: None,
    }
}

fn ssh_host(host_id: &str, label: &str) -> Host {
    Host {
        host_id: host_id.to_string(),
        label: label.to_string(),
        transport: "ssh".to_string(),
        ssh_target: Some(format!("me@{label}")),
        command: "llmusage".to_string(),
        added_at: "2026-08-20T00:00:00Z".to_string(),
        last_contacted_at: None,
        last_error: None,
        import_watermark: None,
    }
}

fn seed_remote_codex(store: &Store, host_id: &str, file_path: &str, key: &str) -> Result<()> {
    store.hosts().upsert(&ssh_host(host_id, host_id))?;
    seed_codex_facts(store, host_id, file_path, key)
}

fn seed_codex_facts(store: &Store, host_id: &str, file_path: &str, key: &str) -> Result<()> {
    let mut shard = SyncShard::new_for_host(SourceKind::Codex, host_id);
    shard.events.push(usage_event(key, "2026-08-20T00:00:00Z"));
    shard.seen_file_paths.push(file_path.to_string());
    shard.cursors.push(FileCursor {
        cursor_key: file_path.to_string(),
        file_path: file_path.to_string(),
        file_fingerprint: "fp".to_string(),
        file_size: 4,
        file_mtime_ns: 0,
        tail_signature: "tail".to_string(),
        offset: 4,
        last_total: None,
        last_model: None,
        updated_at: "2020-01-01T00:00:00Z".to_string(),
    });
    let mut writer = store.begin_sync_run()?;
    writer.commit_shard(shard)?;
    writer.finish_sync_run()?;
    let conn = Connection::open(&store.paths.db_path)?;
    conn.execute(
        "UPDATE source_file SET last_seen_at = '2020-01-01T00:00:00.000Z' WHERE host_id = ?1",
        [host_id],
    )?;
    Ok(())
}

fn shard_stream(host_id: &str, key: &str) -> Result<String> {
    let mut shard = SyncShard::new(SourceKind::Codex);
    shard.events.push(usage_event(key, "2026-08-20T01:00:00Z"));
    shard
        .seen_file_paths
        .push(format!("/{host_id}/codex.jsonl"));
    let mut stdout = String::new();
    for record in [
        ShardRecord::header(
            "2026-08-20T02:00:00Z",
            source_accounting_versions([SourceKind::Codex]),
        ),
        ShardRecord::Shard { shard },
        ShardRecord::Trailer {
            sources: vec![SourceSyncStats {
                source: SourceKind::Codex,
                events_seen: 1,
                events_inserted: 1,
                ..SourceSyncStats::default()
            }],
            parse_issues: ParseIssues::default(),
        },
    ] {
        stdout.push_str(&encode_record(&record)?);
        stdout.push('\n');
    }
    Ok(stdout)
}

#[test]
fn confirmed_remote_cancel_preserves_commits_and_retry_advances_watermark() -> Result<()> {
    use llmusage::{AppPaths, Dashboard, JobRegistry, JobStatus, sync::SyncPreview};
    use std::{env, process::Command, time::Duration};

    // The child test has a synthetic home and only our fixture on PATH.
    // Never modify PATH in the test runner or invoke a real SSH program.
    const CHILD: &str = "LLMUSAGE_REMOTE_CANCEL_TEST";
    let binary = format!("ssh{}", env::consts::EXE_SUFFIX);
    if env::var_os(CHILD).is_none() {
        let folder = TempDir::new()?;
        let root = folder.path().canonicalize()?;
        anyhow::ensure!(
            !root.as_os_str().as_encoded_bytes().contains(&b','),
            "Cindy fixture path contains a comma"
        );
        let fake = root.join(&binary);
        let build = Command::new("rustc")
            .arg("tests/fixtures/remote/pending_ssh.rs")
            .arg("-o")
            .arg(&fake)
            .status()
            .context("starting rustc to compile the pending_ssh.rs fixture")?;
        anyhow::ensure!(build.success() && fake.is_file());
        fs::write(
            root.join("stream"),
            shard_stream("bench", "codex:remote:keep")?,
        )?;
        let exe = env::current_exe()?;
        anyhow::ensure!(exe.is_file(), "missing remote lifecycle test binary");
        let mut command = Command::new(&exe);
        command
            .args([
                "--exact",
                "lifecycle::confirmed_remote_cancel_preserves_commits_and_retry_advances_watermark",
                "--nocapture",
            ])
            .current_dir(&root)
            .env_clear()
            .env(CHILD, "1")
            .env("LLMUSAGE_HOME", root.join("profile"))
            .env("LLMUSAGE_CINDY_SESSION_DIRS", root.join("cindy"))
            .env("LLMUSAGE_PRICING_REFRESH", "off")
            .env("PATH", &root)
            .env("USERPROFILE", &root)
            .env("HOME", &root);
        #[cfg(windows)]
        command.env("SystemRoot", env::var_os("SystemRoot").unwrap());
        let status = command.status().with_context(|| {
            format!(
                "starting the remote cancellation fixture with {}",
                exe.display()
            )
        })?;
        anyhow::ensure!(status.success() && root.join("verified").is_file());
        return Ok(());
    }
    let root = env::current_dir()?;
    anyhow::ensure!(
        PathBuf::from(env::var_os("PATH").unwrap()).canonicalize()? == root.canonicalize()?
    );
    anyhow::ensure!(root.join(&binary).is_file() && root.join("stream").is_file());
    for (profile, certified, scheduled) in [
        ("first-import", false, false),
        ("certified", true, false),
        ("scheduled", true, true),
    ] {
        let paths = AppPaths::with_root(root.join(profile))?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        fs::write(
            paths.root_dir.join("sync-policy.json"),
            r#"{"version":1,"sources":{"enabled":[]}}"#,
        )?;
        store.hosts().upsert(&ssh_host("bench", "test.invalid"))?;
        // ADR 0014 forbids mixing fresh data into unmarked historical rows.
        // A cancelled first stream must leave that guard in place.
        if certified {
            store.mark_current_token_accounting_for_host("bench", SourceKind::Codex)?;
        }
        let marker = store.token_accounting_version_for_host("bench", SourceKind::Codex)?;
        fs::write(root.join("mode"), b"pending")?;
        let preview = if scheduled {
            SyncPreview::scheduled(&store, true, false)?
        } else {
            SyncPreview::load(&store)?
        };
        assert_eq!(preview.sources().count(), 0);
        assert_eq!(preview.hosts().collect::<Vec<_>>(), ["test.invalid"]);
        let jobs = JobRegistry::with_source_outcomes();
        let count = || -> Result<i64> {
            Ok(Dashboard::open(&store)?
                .statistics_summary(&Default::default())?
                .event_count)
        };
        let host = || {
            store
                .hosts()
                .get_by_label("test.invalid")
                .map(|h| h.unwrap())
        };
        tokio::runtime::Runtime::new()?.block_on(async {
            let (first, mut events) = preview.start(&jobs, &store)?;
            tokio::time::timeout(Duration::from_secs(5), async {
                while !matches!(
                    events.recv().await.context("remote never started")?,
                    SyncEvent::RemoteHostStarted { .. }
                ) {}
                while count()? == 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await??;
            assert!(jobs.cancel(&first));
            tokio::time::timeout(Duration::from_secs(2), async {
                assert!(matches!(events.recv().await, Some(SyncEvent::Cancelled)));
                assert!(events.recv().await.is_none());
            })
            .await
            .context("cancel did not stop the pending remote stream")?;
            assert_eq!(jobs.snapshot(&first).unwrap().status, JobStatus::Cancelled);
            assert!(store.current_worker_lock()?.is_none());
            assert!(host()?.import_watermark.is_none());
            assert!(host()?.last_error.is_none());
            assert_eq!(count()?, 1);
            assert_eq!(
                store.token_accounting_version_for_host("bench", SourceKind::Codex)?,
                marker
            );
            fs::write(root.join("mode"), b"finish")?;
            let (retry, mut events) = preview.start(&jobs, &store)?;
            assert_ne!(first, retry);
            let mut outcome = Vec::new();
            while let Some(event) = events.recv().await {
                match event {
                    SyncEvent::RemoteHostFinished { .. } => outcome.push("finished"),
                    SyncEvent::RemoteHostSkipped { .. } => outcome.push("skipped"),
                    _ => {}
                }
            }
            assert_eq!(jobs.snapshot(&retry).unwrap().status, JobStatus::Completed);
            if certified {
                assert_eq!(outcome, ["finished"]);
                assert_eq!(
                    host()?.import_watermark.as_deref(),
                    Some("2026-08-20T01:00:00Z")
                );
            } else {
                assert_eq!(outcome, ["skipped"]);
                assert!(host()?.import_watermark.is_none());
                assert!(
                    store
                        .token_accounting_version_for_host("bench", SourceKind::Codex)?
                        .is_none()
                );
            }
            assert_eq!(count()?, 1);
            assert!(!root.join("not-stopped").exists());
            Ok::<_, anyhow::Error>(())
        })?;
    }
    fs::write(root.join("verified"), b"")?;
    Ok(())
}

fn unreachable_source() -> ScriptedShardSource {
    ScriptedShardSource {
        hosts: BTreeMap::new(),
        default_error: "ssh timed out".to_string(),
    }
}

#[test]
fn unreachable_remote_does_not_fail_sync_or_sweep_source_files() -> Result<()> {
    let fixture = Fixture::new()?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        seed_remote_codex(&store, "devbox", "/missing/remote-codex.jsonl", "codex:r:1")?;
        let before = store.source_files().counts(SourceKind::Codex, "devbox")?;
        assert_eq!(before.live, 1);
        assert_eq!(before.missing, 0);

        let (mut tx, mut rx) = mpsc::channel(32);
        let result = commands::sync::run_store_once_with_remote_source(
            &store,
            &commands::sync::SyncRunOptions::default(),
            &unreachable_source(),
            Some(&mut tx),
        )
        .await;
        drop(tx);
        assert!(result.is_ok(), "{result:?}");

        let mut events = Vec::new();
        while let Some(event) = rx.recv().await {
            events.push(event);
        }
        assert!(
            events.iter().any(|event| matches!(
                event,
                SyncEvent::RemoteHostSkipped { label, reason, .. }
                    if label == "devbox" && reason.contains("ssh timed out")
            )),
            "{events:?}"
        );
        let after = store.source_files().counts(SourceKind::Codex, "devbox")?;
        assert_eq!(
            after.live, 1,
            "unreachable host must not be swept to missing"
        );
        assert_eq!(after.missing, 0);
        let host = store.hosts().get_by_label("devbox")?.expect("devbox");
        assert_eq!(host.last_contacted_at, None, "SSH failed before contact");
        assert_eq!(host_lifecycle_status(&host), "unreachable");
        assert!(
            host.last_error
                .as_deref()
                .is_some_and(|error| error.contains("ssh timed out")),
            "{:?}",
            host.last_error
        );
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(())
}

#[test]
fn unreachable_remote_missing_files_do_not_block_rebuild() -> Result<()> {
    let fixture = Fixture::new()?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        seed_remote_codex(&store, "devbox", "/missing/remote-codex.jsonl", "codex:r:1")?;

        let result = commands::sync::run_store_once_with_remote_source(
            &store,
            &commands::sync::SyncRunOptions {
                rebuild: true,
                ..Default::default()
            },
            &unreachable_source(),
            None,
        )
        .await;
        assert!(
            result.is_ok(),
            "rebuild must ignore uncontacted remote missing files: {result:?}"
        );
        let conn = store.open_connection()?;
        let remote_events: i64 = conn.query_row(
            "SELECT COUNT(*) FROM usage_event WHERE host_id = 'devbox'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(remote_events, 1, "rebuild resets local only");
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(())
}

#[test]
fn unreachable_remote_missing_files_do_not_block_automatic_repair() -> Result<()> {
    let fixture = Fixture::new()?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        seed_remote_codex(&store, "devbox", "/missing/remote-codex.jsonl", "codex:r:1")?;
        store.clear_token_accounting_version(SourceKind::Codex)?;
        assert!(store.has_legacy_token_accounting(SourceKind::Codex)?);

        let result = commands::sync::run_store_once_with_remote_source(
            &store,
            &commands::sync::SyncRunOptions::default(),
            &unreachable_source(),
            None,
        )
        .await;
        assert!(
            result.is_ok(),
            "automatic repair must ignore uncontacted remote missing files: {result:?}"
        );
        let conn = store.open_connection()?;
        let remote_events: i64 = conn.query_row(
            "SELECT COUNT(*) FROM usage_event WHERE host_id = 'devbox'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(remote_events, 1);
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(())
}

#[test]
fn json_events_emit_remote_host_started_finished_and_skipped() -> Result<()> {
    let fixture = Fixture::new()?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        store.hosts().upsert(&ssh_host("livebox", "livebox"))?;
        store.hosts().upsert(&ssh_host("deadbox", "deadbox"))?;

        let mut hosts = BTreeMap::new();
        hosts.insert(
            "livebox".to_string(),
            Ok(MemoryShardSource {
                stdout: shard_stream("livebox", "codex:live:1")?,
                stderr: String::new(),
                status: 0,
            }),
        );
        hosts.insert("deadbox".to_string(), Err("connection refused".to_string()));
        let source = ScriptedShardSource {
            hosts,
            default_error: "unreachable".to_string(),
        };

        let (mut tx, mut rx) = mpsc::channel(64);
        commands::sync::run_store_once_with_remote_source(
            &store,
            &commands::sync::SyncRunOptions::default(),
            &source,
            Some(&mut tx),
        )
        .await?;
        drop(tx);
        let mut events = Vec::new();
        while let Some(event) = rx.recv().await {
            events.push(event);
        }

        assert!(
            events.iter().any(|event| matches!(
                event,
                SyncEvent::RemoteHostStarted { label, .. } if label == "livebox"
            )),
            "{events:?}"
        );
        assert!(
            events.iter().any(|event| matches!(
                event,
                SyncEvent::RemoteHostFinished { label, .. } if label == "livebox"
            )),
            "{events:?}"
        );
        assert!(
            events.iter().any(|event| matches!(
                event,
                SyncEvent::RemoteHostSkipped { label, reason, .. }
                    if label == "deadbox" && reason.contains("connection refused")
            )),
            "{events:?}"
        );
        let live = store.hosts().get_by_label("livebox")?.expect("livebox");
        assert!(live.last_error.is_none());
        assert!(live.last_contacted_at.is_some());
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(())
}

#[test]
fn source_status_reports_three_host_states_and_omits_live() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    llmusage::runtime::preferences::write(
        &app.paths.root_dir,
        llmusage::common::i18n::Language::English,
    )?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    store.hosts().upsert(&ssh_host("fresh", "fresh"))?;
    store.hosts().upsert(&Host {
        last_contacted_at: Some("2026-08-20T01:00:00Z".to_string()),
        last_error: Some("ssh timed out".to_string()),
        ..ssh_host("down", "down")
    })?;
    store.hosts().upsert(&Host {
        last_contacted_at: Some("2026-08-20T01:00:00Z".to_string()),
        last_error: None,
        ..ssh_host("ok", "ok")
    })?;

    let local = store.hosts().get_by_label("local")?.expect("local");
    assert_eq!(host_lifecycle_status(&local), "never_contacted");
    assert_eq!(
        host_lifecycle_status(&store.hosts().get_by_label("fresh")?.expect("fresh")),
        "never_contacted"
    );
    assert_eq!(
        host_lifecycle_status(&store.hosts().get_by_label("down")?.expect("down")),
        "unreachable"
    );
    assert_eq!(
        host_lifecycle_status(&store.hosts().get_by_label("ok")?.expect("ok")),
        "idle"
    );

    let output = crate::test_process::llmusage_command()
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "--home",
            app.paths.root_dir.to_str().expect("utf8 home"),
            "source-status",
        ])
        .env("RUST_LOG", "off")
        .env("LLMUSAGE_LOG", "off")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("spawn llmusage sync for remote lifecycle events")?;
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("status=never_contacted"), "{stdout}");
    assert!(stdout.contains("status=unreachable"), "{stdout}");
    assert!(stdout.contains("status=idle"), "{stdout}");
    assert!(
        !stdout.contains("status=live"),
        "source-status must not print live: {stdout}"
    );
    Ok(())
}

#[test]
fn source_status_does_not_use_local_marker_for_remote_unknown() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    llmusage::runtime::preferences::write(
        &app.paths.root_dir,
        llmusage::common::i18n::Language::English,
    )?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    store.mark_current_token_accounting(SourceKind::Codex)?;
    seed_remote_codex(&store, "devbox", "/remote/codex.jsonl", "codex:r:1")?;

    let output = crate::test_process::llmusage_command()
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "--home",
            app.paths.root_dir.to_str().expect("utf8 home"),
            "source-status",
        ])
        .env("RUST_LOG", "off")
        .env("LLMUSAGE_LOG", "off")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("spawn llmusage source-status")?;
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("Host local:"), "{stdout}");
    assert!(stdout.contains("Host devbox:"), "{stdout}");
    let local_block = stdout
        .split("Host ")
        .find(|block| block.starts_with("local:"))
        .expect("local host block");
    let remote_block = stdout
        .split("Host ")
        .find(|block| block.starts_with("devbox:"))
        .expect("devbox host block");
    assert!(
        local_block.contains("Source status codex:") && local_block.contains("accounting=current"),
        "{local_block}"
    );
    assert!(
        remote_block.contains("Source status codex:")
            && remote_block.contains("accounting=unknown"),
        "{remote_block}"
    );
    assert!(
        !remote_block.contains("accounting=current"),
        "remote unknown must not inherit the local marker: {remote_block}"
    );
    Ok(())
}

#[test]
fn source_status_prints_legacy_for_old_remote_marker() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    llmusage::runtime::preferences::write(
        &app.paths.root_dir,
        llmusage::common::i18n::Language::English,
    )?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    store.mark_current_token_accounting(SourceKind::Codex)?;
    seed_remote_codex(&store, "devbox", "/remote/codex.jsonl", "codex:r:1")?;
    store.set_meta_value("token_accounting_version.devbox.codex", "2")?;

    let output = crate::test_process::llmusage_command()
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "--home",
            app.paths.root_dir.to_str().expect("utf8 home"),
            "source-status",
        ])
        .env("RUST_LOG", "off")
        .env("LLMUSAGE_LOG", "off")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("spawn llmusage source-status")?;
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let local_block = stdout
        .split("Host ")
        .find(|block| block.starts_with("local:"))
        .expect("local host block");
    let remote_block = stdout
        .split("Host ")
        .find(|block| block.starts_with("devbox:"))
        .expect("devbox host block");
    assert!(
        local_block.contains("Source status codex:") && local_block.contains("accounting=current"),
        "{local_block}"
    );
    assert!(
        remote_block.contains("Source status codex:") && remote_block.contains("accounting=legacy"),
        "{remote_block}"
    );
    assert!(
        !remote_block.contains("accounting=current"),
        "old remote marker must not print current: {remote_block}"
    );
    Ok(())
}

#[test]
fn shared_policy_remote_only_requires_matching_registered_identity() -> Result<()> {
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let host = ssh_host("desk", "desk");
    store.hosts().upsert(&host)?;
    let stale = ssh_host("old", "old");
    store.hosts().upsert(&stale)?;
    let policy = SharedPolicy::load(&app.paths)?.save(&[
        PolicyChange::Enabled(Default::default()),
        PolicyChange::Host(host.clone(), true),
        PolicyChange::Host(
            Host {
                ssh_target: Some("different".into()),
                ..stale
            },
            true,
        ),
    ])?;
    tokio::runtime::Runtime::new()?.block_on(async {
        for should_contact in [true, false] {
            if !should_contact {
                policy.save(&[PolicyChange::Host(host.clone(), false)])?;
            }
            let (mut tx, mut rx) = mpsc::channel(64);
            let summary = commands::sync::run_store_once_with_remote_source(
                &store,
                &commands::sync::SyncRunOptions::default(),
                &unreachable_source(),
                Some(&mut tx),
            )
            .await?;
            drop(tx);
            assert!(summary.sources.is_empty());
            let mut contacted = Vec::new();
            while let Some(event) = rx.recv().await {
                match event {
                    SyncEvent::RemoteHostStarted { host_id, .. } => contacted.push(host_id),
                    SyncEvent::SourceStarted { .. } | SyncEvent::SourceFinished { .. } => {
                        panic!("local scan")
                    }
                    _ => {}
                }
            }
            assert_eq!(
                contacted,
                if should_contact { vec!["desk"] } else { vec![] }
            );
        }
        Ok(())
    })
}

#[test]
fn shared_policy_precedes_writing_a_library_run() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    std::fs::write(app.paths.root_dir.join("sync-policy.json"), b"{")?;
    let db = store.open_connection()?;
    let version = || db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0));
    let before = version()?;
    let result = tokio::runtime::Runtime::new()?.block_on(
        commands::sync::run_store_once_with_remote_source(
            &store,
            &commands::sync::SyncRunOptions::default(),
            &unreachable_source(),
            None,
        ),
    );
    assert!(result.unwrap_err().to_string().contains("sync-policy.json"));
    assert_eq!(version()?, before);
    Ok(())
}

fn accepted() -> llmusage::remote::ScriptedCommandRunner {
    use llmusage::remote::{CommandOutput, HandshakeResponse, ScriptedCommandRunner};
    let ok = |stdout| CommandOutput {
        status: 0,
        stdout,
        stderr: String::new(),
    };
    ScriptedCommandRunner {
        version: ok("llmusage 2.2.0".into()),
        handshake: ok(serde_json::to_string(&HandshakeResponse::local()).unwrap()),
    }
}

#[test]
fn removed_history_cannot_be_inherited_by_a_different_destination() -> Result<()> {
    use llmusage::remote::register_remote_host;
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    seed_remote_codex(&store, "lab", "/remote/file", "codex:r:1")?;
    let output = crate::test_process::llmusage_command()
        .arg("--home")
        .arg(&app.paths.root_dir)
        .args(["remote", "remove", "lab"])
        .output()
        .context("spawn llmusage remote remove to retain usage history")?;
    assert!(output.status.success());
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    assert!(register_remote_host(&store, "lab", "other.invalid", "llmusage", &accepted()).is_err());
    assert!(store.hosts().get_by_label("lab")?.is_none());
    let restored = register_remote_host(&store, "lab", "me@lab", "llmusage", &accepted())?;
    assert!(restored.import_watermark.is_none());
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    Ok(())
}

#[test]
fn registration_rolls_back_if_policy_is_changed_during_handshake() -> Result<()> {
    use llmusage::remote::{
        CommandOutput, RemoteCommandRequest, RemoteCommandRunner, register_remote_host,
    };
    use llmusage::runtime::policy::SharedPolicy;
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let legacy = ssh_host("existing", "existing");
    store.hosts().upsert(&legacy)?;
    struct Conflict(PathBuf);
    impl RemoteCommandRunner for Conflict {
        fn run(&self, request: &RemoteCommandRequest) -> llmusage::error::Result<CommandOutput> {
            if request.argv.last().is_some_and(|arg| arg == "handshake") {
                fs::write(&self.0, r#"{"version":1,"ssh":{"hosts":{}}}"#)?;
            }
            accepted().run(request)
        }
    }
    let path = app.paths.root_dir.join("sync-policy.json");
    assert!(
        register_remote_host(
            &store,
            "lab",
            "lab.invalid",
            "llmusage",
            &Conflict(path.clone())
        )
        .is_err()
    );
    assert!(store.hosts().get_by_label("lab")?.is_none());
    assert!(!SharedPolicy::load(&app.paths)?.host_enabled(&legacy));
    fs::write(path, r#"{"version":1,"future":true}"#)?;
    let lab = register_remote_host(&store, "lab", "lab.invalid", "llmusage", &accepted())?;
    let policy = SharedPolicy::load(&app.paths)?;
    assert!(policy.host_enabled(&lab));
    assert!(policy.host_enabled(&legacy));
    Ok(())
}

#[test]
fn testing_a_draft_never_registers_or_advances_existing_history() -> Result<()> {
    use llmusage::remote::{
        CommandOutput, HostIssue, ManagedHosts, RemoteCommandRequest, RemoteCommandRunner,
        SshOperation,
    };
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    seed_remote_codex(&store, "lab", "/remote/file", "codex:r:1")?;
    store
        .hosts()
        .set_watermark("lab", Some("2026-08-21T12:00:00Z"))?;
    let before = store.hosts().list()?;
    let path = app.paths.root_dir.join("sync-policy.json");
    let config = br#"{"version":1,"ssh":{"hosts":{}}}"#;
    fs::write(&path, config)?;
    let hosts = ManagedHosts::load(&app.paths).unwrap();
    assert_eq!(hosts.list().len(), 1);
    assert!(!hosts.enabled(&hosts.list()[0]));
    let check = hosts.test("station", "work.invalid", &accepted()).unwrap();
    assert_eq!(check.protocol(), 2);
    assert!(!check.matches("other", "work.invalid"));
    assert!(!check.matches("station", "changed.invalid"));
    let mut mismatch = accepted();
    mismatch.handshake.stdout =
        r#"{"shard_protocol":90,"schema_version":25,"llmusage_version":"test"}"#.into();
    assert!(matches!(
        hosts.test("other", "work.invalid", &mismatch),
        Err(HostIssue::Protocol)
    ));
    let mut denied = accepted();
    denied.version.status = 255;
    denied.version.stderr = "PRIVATE_PATH".into();
    assert!(matches!(
        hosts.test("other", "work.invalid", &denied),
        Err(HostIssue::Connection)
    ));
    struct SlowHandshake;
    impl RemoteCommandRunner for SlowHandshake {
        fn run(&self, request: &RemoteCommandRequest) -> llmusage::error::Result<CommandOutput> {
            if request.argv.last().is_some_and(|arg| arg == "handshake") {
                return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
            }
            accepted().run(request)
        }
    }
    assert!(matches!(
        hosts.test("other", "work.invalid", &SlowHandshake),
        Err(HostIssue::Timeout)
    ));
    let operation = SshOperation::default();
    assert!(operation.cancel());
    assert_eq!(
        hosts.register(&check, "station", "changed.invalid", &operation),
        Err(HostIssue::Changed)
    );
    assert_eq!(
        hosts.register(&check, "station", "work.invalid", &operation),
        Err(HostIssue::Cancelled)
    );
    assert_eq!(store.hosts().list()?, before);
    assert_eq!(fs::read(&path)?, config);
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    Ok(())
}

#[test]
fn host_edits_reject_stale_identity_but_preserve_unrelated_grants() -> Result<()> {
    use llmusage::remote::{HostIssue, ManagedHosts, register_remote_host};
    use llmusage::runtime::policy::{SharedPolicy, host_identity};
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    for id in ["atlas", "lab"] {
        store.hosts().upsert(&ssh_host(id, id))?;
    }
    let old = ManagedHosts::load(&app.paths).unwrap();
    let lab = &old.list()[1];
    let busy = store
        .acquire_worker_lock_with(std::time::Duration::ZERO, llmusage::store::HolderKind::Cli)?;
    assert_eq!(old.set_enabled(lab, false), Err(HostIssue::Busy));
    drop(busy);
    // Competing policy writes cannot stall an edit or commit it later.
    let policy_lock = std::fs::File::create(app.paths.root_dir.join("sync-policy.lock"))?;
    policy_lock.try_lock()?;
    let result = std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let paths = &app.paths;
        let old = &old;
        scope.spawn(move || {
            let _ = tx.send((
                old.set_enabled(lab, false),
                old.remove(lab),
                ManagedHosts::load(paths).err(),
            ));
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(policy_lock);
        result
    })?;
    assert_eq!(
        result,
        (
            Err(HostIssue::Busy),
            Err(HostIssue::Busy),
            Some(HostIssue::Busy)
        )
    );
    assert!(store.hosts().get_by_label("lab")?.is_some());
    old.set_enabled(lab, false).unwrap();
    assert!(old.set_enabled(lab, true).is_err());
    let policy = SharedPolicy::load(&app.paths)?;
    assert!(!policy.host_enabled(lab));
    assert!(policy.host_enabled(&old.list()[0]));
    let fresh = ManagedHosts::load(&app.paths).unwrap();
    fresh.remove(lab).unwrap();
    let replaced = register_remote_host(&store, "lab", "new.invalid", "llmusage", &accepted())?;
    assert_ne!(host_identity(lab), host_identity(&replaced));
    assert!(!policy.host_enabled(&replaced));
    assert_eq!(fresh.remove(lab), Err(HostIssue::Changed));
    assert_eq!(fresh.set_enabled(lab, false), Err(HostIssue::Changed));
    let granted = SharedPolicy::load(&app.paths)?;
    assert!(granted.host_enabled(&replaced));
    ManagedHosts::load(&app.paths)
        .unwrap()
        .set_enabled(&replaced, false)
        .unwrap();
    let disabled = SharedPolicy::load(&app.paths)?;
    ManagedHosts::load(&app.paths)
        .unwrap()
        .remove(&replaced)
        .unwrap();
    let restored = register_remote_host(&store, "lab", "new.invalid", "llmusage", &accepted())?;
    assert_ne!(host_identity(&replaced), host_identity(&restored));
    assert!(!granted.host_enabled(&restored));
    assert!(!disabled.host_enabled(&restored));
    assert!(SharedPolicy::load(&app.paths)?.host_enabled(&restored));
    assert!(
        fresh
            .remove(&store.hosts().get_by_label("local")?.unwrap())
            .is_err()
    );
    assert!(store.hosts().get_by_label("local")?.is_some());
    Ok(())
}

#[test]
fn legacy_failure_is_not_a_verified_ssh_contact() -> Result<()> {
    let app = Fixture::new()?;
    let paths = app.app()?.paths;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let old = "2026-06-01T01:23:45Z";
    store.hosts().upsert(&Host {
        last_contacted_at: Some(old.into()),
        last_error: Some("legacy failure".into()),
        ..ssh_host("lab", "lab")
    })?;
    let snapshot = llmusage::remote::ManagedHosts::load(&paths).unwrap();
    assert_eq!(snapshot.list()[0].last_contacted_at, None);
    let listing = crate::test_process::llmusage_command()
        .arg("--home")
        .arg(&paths.root_dir)
        .args(["remote", "list"])
        .output()
        .context("spawn llmusage remote list for a legacy contact")?;
    assert!(listing.status.success());
    assert!(!String::from_utf8_lossy(&listing.stdout).contains(old));
    store.hosts().record_contact("lab", None)?;
    let success = store
        .hosts()
        .get_by_label("lab")?
        .unwrap()
        .last_contacted_at;
    assert!(success.is_some());
    store.hosts().record_contact("lab", Some("unreachable"))?;
    assert_eq!(
        store
            .hosts()
            .list()?
            .into_iter()
            .find(|h| h.label == "lab")
            .unwrap()
            .last_contacted_at,
        success
    );
    Ok(())
}

#[test]
fn host_store_removal_revokes_policy() -> Result<()> {
    use llmusage::runtime::policy::SharedPolicy;
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let host = llmusage::remote::register_remote_host(
        &store,
        "lab",
        "lab.invalid",
        "llmusage",
        &accepted(),
    )?;
    store.hosts().remove("lab")?;
    assert!(!SharedPolicy::load(&app.paths)?.host_enabled(&host));
    Ok(())
}

#[test]
fn public_removal_waiting_for_a_worker_leaves_policy_available_to_that_worker() -> Result<()> {
    use llmusage::runtime::policy::SharedPolicy;
    use std::time::Duration;
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    store.hosts().upsert(&ssh_host("lab", "lab"))?;
    let lock = store.acquire_worker_lock_with(Duration::ZERO, llmusage::store::HolderKind::Cli)?;
    let waiting = store.clone();
    let removal = std::thread::spawn(move || waiting.hosts().remove("lab"));
    std::thread::sleep(Duration::from_millis(400));
    let added = llmusage::remote::register_remote_host(
        &lock.fenced_store(),
        "other",
        "other.invalid",
        "llmusage",
        &accepted(),
    );
    drop(lock);
    let removed = removal.join().unwrap();
    let other = added.context("active worker must still be able to publish policy")?;
    removed?;
    assert!(store.hosts().get_by_label("lab")?.is_none());
    assert!(SharedPolicy::load(&app.paths)?.host_enabled(&other));
    Ok(())
}

#[test]
fn destructive_removal_rolls_back_history_on_policy_failure() -> Result<()> {
    use llmusage::runtime::policy::{MAX_POLICY_BYTES, SharedPolicy};
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    seed_remote_codex(&store, "lab", "/remote/file", "codex:r:1")?;
    // Valid on read, too large after the first edit serializes pretty JSON.
    let mut policy = serde_json::json!({"version":1,"future":""});
    policy["future"] = "x"
        .repeat(MAX_POLICY_BYTES as usize - serde_json::to_vec(&policy)?.len())
        .into();
    let path = app.paths.root_dir.join("sync-policy.json");
    let bytes = serde_json::to_vec(&policy)?;
    std::fs::write(&path, &bytes)?;
    SharedPolicy::load(&app.paths)?;
    let result = crate::test_process::llmusage_command()
        .arg("--home")
        .arg(&app.paths.root_dir)
        .args(["remote", "remove", "lab", "--delete-usage", "--yes"])
        .output()
        .context("spawn llmusage remote remove with an oversized policy")?;
    assert!(!result.status.success());
    assert!(store.hosts().get_by_label("lab")?.is_some());
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    assert_eq!(std::fs::read(path)?, bytes);
    Ok(())
}

#[test]
fn destructive_removal_forgets_only_the_removed_hosts_certification() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    seed_remote_codex(&store, "lab", "/remote/file", "codex:r:1")?;
    let con = store.open_connection()?;
    for host in ["local", "lab", "other"] {
        store.mark_current_token_accounting_for_host(host, SourceKind::Codex)?;
        con.execute(
            "insert or replace into meta(key,value) values (?1,'1')",
            [format!("omp_split_migrated.{host}")],
        )?;
    }
    let result = crate::test_process::llmusage_command()
        .arg("--home")
        .arg(&app.paths.root_dir)
        .args(["remote", "remove", "lab", "--delete-usage", "--yes"])
        .output()
        .context("spawn llmusage remote remove to purge host accounting")?;
    assert!(result.status.success(), "{result:?}");
    for host in ["local", "lab", "other"] {
        assert_eq!(
            store
                .token_accounting_version_for_host(host, SourceKind::Codex)?
                .is_some(),
            host != "lab"
        );
        let present: bool = con.query_row(
            "select exists(select 1 from meta where key=?1)",
            [format!("omp_split_migrated.{host}")],
            |r| r.get(0),
        )?;
        assert_eq!(present, host != "lab");
    }
    Ok(())
}

#[test]
fn cli_removal_does_not_follow_a_label_reassigned_while_waiting() -> Result<()> {
    for (present, destructive) in [(false, true), (true, false), (true, true)] {
        let fixture = Fixture::new()?;
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        if present {
            store.hosts().upsert(&ssh_host("lab", "lab"))?;
            let language = crate::test_process::llmusage_command()
                .arg("--home")
                .arg(&app.paths.root_dir)
                .args(["lang", if destructive { "en" } else { "zh" }])
                .output()
                .context("spawn llmusage lang for the registration change diagnostic")?;
            assert!(language.status.success());
        }
        let lock = store.acquire_worker_lock_with(
            std::time::Duration::ZERO,
            llmusage::store::HolderKind::Cli,
        )?;
        let mut cmd = crate::test_process::llmusage_command();
        cmd.arg("--home")
            .arg(&app.paths.root_dir)
            .args(["remote", "remove", "lab"]);
        if destructive {
            cmd.args(["--delete-usage", "--yes"]);
        }
        let child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("spawn llmusage remote remove while the worker is held")?;
        std::thread::sleep(std::time::Duration::from_millis(900));
        let writer = lock.fenced_store();
        let mut target = ssh_host("lab", "lab");
        target.ssh_target = Some("replacement.invalid".into());
        writer.hosts().upsert(&target)?;
        let stored = writer.hosts().get_by_label("lab")?.unwrap();
        if present {
            assert_ne!(stored.added_at, target.added_at);
            target.added_at = stored.added_at;
        }
        drop(lock);
        let result = child
            .wait_with_output()
            .context("wait for llmusage remote remove after replacing the host")?;
        assert!(!result.status.success(), "removed replacement: {result:?}");
        if present {
            let message = String::from_utf8(result.stderr)?;
            assert_eq!(message.contains("Host registration changed"), destructive);
            assert_eq!(message.contains("主机登记已变更"), !destructive);
        }
        assert_eq!(store.hosts().get_by_label("lab")?, Some(target));
    }
    Ok(())
}

#[test]
fn old_client_remove_must_not_resurrect_a_previous_destinations_proof() -> Result<()> {
    use llmusage::remote::register_remote_host;
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    register_remote_host(&store, "lab", "a.invalid", "llmusage", &accepted())?;
    seed_codex_facts(&store, "lab", "/remote/a", "codex:a:1")?;
    store.hosts().remove("lab")?;
    // A compacted or legacy-purged history can leave only the retirement proof.
    store.reset_for_source(SourceKind::Codex, "lab")?;
    let con = store.open_connection()?;
    let pending = || {
        con.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='retired_ssh_destination.lab')",
            [],
            |row| row.get::<_, bool>(0),
        )
    };
    assert!(pending()?);
    register_remote_host(&store, "lab", "me@lab", "llmusage", &accepted())?;
    assert!(!pending()?);
    seed_codex_facts(&store, "lab", "/remote/file", "codex:r:1")?;
    // Before shared SSH policy, ordinary removal deleted the registry row only.
    store
        .open_connection()?
        .execute("DELETE FROM host WHERE host_id='lab'", [])?;
    assert!(register_remote_host(&store, "lab", "a.invalid", "llmusage", &accepted()).is_err());
    assert!(store.hosts().get_by_label("lab")?.is_none());
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    Ok(())
}

#[test]
fn new_registration_discards_unowned_accounting_after_legacy_purge() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    for host in ["local", "other", "lab", "second"] {
        store.mark_current_token_accounting_for_host(host, SourceKind::Codex)?;
        store.open_connection()?.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES (?1,'1')",
            [format!("omp_split_migrated.{host}")],
        )?;
    }
    let policy = app.paths.root_dir.join("sync-policy.json");
    llmusage::remote::register_remote_host(&store, "lab", "new.invalid", "llmusage", &accepted())?;
    let saved = std::fs::read(&policy)?;
    store.hosts().upsert(&ssh_host("second", "second"))?;
    for host in ["local", "other", "lab", "second"] {
        let untouched = matches!(host, "local" | "other");
        assert_eq!(
            store
                .token_accounting_version_for_host(host, SourceKind::Codex)?
                .is_some(),
            untouched
        );
        let present: bool = store.open_connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key=?1)",
            [format!("omp_split_migrated.{host}")],
            |r| r.get(0),
        )?;
        assert_eq!(present, untouched);
    }
    assert_eq!(std::fs::read(&policy)?, saved);
    Ok(())
}

#[test]
fn public_upsert_guards_live_and_retired_history_but_accepts_empty_replacement() -> Result<()> {
    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    assert!(store.hosts().upsert(&ssh_host("local", "local")).is_err());
    let mut same = ssh_host("lab", "lab");
    let different = Host {
        ssh_target: Some("other.invalid".into()),
        ..same.clone()
    };
    store.hosts().upsert(&different)?;
    seed_remote_codex(&store, "lab", "/remote/file", "codex:r:1")?;
    store.mark_current_token_accounting_for_host("lab", SourceKind::Codex)?;
    assert!(store.hosts().upsert(&different).is_err());
    same.added_at = store.hosts().get_by_label("lab")?.unwrap().added_at;
    assert_ne!(same.added_at, different.added_at);
    assert_eq!(store.hosts().get_by_label("lab")?, Some(same.clone()));
    store.hosts().remove("lab")?;
    assert!(store.hosts().upsert(&different).is_err());
    assert!(store.hosts().get_by_label("lab")?.is_none());
    store.hosts().upsert(&same)?;
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    assert!(
        store
            .token_accounting_version_for_host("lab", SourceKind::Codex)?
            .is_some()
    );
    let pending: bool = store.open_connection()?.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key='retired_ssh_destination.lab')",
        [],
        |r| r.get(0),
    )?;
    assert!(!pending);
    Ok(())
}

#[test]
fn public_upsert_never_revives_a_replaced_or_retired_registration() -> Result<()> {
    use llmusage::remote::{HostIssue, ManagedHosts, register_remote_host};
    use llmusage::runtime::policy::{SharedPolicy, host_identity};
    for retire in [false, true] {
        let fixture = Fixture::new()?;
        let app = fixture.app()?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let hosts = store.hosts();
        register_remote_host(&store, "lab", "a.invalid", "llmusage", &accepted())?;
        hosts.set_watermark("lab", Some("2026-08-20T01:00:00Z"))?;
        hosts.record_contact("lab", None)?;
        let old = ManagedHosts::load(&app.paths).unwrap();
        let a = &old.list()[0];
        let grant = SharedPolicy::load(&app.paths)?;
        assert!(grant.host_enabled(a));
        hosts.upsert(&Host {
            added_at: "2026-08-20T02:00:00Z".into(),
            ..a.clone()
        })?;
        assert_eq!(hosts.get_by_label("lab")?.as_ref(), Some(a));

        if retire {
            hosts.remove("lab")?;
        } else {
            hosts.upsert(&Host {
                ssh_target: Some("b.invalid".into()),
                last_error: Some("old error".into()),
                ..a.clone()
            })?;
            let b = hosts.get_by_label("lab")?.unwrap();
            assert_ne!(b.added_at, a.added_at);
            assert!(b.import_watermark.is_none());
            assert!(b.last_contacted_at.is_none());
            assert!(b.last_error.is_none());
        }
        hosts.upsert(a)?;
        let current = hosts.get_by_label("lab")?.unwrap();
        assert_ne!(host_identity(a), host_identity(&current));
        assert!(!grant.host_enabled(&current));
        assert!(!SharedPolicy::load(&app.paths)?.host_enabled(&current));
        assert!(current.import_watermark.is_none());
        assert!(current.last_contacted_at.is_none());
        assert_eq!(old.remove(a), Err(HostIssue::Changed));
        // A retry from the old registration now has the same destination.
        hosts.upsert(a)?;
        assert_eq!(hosts.get_by_label("lab")?.as_ref(), Some(&current));
        let updated = Host {
            import_watermark: Some("2026-08-23T10:00:00Z".into()),
            last_contacted_at: Some("2026-08-23T11:00:00Z".into()),
            ..current
        };
        hosts.upsert(&updated)?;
        hosts.upsert(&Host {
            last_error: Some("old error".into()),
            ..a.clone()
        })?;
        assert_eq!(hosts.get_by_label("lab")?, Some(updated));
    }
    Ok(())
}

#[test]
fn public_import_rechecks_the_registration_and_reads_its_current_watermark() -> Result<()> {
    use llmusage::remote::{RemoteImporter, ShardSession, ShardSource};
    use std::sync::Mutex;

    struct Probe<'a> {
        store: &'a Store,
        opened: Mutex<Vec<(String, Option<String>, bool)>>,
        stream: MemoryShardSource,
    }
    impl ShardSource for Probe<'_> {
        fn open(
            &self,
            host: &Host,
            since: Option<&str>,
        ) -> llmusage::error::Result<Box<dyn ShardSession>> {
            self.opened.lock().unwrap().push((
                host.added_at.clone(),
                since.map(str::to_owned),
                self.store.current_worker_lock()?.is_some(),
            ));
            self.stream.open(host, since)
        }
    }

    let fixture = Fixture::new()?;
    let app = fixture.app()?;
    let store = Store::new(&app.paths)?;
    store.bootstrap()?;
    let hosts = store.hosts();
    let original = ssh_host("lab", "lab");
    hosts.upsert(&original)?;
    let probe = Probe {
        store: &store,
        opened: Mutex::default(),
        stream: MemoryShardSource {
            stdout: shard_stream("lab", "codex:lab:1")?,
            stderr: String::new(),
            status: 0,
        },
    };
    hosts.remove("lab")?;
    let mut writer = store.begin_sync_run()?;
    let removed = RemoteImporter::import(&original, &store, &mut writer, &probe);
    assert!(
        probe.opened.lock().unwrap().is_empty(),
        "contacted removed host"
    );
    assert!(removed.is_err());
    hosts.upsert(&original)?;
    let current = hosts.get_by_label("lab")?.unwrap();
    let replaced = RemoteImporter::import(&original, &store, &mut writer, &probe);
    assert!(
        probe.opened.lock().unwrap().is_empty(),
        "contacted stale identity"
    );
    assert!(replaced.is_err());
    assert_eq!(hosts.get_by_label("lab")?.as_ref(), Some(&current));
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 0);

    hosts.set_watermark("lab", Some("2026-08-20T00:00:00Z"))?;
    store.mark_current_token_accounting_for_host("lab", SourceKind::Codex)?;
    let lock = store
        .acquire_worker_lock_with(std::time::Duration::ZERO, llmusage::store::HolderKind::Cli)?;
    let expired = lock.fenced_store();
    let mut stale_writer = expired.begin_sync_run()?;
    drop(lock);
    assert!(RemoteImporter::import(&current, &expired, &mut stale_writer, &probe).is_err());
    assert!(
        probe.opened.lock().unwrap().is_empty(),
        "used expired permit"
    );
    let outcome = RemoteImporter::import(&current, &store, &mut writer, &probe)?;
    writer.finish_sync_run()?;
    assert_eq!(outcome.shards_committed, 1);
    assert_eq!(
        probe.opened.into_inner().unwrap(),
        [(current.added_at, Some("2026-08-18T00:00:00Z".into()), true)]
    );
    assert!(store.current_worker_lock()?.is_none());
    assert_eq!(store.host_source_event_count("lab", SourceKind::Codex)?, 1);
    assert_eq!(
        hosts
            .get_by_label("lab")?
            .unwrap()
            .import_watermark
            .as_deref(),
        Some("2026-08-20T01:00:00Z")
    );
    Ok(())
}
