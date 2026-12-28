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
