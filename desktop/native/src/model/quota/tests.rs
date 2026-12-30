use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use llmusage::{
    Fixture,
    subscription::{DiagnosticHint, FetchContext, RemainingHint, UsageEndpoints},
};

use crate::model::{Cancel, LoadError, Reader};

// The shared provider clients honor environment overrides. Never mutate the test
// runner's environment, even when tests are run concurrently.
fn isolated(test: fn() -> anyhow::Result<()>) -> anyhow::Result<()> {
    const CHILD: &str = "LLMUSAGE_QUOTA_TEST";
    let overrides = ["CODEX_HOME", "KIMI_CODE_HOME", "GROK_HOME", "XDG_DATA_HOME"];
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if env::var(CHILD).as_deref() == Ok(name) {
        assert!(overrides.iter().all(|key| env::var_os(key).is_none()));
        assert_eq!(env::var("NO_PROXY").as_deref(), Ok("*"));
        return test();
    }
    let exe = env::current_exe()?;
    assert!(exe.is_file());
    let home = tempfile::tempdir()?;
    let mut child = Command::new(&exe);
    for key in overrides {
        child.env_remove(key);
    }
    let result = child
        .args(["--exact", name, "--nocapture"])
        .env(CHILD, name)
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("NO_PROXY", "*")
        .output()
        .with_context(|| format!("starting isolated quota test {name} with {}", exe.display()))?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

fn local(fixture: &Fixture, home: &Path, listener: &TcpListener) -> FetchContext {
    let base = format!("http://{}", listener.local_addr().unwrap());
    FetchContext {
        endpoints: UsageEndpoints {
            claude_usage: format!("{base}/claude"),
            codex_usage: format!("{base}/codex"),
            grok_subscriptions: format!("{base}/plan"),
            grok_task_usage: format!("{base}/grok"),
            kimi_usage: format!("{base}/kimi"),
        },
        user_home: home.into(),
        cache_path: Some(fixture.paths().subscription_cache_path()),
        timeout: Duration::from_secs(2),
    }
}

#[test]
fn old_mtime_still_hits_legacy_cache_and_manual_refresh_checks_for_credentials()
-> anyhow::Result<()> {
    isolated(|| {
        let runtime = Fixture::new()?;
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let ctx = local(&runtime, home.path(), &listener);
        let cache = runtime.paths().subscription_cache_path();
        let now = SystemTime::now();
        fs::create_dir_all(cache.parent().unwrap())?;
        fs::write(
            &cache,
            serde_json::json!({
                "fetched_at": now.duration_since(UNIX_EPOCH)?.as_secs(),
                "report": {"outputs": [{"provider":"Codex", "plan":"Plus", "metrics":[]}],
                           "diagnostics": []}
            })
            .to_string(),
        )?;
        fs::File::options()
            .write(true)
            .open(&cache)?
            .set_modified(now - Duration::from_secs(3600))?;
        let reader = Reader::default();
        let cancelled = Cancel::default();
        cancelled.cancel();
        assert!(matches!(
            reader.quota(ctx.clone(), true, &cancelled),
            Err(LoadError::Cancelled)
        ));
        let cached = reader
            .quota(ctx.clone(), false, &Cancel::default())
            .unwrap();
        assert!(cached.outcome.cache_hit);
        assert!(cached.observation("Kimi").is_none());
        assert_eq!(cached.observation("Codex").map(|v| v.1), Some(true));
        assert_eq!(
            cached.outcome.report.outputs[0].plan.as_deref(),
            Some("Plus")
        );
        let fresh = reader.quota(ctx, true, &Cancel::default()).unwrap();
        assert!(!fresh.outcome.cache_hit);
        assert_eq!(fresh.observation("Kimi").map(|v| v.1), Some(false));
        assert!(fresh.outcome.report.outputs.is_empty());
        assert!(fresh.outcome.report.diagnostics.is_empty());
        listener.set_nonblocking(true)?;
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        Ok(())
    })
}

#[test]
fn quota_source_follows_revocation_and_reopening_requires_a_new_check() -> anyhow::Result<()> {
    use llmusage::{
        runtime::policy::{PolicyChange, SharedPolicy},
        subscription::QuotaAccess,
    };
    isolated(|| {
        let runtime = Fixture::new()?;
        let paths = runtime.paths();
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let ctx = local(&runtime, home.path(), &listener);
        let cache = paths.subscription_cache_path();
        fs::create_dir_all(cache.parent().unwrap())?;
        fs::write(
            cache,
            serde_json::json!({
                "fetched_at": SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                "report": {"outputs": [{"provider":"Codex", "metrics":[]}], "diagnostics":[]}
            })
            .to_string(),
        )?;
        let change = |name: &str, enabled| PolicyChange::QuotaEnabled(name.into(), enabled);
        let save = |changes: &[PolicyChange]| SharedPolicy::load(paths)?.save(changes);
        save(&[
            change("grok", false),
            change("kimi", false),
            change("claude", false),
        ])?;
        save(&[change("claude", true)])?;
        let mut result = Reader::default()
            .quota(ctx, false, &Cancel::default())
            .unwrap();
        assert_eq!(result.observation("Claude").map(|v| v.1), Some(false));
        assert_eq!(result.observation("Codex").map(|v| v.1), Some(true));
        assert!(!result.outcome.cache_hit);

        save(&[change("claude", false)])?;
        result.restrict_to(QuotaAccess::load(paths));
        assert!(result.outcome.cache_hit);
        assert_eq!(result.outcome.report.outputs[0].provider, "Codex");

        save(&[change("codex", false), change("claude", true)])?;
        result.restrict_to(QuotaAccess::load(paths));
        assert!(!result.outcome.cache_hit);
        assert!(result.outcome.report.outputs.is_empty());
        assert!(result.observation("Claude").is_none());
        assert!(result.observation("Codex").is_none());
        Ok(())
    })
}

#[test]
fn queued_desktop_reading_cannot_display_a_revoked_provider() -> anyhow::Result<()> {
    isolated(|| queued_frame(None, true))
}

#[test]
fn queued_desktop_disclosure_cannot_display_a_revoked_email() -> anyhow::Result<()> {
    isolated(|| queued_frame(Some(0), true))
}

#[test]
fn queued_desktop_check_recovers_after_an_unrelated_save() -> anyhow::Result<()> {
    isolated(|| {
        queued_frame(None, false)?;
        queued_frame(Some(0), false)
    })
}

#[test]
fn queued_desktop_disclosure_rechecks_expiry_and_keeps_the_selected_provider() -> anyhow::Result<()>
{
    isolated(|| {
        use super::presentation::Offer;

        let runtime = Fixture::new()?;
        let paths = runtime.paths();
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let ctx = local(&runtime, home.path(), &listener);
        let cache = paths.subscription_cache_path();
        fs::create_dir_all(cache.parent().unwrap())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let oldest = now - 299;
        fs::write(
            cache,
            serde_json::json!({
                "fetched_at": oldest,
                "providers": {
                    "claude": {"fetched_at": oldest, "started_ns": 0, "revision": 0},
                    "codex": {"fetched_at": now, "started_ns": 0, "revision": 0}
                },
                "report": {"outputs": [
                    {"provider":"Claude", "email":"older@example.invalid", "metrics":[]},
                    {"provider":"Codex", "email":"newer@example.invalid", "metrics":[]}
                ], "diagnostics":[]}
            })
            .to_string(),
        )?;
        let reader = Reader::default();
        let present = |mut queued: Option<_>, reveal| {
            for _ in 0..8 {
                let (send, receive) = async_channel::bounded(1);
                let profile = paths.clone();
                let worker = thread::spawn(move || Offer::publish(&profile, send));
                let frame = receive
                    .recv_blocking()
                    .unwrap()
                    .present(&mut queued, reveal);
                worker.join().unwrap();
                if let Some(frame) = frame {
                    return frame;
                }
            }
            panic!("quota did not reach the desktop");
        };
        let read = || {
            reader
                .quota(ctx.clone(), false, &Cancel::default())
                .unwrap()
        };
        let first = read();
        let second = read();
        let at_age = |age| {
            let at = UNIX_EPOCH + Duration::from_secs(oldest + age);
            if let Ok(remaining) = at.duration_since(SystemTime::now()) {
                thread::sleep(remaining);
            }
        };
        at_age(300);
        let initial = [first, second].map(|data| {
            let frame = present(Some(data), None);
            assert_eq!(frame.data.observation("Claude"), Some((oldest, true)));
            assert_eq!(frame.data.observation("Codex"), Some((now, true)));
            assert!(frame.reveal.is_none());
            frame.data
        });

        // 不改策略。首行刚过期，点它不能显示下一行；点第二行仍应显示原服务商。
        at_age(301);
        for (index, data) in initial.into_iter().enumerate() {
            let frame = present(Some(data), Some(index));
            assert!(frame.data.observation("Claude").is_none());
            let rows = &frame.data.outcome.report.outputs;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].provider, "Codex");
            assert_eq!(frame.reveal, (index == 1).then_some(0));
        }
        Ok(())
    })
}

fn queued_frame(reveal: Option<usize>, revoke: bool) -> anyhow::Result<()> {
    use super::presentation::Offer;
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};

    let runtime = Fixture::new()?;
    let paths = runtime.paths();
    let home = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let ctx = local(&runtime, home.path(), &listener);
    let cache = paths.subscription_cache_path();
    fs::create_dir_all(cache.parent().unwrap())?;
    fs::write(
        cache,
        serde_json::json!({
            "fetched_at": SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            "report": {"outputs": [{"provider":"Codex", "plan":"Local",
                "email":"private@example.invalid", "metrics":[]}], "diagnostics":[]}
        })
        .to_string(),
    )?;
    let mut queued = Some(
        Reader::default()
            .quota(ctx, false, &Cancel::default())
            .unwrap(),
    );
    let publish = || {
        let (send, receive) = async_channel::bounded(1);
        let profile = paths.clone();
        let (done, finished) = std::sync::mpsc::channel();
        thread::spawn(move || {
            Offer::publish(&profile, send);
            let _ = done.send(());
        });
        (finished, receive)
    };
    let next_frame = |queued: &mut _, reveal| {
        for _ in 0..8 {
            let (finished, receive) = publish();
            let frame = receive.recv_blocking().unwrap().present(queued, reveal);
            finished.recv_timeout(Duration::from_secs(1)).unwrap();
            if let Some(frame) = frame {
                return frame;
            }
        }
        panic!("quota did not reach the desktop after the callback resumed");
    };
    if reveal.is_some() {
        let initial = next_frame(&mut queued, None);
        assert!(initial.reveal.is_none());
        assert!(initial.data.outcome.report.outputs[0].email.is_some());
        queued = Some(initial.data);
    }

    // 暂停 UI 收取，等后台完成交接后再由同一运行目录的另一端保存。
    let (finished, receive) = publish();
    finished.recv_timeout(Duration::from_secs(1))?;
    let change = if revoke {
        PolicyChange::QuotaEnabled("codex".into(), false)
    } else {
        PolicyChange::Parallelism(Some(2))
    };
    SharedPolicy::load(paths)?.save(&[change])?;
    let first = receive.recv_blocking()?.present(&mut queued, reveal);
    if revoke {
        assert!(first.as_ref().is_none_or(|f| f.reveal.is_none()));
        assert!(
            first
                .as_ref()
                .is_none_or(|f| f.data.outcome.report.outputs.is_empty())
        );
    }
    assert!(first.is_none(), "expired callback must clear the page");
    let frame = next_frame(&mut queued, reveal);
    if revoke {
        assert!(frame.reveal.is_none());
        assert!(frame.data.outcome.report.outputs.is_empty());
        assert!(frame.data.access.providers().any(|p| p == ("Codex", false)));
    } else {
        assert_eq!(frame.reveal, reveal);
        assert!(frame.data.outcome.cache_hit);
        assert_eq!(
            frame.data.outcome.report.outputs[0].plan.as_deref(),
            Some("Local")
        );
    }
    Ok(())
}

#[test]
fn leaving_during_a_live_check_never_publishes_the_cancelled_response() -> anyhow::Result<()> {
    isolated(|| leave_during_check(false))
}

#[test]
fn cancelled_quota_cannot_write_a_response_that_arrives_before_the_next_timer_tick()
-> anyhow::Result<()> {
    isolated(|| leave_during_check(true))
}

fn leave_during_check(reply_after_exit: bool) -> anyhow::Result<()> {
    let runtime = Fixture::new()?;
    let home = tempfile::tempdir()?;
    fs::create_dir(home.path().join(".codex"))?;
    fs::write(
        home.path().join(".codex/auth.json"),
        r#"{"tokens":{"access_token":"local"}}"#,
    )?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let ctx = local(&runtime, home.path(), &listener);
    let cache = runtime.paths().subscription_cache_path();
    fs::create_dir_all(cache.parent().unwrap())?;
    fs::write(
        &cache,
        serde_json::json!({
            "fetched_at": SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            "report": {"outputs": [{"provider":"Codex", "plan":"Original", "metrics":[]}],
                       "diagnostics": []}
        })
        .to_string(),
    )?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let (send, receive) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(listener.accept());
    });
    let active = reader.clone();
    let request = ctx.clone();
    let handle = cancel.clone();
    let read = thread::spawn(move || active.quota(request, true, &handle));
    let (mut stream, _) = receive.recv_timeout(Duration::from_secs(3))??;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    assert!(line.starts_with("GET /codex "));
    cancel.cancel();
    if reply_after_exit {
        let body = r#"{"plan_type":"late","rate_limit":{"primary_window":{"used_percent":83},"secondary_window":{}}}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        // The cancelled client may already have dropped its connection.
        let _ = stream.write_all(reply.as_bytes());
    }
    assert!(matches!(read.join().unwrap(), Err(LoadError::Cancelled)));
    // Returning to Quota waits for the previous in-flight request to
    // release its cache writer, not for an unresponsive endpoint.
    let result = reader.quota(ctx, false, &Cancel::default()).unwrap();
    assert!(result.outcome.cache_hit);
    assert_eq!(
        result.outcome.report.outputs[0].plan.as_deref(),
        Some("Original")
    );
    Ok(())
}

#[test]
fn desktop_and_terminal_discard_delayed_responses_in_both_directions() -> anyhow::Result<()> {
    use llmusage::runtime::policy::{PolicyChange, SharedPolicy};
    isolated(|| {
        for desktop_first in [false, true] {
            let fixture = Fixture::new()?;
            let paths = fixture.paths();
            fs::create_dir(paths.root_dir.join(".codex"))?;
            fs::write(
                paths.root_dir.join(".codex/auth.json"),
                r#"{"tokens":{"access_token":"local"}}"#,
            )?;
            let policy = SharedPolicy::load(paths)?.save(
                &["claude", "kimi", "grok"]
                    .map(|key| PolicyChange::QuotaEnabled(key.into(), false)),
            )?;
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let ctx = local(&fixture, &paths.root_dir, &listener);
            let port = listener.local_addr()?.port();
            let read = |desktop| {
                if desktop {
                    Ok(Reader::default()
                        .quota(ctx.clone(), true, &Cancel::default())
                        .unwrap()
                        .outcome
                        .report)
                } else {
                    fixture.replay_terminal_quota(port)
                }
            };
            thread::scope(|scope| -> anyhow::Result<()> {
                let first = scope.spawn(|| read(desktop_first));
                let limit = std::time::Instant::now() + Duration::from_secs(3);
                listener.set_nonblocking(true)?;
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < limit =>
                        {
                            thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => return Err(e.into()),
                    }
                };
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line)?;
                assert!(line.starts_with("GET /codex "));
                let disabled = policy.save(&[PolicyChange::QuotaEnabled("codex".into(), false)])?;
                let second = read(!desktop_first)?;
                assert!(second.outputs.is_empty() && second.diagnostics.is_empty());
                assert_eq!(
                    listener.accept().unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                // A new grant must not legitimize the first client's old response.
                disabled.save(&[PolicyChange::QuotaEnabled("codex".into(), true)])?;
                let body = r#"{"plan_type":"delayed","rate_limit":{"primary_window":{"used_percent":83},"secondary_window":{}}}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                // A client woken by revocation may already have dropped its
                // socket. It still must return no row and leave no cache.
                if let Err(err) = stream.write_all(reply.as_bytes()) {
                    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset};
                    assert!(matches!(
                        err.kind(),
                        BrokenPipe | ConnectionAborted | ConnectionReset
                    ));
                }
                let stale = first.join().unwrap()?;
                assert!(stale.outputs.is_empty() && stale.diagnostics.is_empty());
                assert!(!paths.subscription_cache_path().exists());
                Ok(())
            })?;
        }
        Ok(())
    })
}

fn providers(listener: TcpListener, hits: Arc<AtomicUsize>) -> std::io::Result<()> {
    let mut stalled = Vec::new();
    for stream in listener.incoming() {
        let mut stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut input = BufReader::new(&stream);
        let mut request = String::new();
        if input.read_line(&mut request)? == 0 {
            continue;
        }
        let path = request.split_whitespace().nth(1).unwrap();
        if path == "/stop" {
            break;
        }
        let mut stalled_credential = false;
        for line in input.lines() {
            let line = line?;
            if line.is_empty() {
                break;
            }
            stalled_credential |= line.eq_ignore_ascii_case("authorization: Bearer stall-grok");
        }
        hits.fetch_add(1, Ordering::SeqCst);
        if path == "/timeout" || stalled_credential {
            stalled.push(stream);
            continue;
        }
        let (status, body) = match path {
            "/codex" => (
                "200 OK",
                r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":100},"secondary_window":{}}}"#,
            ),
            "/claude" => ("429 Too Many Requests", "{}"),
            "/kimi" => ("200 OK", r#"{"usage":{"limit":"100","remaining":"34"}}"#),
            "/plan" => (
                "200 OK",
                r#"{"subscriptions":[{"status":"active","tier":"TIER_PRO"}]}"#,
            ),
            "/grok" => ("200 OK", r#"{"usage":0,"limit":40,"frequentLimit":12}"#),
            "/unavailable" => ("503 Service Unavailable", "{}"),
            other => panic!("unexpected request: {other}"),
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
    }
    Ok(())
}

#[test]
fn grok_credential_retries_cannot_discard_other_providers() -> anyhow::Result<()> {
    isolated(|| {
        let runtime = Fixture::new()?;
        let home = tempfile::tempdir()?;
        let credentials = [
            (
                ".claude/.credentials.json",
                r#"{"claudeAiOauth":{"accessToken":"local"}}"#,
            ),
            (
                ".kimi-code/credentials/kimi-code.json",
                r#"{"access_token":"local"}"#,
            ),
            (
                ".grok/auth.json",
                r#"{"auth.x.ai":{"key":"stall-grok"},"fallback":{"key":"fast-grok"}}"#,
            ),
        ];
        for (path, bytes) in credentials {
            let file = home.path().join(path);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, bytes)?;
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let mut ctx = local(&runtime, home.path(), &listener);
        ctx.timeout = Duration::from_millis(500);
        // A deadline can drop a connection after the TCP handshake but before
        // the request line. Subsequent providers must still reach the server.
        drop(TcpStream::connect(addr)?);
        let server = thread::spawn(move || providers(listener, Arc::default()));
        let reader = Reader::default();
        let live = reader.quota(ctx.clone(), true, &Cancel::default()).unwrap();
        let cached = reader
            .quota(ctx.clone(), false, &Cancel::default())
            .unwrap();
        assert!(!live.outcome.cache_hit);
        assert!(cached.outcome.cache_hit);
        assert_eq!(cached.outcome.report, live.outcome.report);
        for fetch in [&live, &cached] {
            let report = &fetch.outcome.report;
            assert_eq!(report.outputs.len(), 1);
            assert_eq!(report.outputs[0].provider, "Kimi");
            assert_eq!(
                fetch.metric(0, 0).unwrap().remaining,
                Some(RemainingHint::Integer {
                    remaining: 34,
                    limit: 100
                })
            );
            assert_eq!(report.diagnostics.len(), 2);
            assert_eq!(report.diagnostics[0].provider, "Claude");
            assert_eq!(
                fetch.diagnostic(0),
                Some(&DiagnosticHint::Http { status: 429 })
            );
            assert_eq!(report.diagnostics[1].provider, "Grok Build");
            assert_eq!(fetch.diagnostic(1), Some(&DiagnosticHint::Timeout));
        }
        let cache = fs::read_to_string(runtime.paths().subscription_cache_path())?;
        assert!(!cache.contains("stall-grok") && !cache.contains("fast-grok"));

        // Without the desktop deadline, the same credentials can still fall
        // back to the second account after both first-account requests time out.
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(llmusage::subscription::fetch_all(&ctx, true));
        assert_eq!(result.report.outputs[1].provider, "Grok Build");
        assert_eq!(result.report.outputs[1].plan.as_deref(), Some("Pro"));
        TcpStream::connect(addr)?.write_all(b"GET /stop HTTP/1.1\r\n\r\n")?;
        server.join().unwrap()?;
        for (path, bytes) in credentials {
            assert_eq!(fs::read(home.path().join(path))?, bytes.as_bytes());
        }
        Ok(())
    })
}

#[test]
fn live_partial_failure_expiry_corruption_and_timeout_leave_credentials_intact()
-> anyhow::Result<()> {
    isolated(|| {
        let runtime = Fixture::new()?;
        let home = tempfile::tempdir()?;
        let credentials = [
            (".codex/auth.json", r#"{"tokens":{"access_token":"local"}}"#),
            (
                ".claude/.credentials.json",
                r#"{"claudeAiOauth":{"accessToken":"local"}}"#,
            ),
            (
                ".kimi-code/credentials/kimi-code.json",
                r#"{"access_token":"local"}"#,
            ),
            (".grok/auth.json", r#"{"auth.x.ai":{"key":"local"}}"#),
        ];
        for (path, bytes) in credentials {
            let file = home.path().join(path);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, bytes)?;
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let hits = Arc::new(AtomicUsize::new(0));
        let mut ctx = local(&runtime, home.path(), &listener);
        let counter = hits.clone();
        let server = thread::spawn(move || providers(listener, counter));
        let cache = runtime.paths().subscription_cache_path();
        fs::create_dir_all(cache.parent().unwrap())?;
        let reader = Reader::default();
        let read = |ctx: &FetchContext, manual| {
            reader
                .quota(ctx.clone(), manual, &Cancel::default())
                .unwrap()
        };
        fs::write(
            &cache,
            r#"{"fetched_at":1,"report":{"outputs":[],"diagnostics":[]}}"#,
        )?;
        let live = read(&ctx, false);
        assert!(!live.outcome.cache_hit);
        let report = &live.outcome.report;
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].provider, "Claude");
        assert_eq!(
            live.diagnostic(0),
            Some(&DiagnosticHint::Http { status: 429 })
        );
        let providers: Vec<_> = report.outputs.iter().map(|o| o.provider.as_str()).collect();
        assert_eq!(providers, ["Kimi", "Grok Build", "Codex"]);
        assert_eq!(report.outputs[0].metrics[0].remaining_percent, 34.);
        assert_eq!(report.outputs[2].metrics[0].remaining_percent, 0.);
        assert_eq!(hits.load(Ordering::SeqCst), 5);
        let cached = read(&ctx, false);
        assert!(cached.outcome.cache_hit);
        assert_eq!(cached.outcome.report, *report);
        for fetch in [&live, &cached] {
            assert_eq!(
                fetch.metric(1, 0).unwrap().remaining,
                Some(RemainingHint::Rounded {
                    remaining: 40.,
                    limit: 40.
                })
            );
            assert_eq!(fetch.metric(2, 0).unwrap().remaining, None);
            for index in [1, 2] {
                assert_eq!(
                    fetch.metric(index, 1).unwrap().remaining,
                    Some(RemainingHint::Unknown)
                );
            }
        }
        assert_eq!(hits.load(Ordering::SeqCst), 5);
        fs::write(&cache, "{")?;
        assert!(!read(&ctx, false).outcome.cache_hit);
        assert_eq!(hits.load(Ordering::SeqCst), 10);

        let working = ctx.clone();
        let unavailable = format!("http://{addr}/unavailable");
        ctx.endpoints = UsageEndpoints {
            claude_usage: format!("http://{addr}/timeout"),
            codex_usage: unavailable.clone(),
            grok_task_usage: unavailable.clone(),
            grok_subscriptions: unavailable.clone(),
            kimi_usage: unavailable,
        };
        ctx.timeout = Duration::from_millis(500);
        let failed = read(&ctx, true);
        assert!(!failed.outcome.cache_hit);
        assert!(failed.outcome.report.outputs.is_empty());
        assert_eq!(
            failed
                .outcome
                .report
                .diagnostics
                .iter()
                .map(|d| d.provider.as_str())
                .collect::<Vec<_>>(),
            ["Claude", "Kimi", "Grok Build", "Codex"]
        );
        assert_eq!(failed.diagnostic(0), Some(&DiagnosticHint::Timeout));
        assert_eq!(
            failed.diagnostic(3),
            Some(&DiagnosticHint::Http { status: 503 })
        );
        let cached = read(&ctx, false);
        assert!(cached.outcome.cache_hit);
        assert_eq!(cached.outcome.report, failed.outcome.report);
        assert_eq!(cached.diagnostic(0), Some(&DiagnosticHint::Timeout));
        assert_eq!(hits.load(Ordering::SeqCst), 15);
        let retry = read(&working, true);
        assert!(!retry.outcome.cache_hit);
        assert_eq!(retry.outcome.report, *report);
        assert_eq!(hits.load(Ordering::SeqCst), 20);
        TcpStream::connect(addr)?.write_all(b"GET /stop HTTP/1.1\r\n\r\n")?;
        server.join().unwrap()?;
        for (path, bytes) in credentials {
            assert_eq!(fs::read(home.path().join(path))?, bytes.as_bytes());
        }
        Ok(())
    })
}
