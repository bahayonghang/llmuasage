use std::{fs, path::Path, process::Command, sync::Arc, time::Duration};

use llmusage::{AppPaths, Dashboard, HolderKind, SourceKind, Store};

use super::*;
use crate::{model::Reader, scope::Scope};

#[test]
fn ordinary_sync_ignores_every_report_preset_and_source() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
    std::fs::write(
        paths.root_dir.join("sync-policy.json"),
        include_bytes!("../../../../../tests/fixtures/policy/subset.json"),
    )?;
    for preset in ["today", "rolling24h", "1d", "7d", "30d", "all", "custom"] {
        let options = import_preview(
            &paths,
            &Scope {
                source: "codex".into(),
                model: "other-model".into(),
                project_hash: "other-project".into(),
                host_id: "other-host".into(),
                preset: preset.into(),
                since: "2026-01-01".into(),
                until: "2026-01-03".into(),
                ..Scope::default()
            },
        )
        .unwrap();
        assert_eq!(options.recent_days(), Some(7));
        assert_eq!(options.parallelism(), Some(2));
        assert_eq!(options.sources().count(), 3);
        assert_eq!(options.hosts().count(), 0);
    }
    Ok(())
}

// Exercise the real source discovery path without mutating the test runner's
// process environment (other GPUI tests can run concurrently).
#[test]
fn import_cancel_close_and_resume() -> anyhow::Result<()> {
    const CHILD: &str = "LLMUSAGE_NATIVE_SYNC_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        let root = std::env::current_dir()?;
        anyhow::ensure!(root.join("synthetic-only").is_file());
        for key in [
            "HOME",
            "USERPROFILE",
            "CODEX_HOME",
            "LLMUSAGE_HOME",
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
        sync_refuses_a_newer_database_before_taking_a_write_lease()?;
        exercise_import(&root)?;
        exercise_partial_imports(&root)?;
        fs::write(root.join("verified"), b"done")?;
        return Ok(());
    }
    let sandbox = tempfile::tempdir()?;
    let home = sandbox.path();
    fs::write(home.join("synthetic-only"), b"test")?;
    let mut child = Command::new(std::env::current_exe()?);
    child.current_dir(home).env_clear().args([
        "--exact",
        "model::status::tests::import_cancel_close_and_resume",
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
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .status()?;
    anyhow::ensure!(result.success() && home.join("verified").is_file());
    Ok(())
}

fn exercise_partial_imports(root: &Path) -> anyhow::Result<()> {
    let paths = Arc::new(AppPaths::with_root(root.join("partial"))?);
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let reader = Reader::default();
    let life = SyncLife::default();
    let start = || {
        let preview = import_preview(&paths, &Scope::default()).unwrap();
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
    assert!(
        matches!(removed, Phase::Completed { partial: true, .. })
            && matches!(
                warning,
                Phase::Completed {
                    partial: true,
                    issues: 1,
                    inserted: 1,
                    ..
                }
            ),
        "removed host: {removed:?}, parser warning: {warning:?}"
    );
    Ok(())
}

fn exercise_import(root: &Path) -> anyhow::Result<()> {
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
        life.start(
            &reader,
            paths.clone(),
            import_preview(&paths, &scope).unwrap(),
        )
        .unwrap()
    };
    assert!(!import_preview(&paths, &scope).unwrap().online_pricing());
    // This child has its own synthetic process environment. Preview-only online
    // grants deliberately never start a job or touch the public network.
    let offline = import_preview(&paths, &scope).unwrap();
    unsafe {
        std::env::set_var("LLMUSAGE_PRICING_REFRESH", "on");
    }
    let online = import_preview(&paths, &scope).unwrap();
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
        life.start(
            &reader,
            paths.clone(),
            import_preview(&paths, &scope).unwrap()
        )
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
        Phase::Completed { .. }
    ));
    assert_eq!(totals()?, (96, 1248));
    assert!(matches!(
        receive(&start(&restarted), Phase::terminal),
        Phase::Completed { inserted: 0, .. }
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
    assert!(matches!(
        receive(&start(&restarted), Phase::terminal),
        Phase::Completed { inserted: 0, .. }
    ));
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
            import_preview(&paths, &Scope::default()).unwrap(),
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
