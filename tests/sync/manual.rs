use super::*;
use llmusage::{AppPaths, JobRegistry, sync::SyncPreview};

fn isolated_profile() -> Result<(Fixture, AppPaths)> {
    let fixture = Fixture::new()?;
    anyhow::ensure!(
        !fixture.home.as_os_str().as_encoded_bytes().contains(&b','),
        "Cindy fixture path contains a comma"
    );
    let paths = AppPaths::with_root(fixture.home.join("profile"))?;
    fs::create_dir_all(&paths.root_dir)?;
    Ok((fixture, paths))
}

#[test]
fn scheduled_ticks_never_queue_behind_an_external_writer() -> Result<()> {
    use llmusage::{JobStatus, sync::SyncBusy};
    use std::{
        env,
        io::{BufRead, BufReader, Read},
        process::Command,
    };

    const HOLDER: &str = "LLMUSAGE_TEST_SCHEDULE_HOLDER";
    if env::var_os(HOLDER).is_some() {
        let store = Store::new(&AppPaths::with_root(env::current_dir()?)?)?;
        let _lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || tx.send(std::io::stdin().read_exact(&mut [0])).ok());
        println!("writer ready");
        std::io::stdout().flush()?;
        rx.recv_timeout(Duration::from_secs(5))??;
        return Ok(());
    }

    let (_fixture, paths) = isolated_profile()?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    fs::write(
        paths.root_dir.join("sync-policy.json"),
        r#"{"version":1,"sources":{"enabled":["pi"]}}"#,
    )?;
    let exe = env::current_exe()?;
    anyhow::ensure!(exe.is_file(), "missing sync test binary");
    let mut command = Command::new(exe);
    command
        .args([
            "--exact",
            "manual::scheduled_ticks_never_queue_behind_an_external_writer",
            "--nocapture",
        ])
        .env_clear()
        .env(HOLDER, "1")
        .env("HOME", &paths.root_dir)
        .env("USERPROFILE", &paths.root_dir)
        .env("LLMUSAGE_HOME", &paths.root_dir)
        .env("LLMUSAGE_CINDY_SESSION_DIRS", paths.root_dir.join("cindy"))
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .current_dir(&paths.root_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    #[cfg(windows)]
    command.env("SystemRoot", env::var_os("SystemRoot").unwrap());
    let mut child = command.spawn()?;
    let ready = BufReader::new(child.stdout.as_mut().unwrap())
        .lines()
        .any(|line| line.is_ok_and(|s| s.ends_with("writer ready")));
    let jobs = JobRegistry::default();
    let runtime = tokio::runtime::Runtime::new()?;
    let _enter = runtime.enter();
    let attempts =
        [15, 30].map(|_| SyncPreview::scheduled(&store, false, false)?.start(&jobs, &store));
    child.stdin.take().unwrap().write_all(&[1])?;
    assert!(child.wait()?.success() && ready);
    for result in attempts {
        assert!(result.unwrap_err().is::<SyncBusy>());
    }
    assert!(jobs.list_recent(1).is_empty());
    assert!(store.current_worker_lock()?.is_none());

    let (id, mut events) = SyncPreview::scheduled(&store, false, false)?.start(&jobs, &store)?;
    runtime.block_on(async {
        while let Some(event) = events.recv().await {
            assert!(!matches!(event, SyncEvent::LockWaiting { .. }));
        }
    });
    assert_eq!(jobs.snapshot(&id).unwrap().status, JobStatus::Completed);
    assert_eq!(jobs.list_recent(0).len(), 1);
    Ok(())
}

#[tokio::test]
async fn scheduled_and_manual_jobs_share_one_slot_and_cancel_only_the_owner() -> Result<()> {
    use llmusage::{
        JobStatus,
        sync::{SyncBusy, SyncExecutor, SyncRunOptions, SyncSummary, executor::BoxFuture},
    };
    use std::sync::{Arc, Barrier};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    struct UntilCancelled(mpsc::UnboundedSender<(Option<u32>, Option<usize>)>);
    impl SyncExecutor for UntilCancelled {
        fn run_once<'a>(
            &'a self,
            _: &'a AppContext,
            _: &'a Store,
            _: u64,
            options: &'a SyncRunOptions,
            _: Option<&'a mut mpsc::Sender<SyncEvent>>,
            cancel: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<SyncSummary>> {
            Box::pin(async move {
                self.0.send((options.recent_days, options.parallelism))?;
                tokio::time::timeout(Duration::from_secs(5), cancel.cancelled()).await?;
                Ok(SyncSummary {
                    sources: vec![],
                    total_seen: 0,
                    total_inserted: 0,
                    stored_events: 0,
                })
            })
        }
    }

    let (_fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(&file, include_bytes!("../fixtures/policy/subset.json"))?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let (tx, mut entered) = mpsc::unbounded_channel();
    let jobs = JobRegistry::new(Arc::new(UntilCancelled(tx)));
    let manual = SyncPreview::load(&store)?;
    let scheduled = SyncPreview::scheduled(&store, false, false)?;
    let gate = Barrier::new(2);
    let runtime = tokio::runtime::Handle::current();
    let race = |preview: &SyncPreview| {
        let _enter = runtime.enter();
        gate.wait();
        preview.start(&jobs, &store)
    };
    let (first, mut events) = thread::scope(|scope| {
        let other = scope.spawn(|| race(&manual));
        let tick = race(&scheduled);
        match (other.join().unwrap(), tick) {
            (Ok(started), Err(error)) if error.is::<SyncBusy>() => started,
            (Err(error), Ok(started)) if error.is::<llmusage::JobStartError>() => started,
            _ => panic!("expected a single admission"),
        }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        assert_eq!(entered.recv().await, Some((Some(7), Some(2))));
        assert!(scheduled.start(&jobs, &store).unwrap_err().is::<SyncBusy>());
        assert_eq!(jobs.list_recent(0).len(), 1);
        assert!(jobs.cancel(&first));
        while events.recv().await.is_some() {}
        assert_eq!(jobs.snapshot(&first).unwrap().status, JobStatus::Cancelled);

        fs::write(&file, r#"{"version":1,"sync":{"parallelism":3}}"#)?;
        assert!(scheduled.start(&jobs, &store).is_err());
        let fresh = SyncPreview::scheduled(&store, false, false)?;
        let (second, mut events) = fresh.start(&jobs, &store)?;
        assert_eq!(entered.recv().await, Some((None, Some(3))));
        assert!(jobs.cancel(&first));
        assert_eq!(jobs.snapshot(&second).unwrap().status, JobStatus::Running);
        assert!(jobs.cancel(&second));
        while events.recv().await.is_some() {}
        assert_eq!(jobs.snapshot(&second).unwrap().status, JobStatus::Cancelled);
        assert!(store.current_worker_lock()?.is_none());
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn no_targets_and_modified_preview_never_enter_the_worker() -> Result<()> {
    let (_fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(
        &file,
        include_bytes!("../fixtures/policy/all-disabled.json"),
    )?;
    let store = Store::new(&paths)?;
    let jobs = JobRegistry::default();
    let empty = SyncPreview::load(&store)?;
    assert!(!empty.has_targets());
    assert!(!empty.online_pricing());
    assert!(empty.start(&jobs, &store).is_err());
    fs::write(&file, include_bytes!("../fixtures/policy/subset.json"))?;
    let approval = SyncPreview::load(&store)?;
    assert_eq!(approval.recent_days(), Some(7));
    assert_eq!(approval.parallelism(), Some(2));
    assert!(approval.has_targets());
    fs::write(&file, r#"{"version":1}"#)?;
    assert!(approval.start(&jobs, &store).is_err());
    assert!(jobs.list_recent(5).is_empty());
    assert!(!paths.db_path.exists());
    Ok(())
}

#[tokio::test]
async fn remote_only_requires_the_confirmed_identity() -> Result<()> {
    let (_fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(file, r#"{"version":1,"sources":{"enabled":[]}}"#)?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let mut host = llmusage::store::Host {
        host_id: "test".into(),
        label: "fixture".into(),
        transport: "ssh".into(),
        ssh_target: Some("invalid.local".into()),
        command: "llmusage".into(),
        added_at: "2026-01-01T12:00:00Z".into(),
        last_contacted_at: None,
        last_error: None,
        import_watermark: None,
    };
    store.hosts().upsert(&host)?;
    let remote = SyncPreview::load(&store)?;
    assert!(remote.has_targets());
    assert_eq!(remote.sources().count(), 0);
    assert_eq!(remote.hosts().collect::<Vec<_>>(), ["fixture"]);
    host.ssh_target = Some("new.invalid".into());
    store.hosts().upsert(&host)?;
    let jobs = JobRegistry::default();
    assert!(remote.start(&jobs, &store).is_err());
    assert!(jobs.list_recent(1).is_empty());
    Ok(())
}

#[tokio::test]
async fn a_late_cancel_receipt_cannot_change_the_next_confirmed_job() -> Result<()> {
    use llmusage::JobStatus;
    use tokio::time::{sleep, timeout};

    let (_fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(&file, include_bytes!("../fixtures/policy/subset.json"))?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let blocker = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
    let preview = SyncPreview::load(&store)?;
    let jobs = JobRegistry::default();

    timeout(Duration::from_secs(5), async {
        let (first, mut old) = preview.start(&jobs, &store)?;
        assert!(matches!(old.recv().await, Some(SyncEvent::Started { job_id, .. }) if job_id == first));
        assert!(matches!(old.recv().await, Some(SyncEvent::LockWaiting { .. })));
        assert!(preview.start(&jobs, &store).is_err());
        assert!(jobs.cancel(&first));
        assert_eq!(jobs.snapshot(&first).unwrap().status, JobStatus::Cancelling);

        // Leave the old event receiver unread until the next job is active.
        while jobs.snapshot(&first).unwrap().finished_at.is_none() {
            sleep(Duration::from_millis(10)).await;
        }
        let (second, mut current) = preview.start(&jobs, &store)?;
        assert_ne!(first, second);
        assert!(matches!(current.recv().await, Some(SyncEvent::Started { job_id, .. }) if job_id == second));
        assert!(matches!(current.recv().await, Some(SyncEvent::LockWaiting { .. })));
        assert!(matches!(old.recv().await, Some(SyncEvent::Cancelled)));
        jobs.cancel(&first);
        assert_eq!(jobs.snapshot(&first).unwrap().status, JobStatus::Cancelled);
        assert_eq!(jobs.snapshot(&second).unwrap().status, JobStatus::Running);
        assert!(jobs.cancel(&second));
        while jobs.snapshot(&second).unwrap().finished_at.is_none() {
            sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(jobs.snapshot(&second).unwrap().status, JobStatus::Cancelled);
        assert_eq!(store.current_worker_lock()?.as_ref(), Some(blocker.meta()));
        Ok::<(), anyhow::Error>(())
    }).await??;
    Ok(())
}

#[tokio::test]
async fn changed_root_with_the_same_display_count_requires_new_confirmation() -> Result<()> {
    let (fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    let select = |name: &str| -> Result<()> {
        let folder = fixture.home.join(name);
        fs::create_dir_all(&folder)?;
        let policy = serde_json::json!({
            "version": 1,
            "sources": {"enabled": ["pi"], "paths": {"pi": {"folders": [folder]}}}
        });
        fs::write(&file, serde_json::to_vec(&policy)?)?;
        Ok(())
    };

    let store = Store::new(&paths)?;
    let jobs = JobRegistry::default();
    select("first")?;
    let original = SyncPreview::load(&store)?;
    select("second")?;
    let changed = SyncPreview::load(&store)?;
    assert_eq!(
        original.sources().collect::<Vec<_>>(),
        changed.sources().collect::<Vec<_>>()
    );
    assert!(original.start(&jobs, &store).is_err());
    assert!(jobs.list_recent(1).is_empty());
    assert!(!paths.db_path.exists());
    Ok(())
}

#[tokio::test]
async fn opencode_channel_selection_cannot_change_between_preview_and_start() -> Result<()> {
    let (fixture, paths) = isolated_profile()?;
    // Fixture 已隔离并保存两个 OpenCode 覆盖项；此处必须使用策略指定的目录。
    unsafe { std::env::remove_var("OPENCODE_HOME") };
    let folder = fixture.home.join("data");
    fs::create_dir_all(&folder)?;
    let policy = serde_json::json!({
      "version":1,"sources":{"enabled":["opencode"],"paths":{"opencode":{"folders":[folder]}}}
    });
    fs::write(
        paths.root_dir.join("sync-policy.json"),
        serde_json::to_vec(&policy)?,
    )?;
    fs::write(folder.join("opencode-nightly.db"), "")?;
    let store = Store::new(&paths)?;
    let preview = SyncPreview::load(&store)?;
    fs::write(folder.join("opencode.db"), "")?;
    let jobs = JobRegistry::default();
    assert!(
        preview.start(&jobs, &store).is_err(),
        "admitted a newly preferred OpenCode database"
    );
    assert!(jobs.list_recent(1).is_empty());
    assert!(!paths.db_path.exists());
    Ok(())
}

fn while_policy_locked<T>(paths: &AppPaths, attempt: impl FnOnce() -> T) -> Result<T> {
    let lock = fs::File::create(paths.root_dir.join("sync-policy.lock"))?;
    lock.lock()?;
    let (release, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let done = wait.recv_timeout(Duration::from_secs(2));
        drop(lock);
        done.is_ok()
    });
    let result = attempt();
    let _ = release.send(());
    assert!(
        holder.join().unwrap(),
        "operation waited for the policy lock"
    );
    Ok(result)
}

#[tokio::test]
async fn scheduled_lock_contention_is_distinct_from_damaged_settings() -> Result<()> {
    use llmusage::sync::SyncBusy;

    let (_fixture, paths) = isolated_profile()?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    let jobs = JobRegistry::default();
    let file = paths.root_dir.join("sync-policy.json");
    fs::write(&file, include_bytes!("../fixtures/policy/subset.json"))?;
    let tick = SyncPreview::scheduled(&store, true, false)?;
    let busy = while_policy_locked(&paths, || tick.start(&jobs, &store))?;
    assert!(busy.unwrap_err().is::<SyncBusy>());

    // SQLite 的写事务可能早于 worker_lock 行。不能阻塞到事务结束再抢占。
    let conn = store.open_connection()?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let (release, wait) = std::sync::mpsc::channel();
    let owner = thread::spawn(move || {
        let done = wait.recv_timeout(Duration::from_secs(2));
        drop(conn);
        done.is_ok()
    });
    let result = tick.start(&jobs, &store);
    let _ = release.send(());
    assert!(owner.join().unwrap(), "scheduled start waited on SQLite");
    assert!(result.unwrap_err().is::<SyncBusy>());

    fs::write(&file, b"{")?;
    let damaged = tick.start(&jobs, &store).unwrap_err();
    assert!(!damaged.is::<SyncBusy>());
    assert!(SyncPreview::scheduled(&store, false, false).is_err());
    assert_eq!(fs::read(&file)?, b"{");
    assert!(jobs.list_recent(1).is_empty());
    Ok(())
}

#[test]
fn busy_sync_settings_cannot_queue_a_late_write() -> Result<()> {
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};

    let (_fixture, paths) = isolated_profile()?;
    let file = paths.root_dir.join("sync-policy.json");
    let initial = include_bytes!("../fixtures/policy/subset.json");
    fs::write(&file, initial)?;
    let policy = SharedPolicy::try_load(&paths)?;
    let changes = [PolicyChange::RecentDays(Some(28))];
    assert!(while_policy_locked(&paths, || policy.try_save(&changes))?.is_err());
    assert_eq!(fs::read(&file)?, initial);
    let saved = policy.try_save(&changes)?;
    assert_eq!(saved.recent_days(), Some(28));
    assert_eq!(saved.parallelism(), Some(2));
    assert!(
        policy
            .try_save(&[PolicyChange::RecentDays(Some(15))])
            .is_err()
    );
    assert_eq!(SharedPolicy::load(&paths)?.recent_days(), Some(28));
    Ok(())
}

#[tokio::test]
async fn contended_policy_lock_cannot_hold_an_unregistered_job() -> Result<()> {
    let (_fixture, paths) = isolated_profile()?;
    fs::write(
        paths.root_dir.join("sync-policy.json"),
        include_bytes!("../fixtures/policy/subset.json"),
    )?;
    let store = Store::new(&paths)?;
    let preview = SyncPreview::load(&store)?;
    let jobs = JobRegistry::default();
    assert!(while_policy_locked(&paths, || preview.start(&jobs, &store))?.is_err());
    assert!(jobs.list_recent(1).is_empty());
    assert!(SyncPreview::load(&store)?.has_targets());
    Ok(())
}
