use std::{fs, path::Path, process::Command, sync::Arc, time::Duration};

use anyhow::Context;
use llmusage::{AppPaths, Dashboard, HolderKind, SourceKind, Store};

use super::*;
use crate::{model::Reader, scope::Scope};

#[test]
fn ordinary_sync_previews_shared_sources_and_limits() -> anyhow::Result<()> {
    isolated_import("ordinary_sync_previews_shared_sources_and_limits", |root| {
        let paths = AppPaths::with_root(root.join("data"))?;
        fs::write(
            paths.root_dir.join("sync-policy.json"),
            include_bytes!("../../../../../tests/fixtures/policy/subset.json"),
        )?;
        let options = import_preview(&paths).unwrap();
        assert_eq!(options.recent_days(), Some(7));
        assert_eq!(options.parallelism(), Some(2));
        assert_eq!(options.sources().count(), 3);
        assert_eq!(options.hosts().count(), 0);
        Ok(())
    })
}

// Exercise the real source discovery path without mutating the test runner's
// process environment (other GPUI tests can run concurrently).
#[test]
fn import_cancel_close_and_resume() -> anyhow::Result<()> {
    isolated_import("import_cancel_close_and_resume", exercise_import)
}

#[test]
fn missing_input_failed_open_and_mixed_import() -> anyhow::Result<()> {
    isolated_import(
        "missing_input_failed_open_and_mixed_import",
        exercise_outcomes,
    )
}

fn isolated_import(name: &str, exercise: fn(&Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    const CHILD: &str = "LLMUSAGE_NATIVE_SYNC_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        let root = std::env::current_dir()?;
        anyhow::ensure!(root.join("synthetic-only").is_file());
        for key in [
            "HOME",
            "USERPROFILE",
            "CODEX_HOME",
            "LLMUSAGE_HOME",
            "LLMUSAGE_CINDY_SESSION_DIRS",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            anyhow::ensure!(
                Path::new(&std::env::var_os(key).unwrap())
                    .canonicalize()?
                    .starts_with(root.canonicalize()?)
            );
        }
        anyhow::ensure!(std::env::var("LLMUSAGE_PRICING_REFRESH")? == "off");
        exercise(&root)?;
        fs::write(root.join("verified"), b"done")?;
        return Ok(());
    }
    let sandbox = tempfile::tempdir()?;
    let home = sandbox.path();
    anyhow::ensure!(
        !home.as_os_str().as_encoded_bytes().contains(&b','),
        "Cindy fixture path contains a comma"
    );
    fs::write(home.join("synthetic-only"), b"test")?;
    let exe = std::env::current_exe()?;
    assert!(exe.is_file(), "missing test executable {}", exe.display());
    let mut child = Command::new(&exe);
    if name == "remote_failure_partial_commit_and_retry" {
        let fake = home.join(format!("ssh{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new("rustc")
            .arg("../../tests/fixtures/remote/pending_ssh.rs")
            .arg("-o")
            .arg(&fake)
            .status()
            .context("starting rustc to compile the pending_ssh.rs fixture")?;
        anyhow::ensure!(built.success() && fake.is_file());
    }
    child.current_dir(home).env_clear().args([
        "--exact",
        &format!("model::status::tests::{name}"),
        "--nocapture",
    ]);
    for key in ["SYSTEMROOT", "WINDIR", "SYSTEMDRIVE"] {
        if let Some(value) = std::env::var_os(key) {
            child.env(key, value);
        }
    }
    for (key, dir) in [
        ("HOME", ""),
        ("USERPROFILE", ""),
        ("CODEX_HOME", "codex"),
        ("LLMUSAGE_HOME", "data"),
        ("LLMUSAGE_CINDY_SESSION_DIRS", "cindy"),
        ("APPDATA", "roaming"),
        ("LOCALAPPDATA", "local"),
        ("TEMP", "tmp"),
        ("TMP", "tmp"),
    ] {
        fs::create_dir_all(home.join(dir))?;
        child.env(key, home.join(dir));
    }
    let result = child
        .env(CHILD, "1")
        .env("PATH", home)
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .status()
        .with_context(|| format!("starting status fixture {name} with {}", exe.display()))?;
    anyhow::ensure!(result.success() && home.join("verified").is_file());
    Ok(())
}

#[test]
fn scheduled_import_rechecks_saved_grants_and_never_waits_for_manual_work() -> anyhow::Result<()> {
    isolated_import(
        "scheduled_import_rechecks_saved_grants_and_never_waits_for_manual_work",
        |root| {
            use crate::prefs::{self, Edit, Schedule};
            use llmusage::runtime::policy::{PolicyChange, SharedPolicy};

            let paths = Arc::new(AppPaths::discover()?);
            let store = Store::new(&paths)?;
            store.bootstrap()?;
            let session = root.join("codex/sessions/2026");
            fs::create_dir_all(&session)?;
            fs::write(
                session.join("rollout-usage.jsonl"),
                concat!(
                    r#"{"timestamp":"2026-01-02T00:00:00Z","type":"event_msg","payload":{"type":"token_count","#,
                    r#""info":{"last_token_usage":{"input_tokens":10,"output_tokens":3,"total_tokens":13}}}}"#,
                    "\n"
                ),
            )?;
            let policy =
                |sources| SharedPolicy::load(&paths)?.save(&[PolicyChange::Enabled(sources)]);
            policy([SourceKind::Codex].into())?;
            let config = Schedule {
                minutes: Some(15),
                ..Default::default()
            };
            let reader = Reader::default();
            let life = SyncLife::default();
            let tick = || life.scheduled(paths.clone(), config).unwrap();
            let lease = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
            let manual = life
                .start(&reader, paths.clone(), import_preview(&paths).unwrap())
                .unwrap();
            receive(&manual, |phase| matches!(phase, Phase::Waiting(_)));
            assert!(matches!(
                life.scheduled(paths.clone(), config),
                Err(LoadError::Locked)
            ));
            life.cancel();
            assert_eq!(receive(&manual, Phase::terminal), Phase::Cancelled);

            prefs::update(
                &paths,
                Default::default(),
                &[Edit::Schedule {
                    expected: Schedule::default(),
                    value: config,
                }],
            )?;
            for _ in 0..2 {
                let skipped = receive(&tick(), |_| true);
                assert_eq!(skipped, Phase::ScheduleBusy);
                assert_eq!(store.current_worker_lock()?.as_ref(), Some(lease.meta()));
            }
            drop(lease);
            // 缺少输入文件时任务已入场；全关时没有任务，设置返回不应提示报表过期。
            policy([SourceKind::Opencode].into())?;
            let missing = receive(&tick(), Phase::terminal);
            assert_eq!(missing, Phase::Skipped);
            assert!(missing.refreshes_reports_on_finish());
            policy(Default::default())?;
            let disabled = receive(&tick(), Phase::terminal);
            assert_eq!(disabled, Phase::ScheduleNoTargets);
            assert!(!disabled.refreshes_reports_on_finish());
            policy([SourceKind::Codex].into())?;
            assert!(matches!(
                receive(&tick(), Phase::terminal),
                Phase::Completed(Receipt { inserted: 1, .. })
            ));
            assert!(store.current_worker_lock()?.is_none());
            let invalid = || assert_eq!(receive(&tick(), Phase::terminal), Phase::ScheduleInvalid);
            let mut unsaved = config;
            unsaved.ssh = true;
            let attempt = life.scheduled(paths.clone(), unsaved).unwrap();
            assert_eq!(receive(&attempt, Phase::terminal), Phase::ScheduleChanged);
            fs::write(paths.root_dir.join("sync-policy.json"), b"{")?;
            invalid();
            fs::write(paths.root_dir.join("sync-policy.json"), br#"{"version":1}"#)?;
            fs::write(paths.root_dir.join("desktop.json"), b"{")?;
            invalid();
            let late_tick = life.clone();
            life.shutdown()?;
            assert!(matches!(
                late_tick.scheduled(paths.clone(), config),
                Err(LoadError::Cancelled)
            ));
            assert!(store.current_worker_lock()?.is_none());
            Ok(())
        },
    )
}

#[test]
fn input_changed_while_waiting_requires_a_fresh_preview() -> anyhow::Result<()> {
    isolated_import(
        "input_changed_while_waiting_requires_a_fresh_preview",
        |root| {
            use llmusage::runtime::policy::{PolicyChange, SharedPolicy, SourceLocation};

            let paths = Arc::new(AppPaths::discover()?);
            let store = Store::new(&paths)?;
            store.bootstrap()?;
            let folder = root.join("late-input");
            SharedPolicy::load(&paths)?.save(&[
                PolicyChange::Enabled([SourceKind::Claude].into()),
                PolicyChange::Location(
                    SourceKind::Claude,
                    Some(SourceLocation::Folders(vec![folder.clone()])),
                ),
            ])?;
            let life = SyncLife::default();
            let reader = Reader::default();
            let start = || {
                let preview = import_preview(&paths).unwrap();
                life.start(&reader, paths.clone(), preview).unwrap()
            };
            let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
            let pending = start();
            receive(&pending, |p| matches!(p, Phase::Waiting(_)));
            fs::create_dir(&folder)?;
            fs::write(
                folder.join("session.jsonl"),
                r#"{"timestamp":"2026-04-22T02:00:00Z","message":{"model":"claude-sonnet-4","usage":{"input_tokens":10,"output_tokens":3}}}
"#,
            )?;
            drop(lock);
            assert_eq!(
                receive(&pending, Phase::terminal),
                Phase::Failed(crate::model::LoadError::Changed)
            );
            let totals = || Dashboard::open(&store)?.statistics_summary(&Default::default());
            assert_eq!(totals()?.event_count, 0);
            assert!(matches!(
                receive(&start(), Phase::terminal),
                Phase::Completed(Receipt { inserted: 1, .. })
            ));
            assert_eq!(totals()?.total_tokens, 13);
            life.shutdown()
        },
    )
}

#[test]
fn remote_failure_partial_commit_and_retry() -> anyhow::Result<()> {
    isolated_import("remote_failure_partial_commit_and_retry", |root| {
        use llmusage::{
            remote::{ShardRecord, encode_record, source_accounting_versions},
            store::{Host, SyncShard},
        };
        let fake = format!("ssh{}", std::env::consts::EXE_SUFFIX);
        anyhow::ensure!(root.join(fake).is_file());
        anyhow::ensure!(
            Path::new(&std::env::var_os("PATH").unwrap()).canonicalize()? == root.canonicalize()?
        );
        let paths = Arc::new(AppPaths::with_root(root.join("remote"))?);
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        fs::write(
            paths.root_dir.join("sync-policy.json"),
            r#"{"version":1,"sources":{"enabled":[]}}"#,
        )?;
        let host = |name: &str| Host {
            host_id: name.into(),
            label: name.into(),
            transport: "ssh".into(),
            ssh_target: Some(format!("{name}.invalid")),
            command: "llmusage".into(),
            added_at: "2026-01-01T12:00:00Z".into(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        };
        store.hosts().upsert(&host("bench"))?;
        store.mark_current_token_accounting_for_host("bench", SourceKind::Codex)?;
        let life = SyncLife::default();
        let reader = Reader::default();
        fs::write(root.join("mode"), b"complete")?;
        let run = |stream: &str| -> anyhow::Result<Phase> {
            fs::write(root.join("stream"), stream)?;
            let preview = import_preview(&paths).unwrap();
            assert_eq!(preview.sources().count(), 0);
            let events = life.start(&reader, paths.clone(), preview).unwrap();
            Ok(receive(&events, Phase::terminal))
        };
        let failed = run("")?;
        assert_eq!(failed, Phase::RemoteFailed(1));
        let mut shard = SyncShard::new(SourceKind::Codex);
        shard.seen_file_paths.push("/fixture/seen".into());
        let header = ShardRecord::header(
            "2026-08-20T02:00:00Z",
            source_accounting_versions([SourceKind::Codex]),
        );
        let mut stream = format!(
            "{}\n{}\n",
            encode_record(&header)?,
            encode_record(&ShardRecord::Shard { shard })?
        );
        // A committed inventory shard need not change the usage count.
        let interrupted = run(&stream)?;
        assert!(interrupted.refreshes_reports_on_finish());
        assert!(matches!(
            interrupted,
            Phase::Partial(Receipt {
                remote: import::RemoteReport {
                    finished: 0,
                    retained_shards: 1,
                    ..
                },
                ..
            })
        ));
        stream.push_str(&encode_record(&ShardRecord::Trailer {
            sources: vec![],
            parse_issues: Default::default(),
        })?);
        stream.push('\n');
        assert!(matches!(run(&stream)?, Phase::Completed(_)));
        // 同一进程刚完成手动远端同步，定时默认仍不能继承它的授权。
        let scheduled = SyncLife::default();
        let mut config = crate::prefs::Schedule {
            minutes: Some(15),
            ..Default::default()
        };
        let save = |value| {
            crate::prefs::update(
                &paths,
                Default::default(),
                &[crate::prefs::Edit::Schedule {
                    expected: crate::prefs::load(&paths).schedule,
                    value,
                }],
            )
        };
        save(config)?;
        let offline = scheduled.scheduled(paths.clone(), config).unwrap();
        assert_eq!(receive(&offline, Phase::terminal), Phase::ScheduleNoTargets);
        config.ssh = true;
        save(config)?;
        fs::write(root.join("mode"), b"pending")?;
        let closing = scheduled.scheduled(paths.clone(), config).unwrap();
        receive(&closing, |phase| *phase == Phase::Remote);
        assert!(matches!(
            scheduled.start(&reader, paths.clone(), import_preview(&paths).unwrap()),
            Err(LoadError::Locked)
        ));
        scheduled.shutdown()?;
        assert_eq!(receive(&closing, Phase::terminal), Phase::Cancelled);
        assert!(store.current_worker_lock()?.is_none());
        assert!(!root.join("not-stopped").exists());
        fs::write(root.join("mode"), b"complete")?;
        store.hosts().upsert(&host("broken"))?;
        assert!(matches!(
            run(&stream)?,
            Phase::Partial(Receipt {
                remote: import::RemoteReport {
                    finished: 1,
                    expected: 2,
                    ..
                },
                ..
            })
        ));
        life.shutdown()?;
        Ok(())
    })
}

#[test]
fn removed_host_requires_review_but_parser_warning_keeps_partial_result() -> anyhow::Result<()> {
    isolated_import(
        "removed_host_requires_review_but_parser_warning_keeps_partial_result",
        exercise_partial_imports,
    )
}

fn exercise_partial_imports(root: &Path) -> anyhow::Result<()> {
    let paths = Arc::new(AppPaths::with_root(root.join("partial"))?);
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let reader = Reader::default();
    let life = SyncLife::default();
    let start = || {
        let preview = import_preview(&paths).unwrap();
        assert!(!preview.online_pricing());
        life.start(&reader, paths.clone(), preview).unwrap()
    };
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(&file, r#"{"version":1,"sources":{"enabled":[]}}"#)?;
    store.hosts().upsert(&llmusage::store::Host {
        host_id: "test".into(),
        label: "fixture".into(),
        transport: "ssh".into(),
        ssh_target: Some("invalid.local".into()),
        command: "llmusage".into(),
        added_at: "2026-01-01T12:00:00Z".into(),
        last_contacted_at: None,
        last_error: None,
        import_watermark: None,
    })?;
    let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
    let pending = start();
    receive(&pending, |p| matches!(p, Phase::Waiting(_)));
    lock.fenced_store().hosts().remove("test")?;
    assert!(
        store
            .hosts()
            .list()?
            .iter()
            .all(|host| host.host_id == "local")
    );
    drop(lock);
    let removed = receive(&pending, Phase::terminal);
    let folder = root.join("pi");
    fs::create_dir_all(&folder)?;
    fs::write(
        &file,
        serde_json::to_vec(&serde_json::json!({
            "version":1,"sources":{"enabled":["pi"],"paths":{"pi":{"folders":[folder]}}}
        }))?,
    )?;
    let message = |text: &str| {
        serde_json::json!({
            "type":"message","timestamp":"2026-01-02T00:00:00.000Z",
            "message":{"role":"assistant","model":"gpt-5","content":text,"usage":{"input":3,"output":7}}
        })
    };
    fs::write(
        folder.join("sample.jsonl"),
        format!(
            "{}\n{}\n",
            message(&"z".repeat(4 * 1024 * 1024 + 1)),
            message("short")
        ),
    )?;
    let warning = receive(&start(), Phase::terminal);
    life.shutdown()?;
    assert_eq!(removed, Phase::Failed(crate::model::LoadError::Changed));
    assert!(matches!(
        warning,
        Phase::Partial(Receipt {
            issues: 1,
            inserted: 1,
            ..
        })
    ));
    Ok(())
}

fn exercise_outcomes(root: &Path) -> anyhow::Result<()> {
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy, SourceLocation};

    let fixture = llmusage::Fixture::new()?;
    let paths = Arc::new(fixture.paths().clone());
    let store = fixture.store();
    let life = SyncLife::default();
    let reader = Reader::default();
    let input = root.join("synthetic-opencode.db");
    SharedPolicy::load(&paths)?.save(&[
        PolicyChange::Enabled([SourceKind::Opencode].into()),
        PolicyChange::Location(
            SourceKind::Opencode,
            Some(SourceLocation::File(input.clone())),
        ),
    ])?;
    let run = || {
        let events = life
            .start(&reader, paths.clone(), import_preview(&paths).unwrap())
            .unwrap();
        receive(&events, Phase::terminal)
    };
    assert_eq!(run(), Phase::Skipped);
    fs::write(&input, b"sensitive-synthetic invalid sqlite")?;
    let failed = run();

    // Only Claude can contribute new events. Both old ledgers must be skipped
    // even though the OpenCode path still contains an unreadable database.
    let legacy = [SourceKind::Codex, SourceKind::Opencode];
    for (source, tokens) in legacy.into_iter().zip([11, 17]) {
        fixture.seed_event(llmusage::SeedEvent {
            source: source.as_str(),
            event_key: source.as_str(),
            input_tokens: tokens,
            total_tokens: tokens,
            ..Default::default()
        })?;
        store.clear_token_accounting_version(source)?;
        assert!(store.has_legacy_token_accounting(source)?);
    }
    SharedPolicy::load(&paths)?.save(&[PolicyChange::Enabled(legacy.into())])?;
    let protected = run();
    let project = root.join(".claude/projects/synthetic");
    fs::create_dir_all(&project)?;
    let line = serde_json::json!({
        "timestamp": "2026-04-22T02:00:00Z",
        "message": {"model": "claude-sonnet-4", "usage": {
            "input_tokens": 10, "output_tokens": 3, "total_tokens": 13
        }}
    });
    fs::write(project.join("session.jsonl"), format!("{line}\n"))?;
    SharedPolicy::load(&paths)?.save(&[PolicyChange::Enabled(
        [SourceKind::Claude, SourceKind::Codex, SourceKind::Opencode].into(),
    )])?;
    let partial = run();
    life.shutdown()?;
    assert_eq!(
        partial,
        Phase::Partial(Receipt {
            seen: 1,
            inserted: 1,
            stored: 3,
            affected: 2,
            ..Default::default()
        })
    );
    let rows = Dashboard::open(store)?.source_breakdown(&Default::default())?;
    let totals: Vec<_> = rows
        .iter()
        .map(|r| (r.source.as_str(), r.event_count, r.total_tokens))
        .collect();
    assert_eq!(
        totals,
        [("opencode", 1, 17), ("claude", 1, 13), ("codex", 1, 11)]
    );
    for source in legacy {
        assert!(store.has_legacy_token_accounting(source)?);
    }
    assert_eq!(failed, Phase::SourceFailed);
    assert_eq!(protected, Phase::Protected);
    Ok(())
}

fn exercise_import(root: &Path) -> anyhow::Result<()> {
    sync_refuses_a_newer_database_before_taking_a_write_lease()?;
    let paths = Arc::new(AppPaths::discover()?);
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let reader = Reader::default();
    let life = SyncLife::default();
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};
    SharedPolicy::load(&paths)?.save(&[PolicyChange::Enabled([SourceKind::Codex].into())])?;
    let scope = Scope {
        source: "claude".into(),
        preset: "today".into(),
        ..Scope::default()
    };
    let start = |life: &SyncLife| {
        life.start(&reader, paths.clone(), import_preview(&paths).unwrap())
            .unwrap()
    };
    assert!(!import_preview(&paths).unwrap().online_pricing());
    // This child has its own synthetic process environment. Preview-only online
    // grants deliberately never start a job or touch the public network.
    let offline = import_preview(&paths).unwrap();
    unsafe {
        std::env::set_var("LLMUSAGE_PRICING_REFRESH", "on");
    }
    let online = import_preview(&paths).unwrap();
    assert!(online.online_pricing());
    let never = llmusage::JobRegistry::default();
    let mut pinned = store.clone();
    pinned.paths.db_path = pinned.paths.db_path.canonicalize()?;
    assert!(offline.start(&never, &pinned).is_err());
    unsafe {
        std::env::set_var("LLMUSAGE_PRICING_REFRESH", "off");
    }
    assert!(online.start(&never, &pinned).is_err());
    assert!(never.list_recent(1).is_empty());
    assert!(!paths.root_dir.join("pricing-cache-litellm.json").exists());
    let session = root.join("codex/sessions");
    for i in 0..96 {
        let folder = session.join(format!("{i:03}"));
        fs::create_dir_all(&folder)?;
        let line = serde_json::json!({
            "timestamp": format!("2026-01-02T00:{:02}:{:02}Z", i/60, i%60),
            "type":"event_msg", "payload":{"type":"token_count","info":{
                "last_token_usage":{"input_tokens":10,"output_tokens":3,"total_tokens":13}
            }}
        });
        fs::write(folder.join("rollout-usage.jsonl"), format!("{line}\n"))?;
    }
    let totals = || -> anyhow::Result<(i64, i64)> {
        let summary = Dashboard::open(&store)?.statistics_summary(&Default::default())?;
        let cursors = store
            .cursors()
            .load_file_cursors(SourceKind::Codex, "local")?;
        assert_eq!(summary.event_count, cursors.len() as i64);
        assert!(
            cursors
                .values()
                .all(|c| c.offset > 0 && c.offset == c.file_size)
        );
        Ok((summary.event_count, summary.total_tokens))
    };
    let lease = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
    let pending = start(&life);
    let wait = receive(&pending, |p| matches!(p, Phase::Waiting(Some(_))));
    assert!(matches!(wait, Phase::Waiting(Some(holder)) if holder.contains("cli")));
    assert!(
        life.start(&reader, paths.clone(), import_preview(&paths).unwrap())
            .is_err()
    );
    life.cancel();
    assert_eq!(receive(&pending, Phase::terminal), Phase::Cancelled);
    assert_eq!(store.current_worker_lock()?.as_ref(), Some(lease.meta()));
    assert_eq!(totals()?, (0, 0));
    drop(lease);

    // Fail *after* event insertion, at the cursor boundary of the very first
    // shard. Rollback must leave no rows, cursor, or spurious certificate.
    store.open_connection()?.execute_batch(
        "CREATE TRIGGER reject_cursor BEFORE INSERT ON source_cursor
         BEGIN SELECT RAISE(ABORT, 'private synthetic failure'); END;",
    )?;
    let failure = receive(&start(&life), Phase::terminal);
    assert_eq!(failure, Phase::Failed(crate::model::LoadError::Failed));
    assert_eq!(totals()?, (0, 0));
    assert_eq!(store.token_accounting_version(SourceKind::Codex)?, None);
    assert!(store.current_worker_lock()?.is_none());
    store
        .open_connection()?
        .execute_batch("DROP TRIGGER reject_cursor")?;

    let active = start(&life);
    receive(&active, |p| {
        matches!(p, Phase::Progress { imported: 1.., .. })
    });
    life.cancel();
    assert_eq!(receive(&active, Phase::terminal), Phase::Cancelled);
    let (saved, tokens) = totals()?;
    assert!((1..96).contains(&saved));
    assert_eq!(tokens, saved * 13);
    assert!(store.current_worker_lock()?.is_none());

    let closing = start(&life);
    receive(&closing, |p| {
        matches!(p, Phase::Source { .. } | Phase::Progress { .. })
    });
    life.shutdown()?;
    assert_eq!(receive(&closing, Phase::terminal), Phase::Cancelled);
    assert!(store.current_worker_lock()?.is_none());
    assert!(totals()?.0 >= saved);

    let restarted = SyncLife::default();
    assert!(matches!(
        receive(&start(&restarted), Phase::terminal),
        Phase::Completed(_)
    ));
    assert_eq!(totals()?, (96, 1248));
    assert!(matches!(
        receive(&start(&restarted), Phase::terminal),
        Phase::Completed(Receipt { inserted: 0, .. })
    ));
    assert_eq!(totals()?, (96, 1248));
    store.clear_token_accounting_version(SourceKind::Codex)?;
    fs::rename(session.join("000"), root.join("offline"))?;
    // The status report remains filtered even though starting a sync ignores it.
    let legacy = |filter: &Scope| {
        reader
            .status(
                &paths,
                filter,
                "2026-05-09T00:00:00Z".parse().unwrap(),
                Section::Sync,
                0,
                &Default::default(),
            )
            .unwrap()
            .center
            .unwrap()
            .legacy
    };
    assert!(legacy(&scope).is_empty());
    assert_eq!(legacy(&Scope::default()), vec!["codex"]);
    // Protected history was skipped. Reporting "complete" would imply the
    // unavailable source had been scanned successfully.
    assert_eq!(
        receive(&start(&restarted), Phase::terminal),
        Phase::Protected
    );
    assert_eq!(totals()?, (96, 1248));
    assert!(store.has_legacy_token_accounting(SourceKind::Codex)?);
    restarted.shutdown()?;
    assert!(store.current_worker_lock()?.is_none());
    Ok(())
}

fn sync_refuses_a_newer_database_before_taking_a_write_lease() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let paths = Arc::new(AppPaths::with_root(root.path().to_owned())?);
    rusqlite::Connection::open(&paths.db_path)?.execute_batch(
        "CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT);
         INSERT INTO meta VALUES ('schema_version','999999');",
    )?;
    let original = fs::read(&paths.db_path)?;
    let life = SyncLife::default();
    let rx = life
        .start(
            &Reader::default(),
            paths.clone(),
            import_preview(&paths).unwrap(),
        )
        .unwrap();
    assert_eq!(
        receive(&rx, Phase::terminal),
        Phase::Failed(crate::model::LoadError::TooNew)
    );
    life.shutdown()?;
    assert_eq!(fs::read(&paths.db_path)?, original);
    Ok(())
}

#[test]
fn status_keeps_all_groups_prices_and_filtered_rows() -> anyhow::Result<()> {
    let fixture = llmusage::Fixture::new()?;
    for i in 0..11 {
        let event = format!("event-{i}");
        let model = format!("synthetic-{i}");
        fixture.seed_event(llmusage::SeedEvent {
            event_key: &event,
            model: &model,
            project_hash: if i < 10 { "a" } else { "b" },
            total_tokens: 10 + i,
            input_tokens: 10 + i,
            pricing_status: if i == 10 { "static" } else { "unpriced" },
            ..Default::default()
        })?;
    }
    let reader = Reader::default();
    let load = |section, page, scope: &Scope| {
        reader
            .status(
                fixture.paths(),
                scope,
                "2026-05-09T00:00:00Z".parse().unwrap(),
                section,
                page,
                &Default::default(),
            )
            .unwrap()
    };
    let scope = Scope {
        timezone: "UTC".into(),
        ..Scope::default()
    };
    for section in [
        Section::Trends,
        Section::Models,
        Section::Costs,
        Section::Sources,
        Section::Hosts,
        Section::Projects,
    ] {
        let first = load(section, 0, &scope);
        let mut tokens = first.rows.iter().map(|row| row.tokens).sum::<i64>();
        for page in 1..first.count.div_ceil(PAGE_SIZE) {
            tokens += load(section, page, &scope)
                .rows
                .iter()
                .map(|row| row.tokens)
                .sum::<i64>();
        }
        assert_eq!(tokens, 165, "{section:?}");
    }
    let costs = load(Section::Costs, 0, &scope);
    assert!(matches!(
        costs.rows[0].detail,
        Detail::Cost {
            priced: 1,
            usd: Some(0.0)
        }
    ));
    assert!(matches!(
        costs.rows[1].detail,
        Detail::Cost {
            priced: 0,
            usd: None
        }
    ));
    let projects = load(Section::Projects, 0, &scope);
    let filtered = projects.rows[1].filter(&scope).unwrap();
    assert_eq!(filtered.project_hash, "b");
    let hosts = load(Section::Hosts, 0, &filtered);
    let narrowed = hosts.rows[0].filter(&filtered).unwrap();
    assert_eq!(narrowed.host_id, "local");
    assert_eq!(narrowed.project_hash, "b");
    assert_eq!(load(Section::Models, 0, &narrowed).rows[0].tokens, 20);
    Ok(())
}

#[test]
fn failed_diagnostics_do_not_expose_stored_private_details() -> anyhow::Result<()> {
    let fixture = llmusage::Fixture::new()?;
    let log = fixture.store().run_log();
    let failed = log.record_run_start("sync")?;
    log.finish_run(
        failed,
        "failed",
        Some("private prompt"),
        Some("token=secret"),
    )?;
    let reader = Reader::default();
    let inspect = |section| {
        reader
            .status(
                fixture.paths(),
                &Scope::default(),
                "2026-05-09T00:00:00Z".parse().unwrap(),
                section,
                0,
                &Default::default(),
            )
            .unwrap()
    };
    let report = inspect(Section::Diagnostics);
    assert!(report.failures.iter().any(|run| run.status == "failed"));
    assert!(!format!("{:?}", report.failures).contains("secret"));
    let center = inspect(Section::Sync);
    assert_eq!(center.center.unwrap().last.unwrap().status, "failed");
    let lock = fixture
        .store()
        .acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
    assert!(inspect(Section::Sync).holder.unwrap().contains("cli"));
    drop(lock);
    assert!(inspect(Section::Sync).holder.is_none());
    Ok(())
}

fn receive(events: &async_channel::Receiver<Phase>, until: impl Fn(&Phase) -> bool) -> Phase {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let p = events
                    .recv()
                    .await
                    .expect("sync terminated without an outcome");
                if until(&p) {
                    return p;
                }
                assert!(!p.terminal(), "unexpected terminal phase {p:?}");
            }
        })
        .await
        .expect("sync did not respond")
    })
}
