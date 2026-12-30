use super::*;
use crate::runtime::policy::SharedPolicy;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn leaving_while_settings_are_saving_stops_before_login_or_http() -> anyhow::Result<()> {
    let _lock = ENV_LOCK.lock().await;
    let _env = isolate_credential_env();
    let home = tempfile::tempdir()?;
    write_creds(home.path());
    let (base, hits, server) = spawn_server(StatusCode::OK).await;
    let context = ctx(home.path(), &base);
    let cancel = CancellationToken::new();
    PROBES.set([0; 4]);

    let writer = SharedPolicy::writer_lock(home.path())?;
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let exit = cancel.clone();
    // 同步读锁会卡住整个单线程运行时。独立线程在这种情况下先取消，再解锁。
    let holder = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_secs(2)).is_err() {
            exit.cancel();
        }
        drop(writer);
    });
    let mut request = std::pin::pin!(fetch_all_cancellable(&context, false, None, || {
        cancel.is_cancelled()
    }));
    tokio::select! {
        biased;
        _ = &mut request => panic!("quota must wait for the settings save"),
        _ = std::future::ready(()) => cancel.cancel(),
    }
    let stopped = tokio::time::timeout(Duration::from_millis(500), request).await;
    let still_locked = release.send(()).is_ok();
    holder.join().unwrap();
    assert_eq!(PROBES.get(), [0; 4]);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert!(still_locked, "quota blocked the runtime until unlock");
    assert!(stopped?.outcome.report.outputs.is_empty());
    assert!(!context.cache_path.as_ref().unwrap().exists());

    let retry = fetch_all(&context, false).await;
    assert_eq!(retry.report.outputs.len(), 4);
    assert_eq!(PROBES.get(), [1; 4]);
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn expired_worker_budget_never_opens_logins_or_contacts_providers() -> anyhow::Result<()> {
    let _lock = ENV_LOCK.lock().await;
    let _env = isolate_credential_env();
    let home = tempfile::tempdir()?;
    write_creds(home.path());
    let (base, hits, server) = spawn_server(StatusCode::OK).await;
    let context = ctx(home.path(), &base);
    PROBES.set([0; 4]);
    let result = fetch_all_with_provider_deadline(&context, true, Instant::now()).await;
    assert_eq!(PROBES.get(), [0; 4]);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert!(result.outcome.report.outputs.is_empty());
    server.abort();
    Ok(())
}

#[tokio::test]
async fn leaving_during_cache_publication_stops_before_readers_unlock() -> anyhow::Result<()> {
    let _lock = ENV_LOCK.lock().await;
    let _env = isolate_credential_env();
    let home = tempfile::tempdir()?;
    let (base, hits, server) = spawn_server(StatusCode::OK).await;
    let context = ctx(home.path(), &base);
    let reader = SharedPolicy::writer_lock(home.path())?;
    reader.unlock()?;
    reader.lock_shared()?;
    let cancel = CancellationToken::new();
    let mut request = std::pin::pin!(fetch_all_cancellable(&context, true, None, || {
        cancel.is_cancelled()
    }));
    tokio::select! {
        biased;
        _ = &mut request => panic!("cache must wait for the reader"),
        _ = std::future::ready(()) => cancel.cancel(),
    }
    tokio::time::timeout(Duration::from_millis(500), request).await?;
    assert!(!context.cache_path.as_ref().unwrap().exists());
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    drop(reader);
    fetch_all(&context, true).await;
    assert!(context.cache_path.as_ref().unwrap().is_file());
    server.abort();
    Ok(())
}
