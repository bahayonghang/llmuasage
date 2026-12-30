//! 同一进程先手动联网再切换定时授权。仅子进程持有合成配置、回环端点和 SSH 替身。
use std::{
    env, fs,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    process::Command,
    sync::{Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use axum::{Router, http::StatusCode, routing::get};
use tokio::{net::TcpListener, sync::mpsc};

use super::{JobEvent, JobRegistry, JobStatus, SyncPreview, enable_live_pricing_refresh};
use crate::{
    AppPaths, SourceKind, Store,
    remote::{
        HandshakeResponse, ManagedHosts, ShardRecord, SshOperation, encode_record,
        source_accounting_versions,
    },
    runtime::policy::{PolicyChange, SharedPolicy},
    subscription::QUOTA_FETCHES,
};

static ENDPOINT: Mutex<Option<SocketAddr>> = Mutex::new(None);

pub(super) fn pricing_url(url: &str) -> String {
    let endpoint = ENDPOINT
        .lock()
        .unwrap()
        .expect("missing loopback pricing server");
    let source = match url {
        super::pricing_refresh::LITELLM_PRICING_URL => "litellm",
        super::pricing_refresh::MODELS_DEV_URL => "models",
        _ => panic!("unexpected pricing source"),
    };
    format!("http://{endpoint}/{source}")
}

#[test]
fn scheduled_network_grants_are_per_run() -> Result<()> {
    const CHILD: &str = "LLMUSAGE_TEST_SCHEDULE_NETWORK";
    let binary = format!("ssh{}", env::consts::EXE_SUFFIX);
    if env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir()?;
        let root = home.path().canonicalize()?;
        ensure!(
            !root.as_os_str().as_encoded_bytes().contains(&b','),
            "Cindy fixture path contains a comma"
        );
        let ssh = root.join(binary);
        let built = Command::new("rustc")
            .arg("tests/fixtures/remote/pending_ssh.rs")
            .arg("-o")
            .arg(&ssh)
            .status()
            .context("compiling the isolated SSH fixture")?;
        ensure!(built.success() && ssh.is_file());
        let exe = env::current_exe()?;
        ensure!(exe.is_file(), "missing library test binary");
        let mut child = Command::new(exe);
        child
            .args([
                "--exact",
                "sync::scheduled_tests::scheduled_network_grants_are_per_run",
                "--nocapture",
            ])
            .env_clear()
            .current_dir(&root)
            .env(CHILD, "1")
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .env("PATH", &root)
            .env("LLMUSAGE_CINDY_SESSION_DIRS", root.join("cindy"))
            .env("LLMUSAGE_HOME", root.join("profile"));
        #[cfg(windows)]
        child.env("SystemRoot", env::var_os("SystemRoot").unwrap());
        // 独立于被测进程的 Tokio 时钟；即使线程池关闭卡住也能回收整个测试进程。
        let mut child = child.spawn().context("starting isolated sync matrix")?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success() && root.join("matrix-complete").is_file());
                return Ok(());
            }
            if Instant::now() >= deadline {
                child.kill()?;
                child.wait()?;
                anyhow::bail!("isolated sync matrix exceeded its hard deadline");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    let root = env::current_dir()?.canonicalize()?;
    ensure!(Path::new(&env::var_os("PATH").unwrap()).canonicalize()? == root);
    ensure!(root.join(binary).is_file());
    let store = Store::new(&AppPaths::with_root(root.join("profile"))?)?;
    let jobs = JobRegistry::with_source_outcomes();
    prepare_hosts(&store)?;
    let inputs = root.join(".pi/agent/sessions/sample");
    fs::create_dir_all(&inputs)?;
    // 每个阶段退出运行时后才切换此独占测试进程的环境禁网值。
    for blocked in [false, true] {
        if blocked {
            unsafe { env::set_var("LLMUSAGE_PRICING_REFRESH", " off ") };
        }
        // 与桌面导入相同的 worker 配置，回环服务不依赖调用方轮询事件的线程。
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let result = runtime.block_on(async {
            let (tx, mut prices) = mpsc::unbounded_channel();
            let app = Router::new().route(
                "/{source}",
                get(move |uri: axum::http::Uri| async move {
                    tx.send(uri.path().to_owned()).unwrap();
                    // 断网等价的非重试响应，确保后续轮次仍需决定是否联网。
                    StatusCode::NOT_FOUND
                }),
            );
            let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            *ENDPOINT.lock().unwrap() = Some(server.local_addr()?);
            let handle = tokio::spawn(async move { axum::serve(server, app).await.unwrap() });
            if blocked {
                let tick = SyncPreview::scheduled(&store, true, true)?;
                run(&store, &jobs, tick, &mut prices, true, false, 5).await?;
            } else {
                assert!(!SyncPreview::load(&store)?.online_pricing());
                assert!(SyncPreview::scheduled(&store, false, true)?.online_pricing());
                assert!(!SyncPreview::load(&store)?.online_pricing());
                enable_live_pricing_refresh();
                let manual = SyncPreview::load(&store)?;
                run(&store, &jobs, manual, &mut prices, true, true, 1).await?;
                let local = SyncPreview::scheduled(&store, false, false)?;
                run(&store, &jobs, local, &mut prices, false, false, 2).await?;

                let policy = SharedPolicy::load(&store.paths)?;
                let disabled = policy.save(&[PolicyChange::Enabled(Default::default())])?;
                let empty = SyncPreview::scheduled(&store, false, true)?;
                assert!(!empty.has_targets() && !empty.online_pricing());
                assert!(empty.start(&jobs, &store).is_err());
                assert_eq!(jobs.list_recent(0).len(), 2);
                let remote = SyncPreview::scheduled(&store, true, false)?;
                run(&store, &jobs, remote, &mut prices, true, false, 2).await?;

                disabled.save(&[PolicyChange::Enabled([SourceKind::Pi].into())])?;
                let pricing = SyncPreview::scheduled(&store, false, true)?;
                run(&store, &jobs, pricing, &mut prices, false, true, 3).await?;
                let both = SyncPreview::scheduled(&store, true, true)?;
                run(&store, &jobs, both, &mut prices, true, true, 4).await?;
            }
            handle.abort();
            Ok::<_, anyhow::Error>(())
        });
        runtime.shutdown_timeout(Duration::from_secs(2));
        result?;
    }
    fs::write("matrix-complete", b"")?;
    Ok(())
}

fn prepare_hosts(store: &Store) -> Result<()> {
    store.bootstrap()?;
    SharedPolicy::load(&store.paths)?.save(&[PolicyChange::Enabled([SourceKind::Pi].into())])?;
    fs::write(
        "handshake",
        serde_json::to_vec(&HandshakeResponse::local())?,
    )?;
    fs::write("mode", "finish")?;
    // 即使远端当轮没有新增，协议仍要求声明来源计账版本和对应的完成统计。
    let header = ShardRecord::header(
        "2026-06-02T00:00:00Z",
        source_accounting_versions([SourceKind::Codex]),
    );
    let trailer = ShardRecord::Trailer {
        sources: vec![crate::parsers::SourceSyncStats {
            source: SourceKind::Codex,
            ..Default::default()
        }],
        parse_issues: Default::default(),
    };
    fs::write(
        "stream",
        format!(
            "{}\n{}\n",
            encode_record(&header)?,
            encode_record(&trailer)?
        ),
    )?;
    for label in ["active", "disabled"] {
        let hosts = ManagedHosts::load(&store.paths).unwrap();
        let target = format!("{label}.invalid");
        let check = hosts
            .test(label, &target, &SshOperation::default())
            .unwrap();
        hosts
            .register(&check, label, &target, &SshOperation::default())
            .unwrap();
    }
    let hosts = ManagedHosts::load(&store.paths).unwrap();
    let disabled = hosts.list().iter().find(|h| h.label == "disabled").unwrap();
    hosts.set_enabled(disabled, false).unwrap();
    let trace = fs::read_to_string("ssh.log")?;
    assert_eq!(
        trace.lines().filter(|l| l.ends_with("handshake")).count(),
        4
    );
    assert_eq!(trace.lines().filter(|l| l.ends_with("version")).count(), 4);
    fs::write("ssh.log", b"")?;
    Ok(())
}

async fn run(
    store: &Store,
    jobs: &JobRegistry,
    preview: SyncPreview,
    prices: &mut mpsc::UnboundedReceiver<String>,
    ssh: bool,
    pricing: bool,
    local_count: i64,
) -> Result<()> {
    let next = store.host_source_event_count("local", SourceKind::Pi)? + 1;
    let file = format!(".pi/agent/sessions/sample/agent_{next}.jsonl");
    let event = serde_json::json!({
        "timestamp": format!("2026-06-01T0{next}:00:00Z"),
        "message": {"role":"assistant", "model":"fixture", "usage":{"input":10,"output":2}}
    });
    fs::write(file, format!("{event}\n"))?;
    assert_eq!(preview.online_pricing(), pricing);
    assert_eq!(preview.hosts().count(), usize::from(ssh));
    println!("admitting: ssh={ssh} pricing={pricing} local={local_count}");
    let (id, mut events) = preview.start(jobs, store)?;
    let mut finished = 0;
    let drain = async {
        while let Some(event) = events.recv().await {
            if matches!(event, JobEvent::RemoteHostFinished { .. }) {
                finished += 1;
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(5), drain)
        .await
        .is_err()
    {
        let last = match jobs.snapshot(&id).unwrap().last_event {
            None => "admitted",
            Some(JobEvent::Started { .. }) => "started",
            Some(JobEvent::LockWaiting { .. }) => "waiting",
            Some(JobEvent::LockAcquired { .. }) => "acquired",
            Some(JobEvent::SourceStarted { .. }) => "parsing",
            Some(JobEvent::SourceFinished { .. }) => "parsed",
            Some(JobEvent::RemoteHostStarted { .. }) => "remote",
            Some(_) => "other",
        };
        jobs.cancel(&id);
        eprintln!(
            "matrix timeout: last event={last}, price requests={}",
            prices.len()
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while events.recv().await.is_some() {}
        })
        .await
        .context("matrix cancellation did not drain")?;
        anyhow::bail!("sync matrix job timed out");
    }
    assert_eq!(jobs.snapshot(&id).unwrap().status, JobStatus::Completed);
    assert_eq!(finished, usize::from(ssh));
    let trace = fs::read_to_string("ssh.log")?;
    assert_eq!(trace, if ssh { "active.invalid pull\n" } else { "" });
    fs::write("ssh.log", b"")?;
    let mut hits = Vec::new();
    while let Ok(path) = prices.try_recv() {
        hits.push(path);
    }
    hits.sort();
    if pricing {
        assert_eq!(hits, ["/litellm", "/models"]);
    } else {
        assert!(hits.is_empty());
    }
    assert_eq!(QUOTA_FETCHES.load(Ordering::Relaxed), 0);
    assert_eq!(
        store.host_source_event_count("local", SourceKind::Pi)?,
        local_count
    );
    println!(
        "ssh={ssh} prices={} quota=0 local={local_count}",
        hits.len()
    );
    Ok(())
}
