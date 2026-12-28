use super::*;
use llmusage::{AppPaths, JobRegistry, sync::SyncPreview};

#[tokio::test]
async fn no_targets_and_modified_preview_never_enter_the_worker() -> Result<()> {
    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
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
    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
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

    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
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
    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().join("profile"))?;
    fs::create_dir_all(&paths.root_dir)?;
    let file = paths.root_dir.join("sync-policy.json");
    let select = |name: &str| -> Result<()> {
        let folder = home.path().join(name);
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
    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().join("profile"))?;
    fs::create_dir_all(&paths.root_dir)?;
    let folder = home.path().join("data");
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

#[test]
fn busy_sync_settings_cannot_queue_a_late_write() -> Result<()> {
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};

    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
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
    let home = TempDir::new()?;
    let paths = AppPaths::with_root(home.path().to_owned())?;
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
