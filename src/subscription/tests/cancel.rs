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
async fn quota_fast_results_survive_reader_wait_within_provider_deadline() -> anyhow::Result<()> {
    let _lock = ENV_LOCK.lock().await;
    let _env = isolate_credential_env();
    let home = tempfile::tempdir()?;
    write_creds(home.path());
    let paths = crate::AppPaths::with_root(home.path().to_owned())?;
    let (base, hits, server) = spawn_server(StatusCode::OK).await;
    let context = ctx(home.path(), &base);

    // 服务商均立即返回，另一端持有的读锁只阻塞发布，释放时查询期限仍充裕。
    let (_, reader) = SharedPolicy::try_quota_snapshot(&paths)?.unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let (live, ()) = tokio::join!(
        biased;
        fetch_all_with_provider_deadline(&context, true, deadline),
        async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert_eq!(hits.load(Ordering::SeqCst), 5);
            assert!(deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(1));
            drop(reader);
        }
    );
    assert!(live.access.valid());
    assert!(!live.outcome.cache_hit);
    assert_eq!(live.outcome.report.outputs.len(), 4);

    let cached = fetch_all(&context, false).await;
    assert!(cached.cache_hit);
    assert_eq!(cached.report, live.outcome.report);
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn quota_provider_timeout_keeps_success_after_reader_unlocks() -> anyhow::Result<()> {
    use crate::runtime::policy::PolicyChange;

    let _lock = ENV_LOCK.lock().await;
    let _env = isolate_credential_env();
    let home = tempfile::tempdir()?;
    write_creds(home.path());
    let paths = crate::AppPaths::with_root(home.path().to_owned())?;
    SharedPolicy::load(&paths)?
        .save(&["claude", "codex"].map(|id| PolicyChange::QuotaEnabled(id.into(), false)))?;
    let (base, hits, server) = spawn_server(StatusCode::OK).await;
    let mut context = ctx(home.path(), &base);
    let stalled = TcpListener::bind("127.0.0.1:0").await?;
    context.endpoints.grok_task_usage = format!("http://{}/slow", stalled.local_addr()?);

    // 另一端读策略不阻塞请求，但占用共享锁直到 Grok 超时后才放行缓存发布。
    let (_, reader) = SharedPolicy::try_quota_snapshot(&paths)?.unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    let (live, ()) = tokio::join!(
        biased;
        fetch_all_with_provider_deadline(&context, true, deadline),
        async {
            let _connection = tokio::time::timeout_at(deadline.into(), stalled.accept())
                .await
                .unwrap()
                .unwrap();
            tokio::time::sleep_until((deadline + Duration::from_millis(25)).into()).await;
            drop(reader);
        }
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(live.access.valid());
    assert!(!live.outcome.cache_hit);
    assert_eq!(live.outcome.report.outputs[0].provider, "Kimi");
    assert_eq!(
        live.outcome.report.outputs[0].metrics[0].remaining_percent,
        34.
    );
    assert_eq!(live.outcome.report.diagnostics[0].provider, "Grok Build");
    assert_eq!(live.diagnostic(0), Some(&DiagnosticHint::Timeout));

    let cached = fetch_all_with_presentation(&context, false).await;
    assert!(cached.outcome.cache_hit);
    assert_eq!(cached.outcome.report, live.outcome.report);
    assert_eq!(cached.diagnostic(0), Some(&DiagnosticHint::Timeout));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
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
