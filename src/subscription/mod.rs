//! Read-only subscription quota fetchers for the dash Usage tab.

mod access;
mod cache;
pub use access::{LABELS as PROVIDER_NAMES, QuotaAccess};

mod claude;
mod codex;
mod grok;
mod http;
mod kimi;
mod presentation;
mod types;

pub(crate) use presentation::QuotaPresentationHints;
pub use presentation::{DiagnosticHint, MetricHint, RemainingHint, WindowHint};

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use types::{
    UsageAccount, UsageFetchDiagnostic, UsageFetchDiagnosticSeverity, UsageFetchReport,
    UsageMetric, UsageOutput, UsageReadiness, capitalize, output_score, readiness_status,
};

#[derive(Debug, Clone)]
pub struct UsageEndpoints {
    pub claude_usage: String,
    pub kimi_usage: String,
    pub grok_subscriptions: String,
    pub grok_task_usage: String,
    pub codex_usage: String,
}

impl UsageEndpoints {
    pub fn production() -> Self {
        Self {
            claude_usage: "https://api.anthropic.com/api/oauth/usage".into(),
            kimi_usage: "https://api.kimi.com/coding/v1/usages".into(),
            grok_subscriptions: "https://grok.com/rest/subscriptions".into(),
            grok_task_usage: "https://grok.com/rest/tasks/usage".into(),
            codex_usage: "https://chatgpt.com/backend-api/wham/usage".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FetchContext {
    pub endpoints: UsageEndpoints,
    pub user_home: PathBuf,
    pub cache_path: Option<PathBuf>,
    pub timeout: Duration,
}

impl FetchContext {
    pub fn production(user_home: PathBuf, cache_path: PathBuf) -> Self {
        Self {
            endpoints: UsageEndpoints::production(),
            user_home,
            cache_path: Some(cache_path),
            timeout: Duration::from_secs(8),
        }
    }
}

/// Quota report plus whether `fetch_all` served it from a successful cache load.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageFetchOutcome {
    pub report: UsageFetchReport,
    pub cache_hit: bool,
}

/// Fetch quota for enabled providers. `cache_hit` follows `cache::load`, not mtime.
pub async fn fetch_all(ctx: &FetchContext, bypass_cache: bool) -> UsageFetchOutcome {
    fetch_all_with_presentation(ctx, bypass_cache).await.outcome
}

/// Subscription report with optional language-neutral display metadata.
/// Indices refer to the unmodified report. Legacy caches may lack metadata.
pub struct QuotaFetchOutcome {
    pub outcome: UsageFetchOutcome,
    pub access: QuotaAccess,
    sources: [Option<ReadingSource>; 4],
    pub(crate) presentation: QuotaPresentationHints,
}

#[derive(Clone, Copy)]
struct ReadingSource {
    fetched_at: u64,
    cached: bool,
    // A legacy file may satisfy the TTL without saying whether this
    // provider was checked. Do not infer a login state from a missing row.
    observed: bool,
}

impl QuotaFetchOutcome {
    /// Apply a later policy snapshot to an existing view. A grant requires
    /// another explicit check. Revocation immediately drops the affected data.
    pub fn restrict_to(&mut self, current: QuotaAccess) {
        let fresh = cache::fresh_window(current.ttl);
        for (i, source) in self.sources.iter_mut().enumerate() {
            if !current.retains(i, self.access)
                || source.is_some_and(|s| s.cached && !fresh.contains(&s.fetched_at))
            {
                *source = None;
            }
        }
        let allowed = |provider: &str| {
            access::LABELS
                .iter()
                .position(|p| *p == provider)
                .is_some_and(|i| self.sources[i].is_some())
        };
        let report = &mut self.outcome.report;
        let hints = &mut self.presentation;
        if hints.matches(report) {
            let mut rows = report.outputs.iter();
            hints
                .metrics
                .retain(|_| allowed(&rows.next().unwrap().provider));
            let mut rows = report.diagnostics.iter();
            hints
                .diagnostics
                .retain(|_| allowed(&rows.next().unwrap().provider));
        }
        report.outputs.retain(|row| allowed(&row.provider));
        report.diagnostics.retain(|row| allowed(&row.provider));
        hints.bind(report);
        self.outcome.cache_hit = all_cached(&self.sources);
        self.access = current;
    }

    /// Unix seconds and whether this provider was read from the shared cache.
    pub fn observation(&self, provider: &str) -> Option<(u64, bool)> {
        let source = self.sources[access::LABELS.iter().position(|name| *name == provider)?]?;
        source
            .observed
            .then_some((source.fetched_at, source.cached))
    }

    /// Original units and window identity for an output's metric, if available.
    pub fn metric(&self, output: usize, metric: usize) -> Option<&MetricHint> {
        self.presentation.metrics.get(output)?.as_ref()?.get(metric)
    }

    /// Classified error without a credential, endpoint URL or raw response.
    pub fn diagnostic(&self, index: usize) -> Option<&DiagnosticHint> {
        self.presentation.diagnostics.get(index)?.as_ref()
    }
}

/// Like [`fetch_all`], retaining validated hints for localized presentation.
pub(crate) async fn fetch_all_with_presentation(
    ctx: &FetchContext,
    bypass_cache: bool,
) -> QuotaFetchOutcome {
    fetch_all_cancellable(ctx, bypass_cache, None, || false).await
}

/// Like [`fetch_all`], but retain presentation hints and bound each live provider's
/// credential and request sequence by `deadline`. Expiry contributes a timeout
/// diagnostic for that provider without discarding completed results.
pub async fn fetch_all_with_provider_deadline(
    ctx: &FetchContext,
    bypass_cache: bool,
    deadline: Instant,
) -> QuotaFetchOutcome {
    fetch_all_cancellable(ctx, bypass_cache, Some(deadline), || false).await
}

#[cfg(test)]
pub(crate) static QUOTA_FETCHES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// 在等锁、探测登录、恢复请求和发布缓存前检查取消。调用方还可直接丢弃
/// future，中断正在等待的网络请求或策略锁。
pub async fn fetch_all_cancellable(
    ctx: &FetchContext,
    bypass_cache: bool,
    deadline: Option<Instant>,
    cancelled: impl Fn() -> bool,
) -> QuotaFetchOutcome {
    #[cfg(test)]
    QUOTA_FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let started_ns = cache::started_ns();
    let paths = ctx.paths();
    let initial = QuotaAccess::read(paths.as_ref(), ctx.lock_budget(deadline), &cancelled).await;
    if cancelled() || !initial.any() {
        return finish(initial, Default::default());
    }
    let mut rows = if bypass_cache {
        Default::default()
    } else {
        cache::load(ctx.cache_path.as_deref(), initial)
    };
    let home = &ctx.user_home;
    let endpoints = &ctx.endpoints;
    let needs = |i: usize| initial.enabled[i] && rows[i].is_none();

    let request = Check {
        ctx,
        paths: paths.as_ref(),
        initial,
        started_ns,
        deadline,
        cancelled: &cancelled,
    };
    let (claude, kimi, grok, codex) = tokio::join!(
        request.run(
            0,
            needs(0),
            claude::has_credentials,
            claude::fetch(home, &endpoints.claude_usage, ctx.timeout)
        ),
        request.run(
            1,
            needs(1),
            kimi::has_credentials,
            kimi::fetch(home, &endpoints.kimi_usage, ctx.timeout)
        ),
        request.run(
            2,
            needs(2),
            grok::has_credentials,
            grok::fetch(
                home,
                &endpoints.grok_subscriptions,
                &endpoints.grok_task_usage,
                ctx.timeout
            )
        ),
        request.run(
            3,
            needs(3),
            codex::has_credentials,
            codex::fetch(home, &endpoints.codex_usage, ctx.timeout)
        ),
    );
    for (row, new) in rows.iter_mut().zip([claude, kimi, grok, codex]) {
        if new.is_some() {
            *row = new;
        }
    }
    if cancelled() {
        return finish(QuotaAccess::denied(), Default::default());
    }
    let Some(paths) = paths else {
        return finish(initial, rows);
    };
    // 桌面可用查询剩余时间等写锁，服务商超时后也至少留 1 秒。
    // 查询最多占 20 秒工作时限中的 18 秒。终端沿用请求时限。
    let publish_budget = if deadline.is_some() {
        ctx.lock_budget(deadline).max(Duration::from_secs(1))
    } else {
        ctx.timeout
    };
    // Do not hold the cross-process lock over credential or network I/O.
    // Revalidate on cache hits too. A stale response cannot replace a newer
    // observation for another provider, even in the same wall-clock second.
    let Ok(Some(_lock)) = crate::runtime::policy::SharedPolicy::quota_writer_lock(
        &paths.root_dir,
        publish_budget,
        &cancelled,
    )
    .await
    else {
        return finish(QuotaAccess::denied(), Default::default());
    };
    let Ok(policy) = crate::runtime::policy::SharedPolicy::read_snapshot(&paths) else {
        return finish(QuotaAccess::denied(), Default::default());
    };
    let current = QuotaAccess::from_policy(&policy);
    if !current.any() {
        return finish(current, Default::default());
    }
    let mut latest = cache::load_for_merge(ctx.cache_path.as_deref(), current);
    let mut dirty = false;
    for (i, row) in rows.into_iter().enumerate() {
        if let Some(live) = row.filter(|r| !r.cached)
            && current.retains(i, initial)
            && latest[i]
                .as_ref()
                .is_none_or(|newer| newer.stamp.started_ns < live.stamp.started_ns)
        {
            latest[i] = Some(live);
            dirty = true;
        }
    }
    if dirty && let Some(path) = &ctx.cache_path {
        cache::save(path, &latest, cancelled);
    }
    let fresh = cache::fresh_window(current.ttl);
    for (i, row) in latest.iter_mut().enumerate() {
        if !current.retains(i, initial)
            || row
                .as_ref()
                .is_some_and(|r| r.cached && !fresh.contains(&r.stamp.fetched_at))
        {
            *row = None;
        }
    }
    finish(current, latest)
}

fn all_cached(sources: &[Option<ReadingSource>; 4]) -> bool {
    sources.iter().any(Option::is_some) && sources.iter().flatten().all(|s| s.cached)
}

fn finish(access: QuotaAccess, rows: cache::Readings) -> QuotaFetchOutcome {
    let (report, presentation) = cache::combine(&rows);
    let sources = rows.map(|row| {
        row.map(|r| ReadingSource {
            fetched_at: r.stamp.fetched_at,
            cached: r.cached,
            observed: r.stamp.started_ns != 0
                || !r.report.outputs.is_empty()
                || !r.report.diagnostics.is_empty(),
        })
    });
    let cache_hit = all_cached(&sources);
    QuotaFetchOutcome {
        access,
        presentation,
        outcome: UsageFetchOutcome { report, cache_hit },
        sources,
    }
}

struct Check<'a, C> {
    ctx: &'a FetchContext,
    paths: Option<&'a crate::AppPaths>,
    initial: QuotaAccess,
    started_ns: u64,
    deadline: Option<Instant>,
    cancelled: &'a C,
}

#[cfg(test)]
thread_local! {static PROBES:std::cell::Cell<[u32;4]> = const {std::cell::Cell::new([0;4])};}

impl<C: Fn() -> bool> Check<'_, C> {
    async fn run(
        &self,
        i: usize,
        needed: bool,
        discover: fn(&std::path::Path) -> bool,
        fetch: impl std::future::Future<Output = anyhow::Result<presentation::PresentedOutput>>,
    ) -> Option<cache::Reading> {
        if !needed {
            return None;
        }
        let provider = access::LABELS[i];
        let timeout = || {
            presentation::error(
                format!("{provider} usage request timed out"),
                DiagnosticHint::Timeout,
            )
        };
        let read = || {
            QuotaAccess::read(
                self.paths,
                self.ctx.lock_budget(self.deadline),
                self.cancelled,
            )
        };
        let mut permission = std::pin::pin!(read());
        let mut fetch = std::pin::pin!(fetch);
        let mut signed_in = false;
        // 先核验登录探测，再核验每次请求恢复（包括 Grok 的第二个端点和备用登录）。
        // 等锁时保留同一个读取 future，避免每次唤醒都重新开始计时。
        let guarded = std::future::poll_fn(|cx| {
            use std::task::{Poll, ready};
            loop {
                let current = ready!(permission.as_mut().poll(cx));
                if (self.cancelled)() {
                    return Poll::Ready(None);
                }
                if self.deadline.is_some_and(|end| Instant::now() >= end) {
                    return Poll::Ready(Some(Err(timeout())));
                }
                if !current.retains(i, self.initial) {
                    return Poll::Ready(None);
                }
                permission.set(read());
                if signed_in {
                    return fetch.as_mut().poll(cx).map(|r| Some(r.map(Some)));
                }
                #[cfg(test)]
                PROBES.set({
                    let mut n = PROBES.get();
                    n[i] += 1;
                    n
                });
                signed_in = discover(&self.ctx.user_home);
                if !signed_in {
                    return Poll::Ready(Some(Ok(None)));
                }
            }
        });
        let result = if let Some(deadline) = self.deadline {
            tokio::time::timeout_at(deadline.into(), guarded)
                .await
                .unwrap_or_else(|_| Some(Err(timeout())))?
        } else {
            guarded.await?
        };
        let mut hints = QuotaPresentationHints::default();
        let mut report = UsageFetchReport::default();
        match result {
            Ok(Some((output, metrics))) => {
                hints.metrics.push(Some(metrics));
                report.outputs.push(output);
            }
            Ok(None) => {}
            Err(error) => {
                let hint = presentation::diagnostic_hint(&error);
                let message = match hint {
                    Some(DiagnosticHint::Timeout) => {
                        format!("{provider} usage request timed out")
                    }
                    None => format!("{provider} quota unavailable"),
                    _ => error.to_string(),
                };
                hints.diagnostics.push(hint);
                report
                    .diagnostics
                    .push(UsageFetchDiagnostic::error(provider, message));
            }
        }
        hints.bind(&report);
        Some(cache::Reading {
            stamp: cache::Stamp {
                fetched_at: cache::unix_now(),
                revision: self.initial.revisions[i],
                started_ns: self.started_ns,
            },
            report,
            hints,
            cached: false,
        })
    }
}

#[cfg(test)]
mod tests {
    mod cancel;

    use super::*;
    use axum::Json;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use serde_json::json;
    use std::net::SocketAddr;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::net::TcpListener;

    #[derive(Clone)]
    struct Fixture {
        claude: StatusCode,
        hits: Arc<AtomicUsize>,
    }

    impl Fixture {
        fn bump(&self) {
            self.hits.fetch_add(1, Ordering::SeqCst);
        }
    }

    async fn claude_handler(State(fixture): State<Arc<Fixture>>) -> impl IntoResponse {
        fixture.bump();
        (
            fixture.claude,
            Json(json!({
                "five_hour": { "utilization": 10.0, "resets_at": "2026-08-19T18:00:00Z" },
                "seven_day": { "utilization": 30.0, "resets_at": "2026-08-24T00:18:00Z" }
            })),
        )
    }

    async fn kimi_handler(State(fixture): State<Arc<Fixture>>) -> impl IntoResponse {
        fixture.bump();
        Json(json!({
            "user": { "membership": { "level": "LEVEL_INTERMED" } },
            "usage": { "limit": "100", "remaining": "34", "resetTime": "2026-08-19T12:04:00Z" }
        }))
    }

    async fn grok_subs(State(fixture): State<Arc<Fixture>>) -> impl IntoResponse {
        fixture.bump();
        Json(json!({
            "subscriptions": [{ "status": "active", "tier": "SUBSCRIPTION_TIER_UNKNOWN" }]
        }))
    }

    async fn grok_tasks(State(fixture): State<Arc<Fixture>>) -> impl IntoResponse {
        fixture.bump();
        Json(json!({
            "usage": 30.0,
            "limit": 100.0,
            "resetTime": "2026-08-24T00:18:00Z"
        }))
    }

    async fn codex_handler(State(fixture): State<Arc<Fixture>>) -> impl IntoResponse {
        fixture.bump();
        Json(json!({
            "email": "user@example.com",
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": { "used_percent": 40.0, "limit_window_seconds": 18000, "reset_at": 1780000000 },
                "secondary_window": { "used_percent": 20.0, "limit_window_seconds": 604800, "reset_at": 1780000000 }
            }
        }))
    }

    async fn spawn_server(
        claude_status: StatusCode,
    ) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let fixture = Arc::new(Fixture {
            claude: claude_status,
            hits: hits.clone(),
        });
        let app = axum::Router::new()
            .route("/oauth/usage", get(claude_handler))
            .route("/coding/v1/usages", get(kimi_handler))
            .route("/rest/subscriptions", get(grok_subs))
            .route("/rest/tasks/usage", get(grok_tasks))
            .route("/backend-api/wham/usage", get(codex_handler))
            .with_state(fixture);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr: SocketAddr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        (format!("http://{addr}"), hits, handle)
    }

    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct EnvGuard {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn unset(key: &'static str) -> Self {
            let previous = std::env::var_os(key);
            unsafe { std::env::remove_var(key) };
            Self { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            unsafe {
                if let Some(value) = &self.previous {
                    std::env::set_var(self.key, value);
                } else {
                    std::env::remove_var(self.key);
                }
            }
        }
    }

    fn isolate_credential_env() -> [EnvGuard; 4] {
        [
            EnvGuard::unset("GROK_HOME"),
            EnvGuard::unset("KIMI_CODE_HOME"),
            EnvGuard::unset("CODEX_HOME"),
            EnvGuard::unset("XDG_DATA_HOME"),
        ]
    }

    fn write_creds(home: &Path) {
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude").join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"claude-token","subscriptionType":"pro"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".kimi-code").join("credentials")).unwrap();
        std::fs::write(
            home.join(".kimi-code")
                .join("credentials")
                .join("kimi-code.json"),
            r#"{"access_token":"kimi-token"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".grok")).unwrap();
        std::fs::write(
            home.join(".grok").join("auth.json"),
            r#"{"auth.x.ai":{"key":"grok-token","email":"grok@example.com"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(
            home.join(".codex").join("auth.json"),
            r#"{"tokens":{"access_token":"codex-token"}}"#,
        )
        .unwrap();
    }

    fn ctx(home: &Path, base: &str) -> FetchContext {
        FetchContext {
            endpoints: UsageEndpoints {
                claude_usage: format!("{base}/oauth/usage"),
                kimi_usage: format!("{base}/coding/v1/usages"),
                grok_subscriptions: format!("{base}/rest/subscriptions"),
                grok_task_usage: format!("{base}/rest/tasks/usage"),
                codex_usage: format!("{base}/backend-api/wham/usage"),
            },
            user_home: home.to_path_buf(),
            cache_path: Some(home.join("cache.json")),
            timeout: Duration::from_secs(2),
        }
    }

    fn unix_now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }

    fn marker_report() -> UsageFetchReport {
        UsageFetchReport {
            outputs: vec![UsageOutput {
                provider: "Cached".into(),
                account: None,
                credential_source: None,
                plan: Some("cached".into()),
                email: None,
                metrics: Vec::new(),
            }],
            diagnostics: Vec::new(),
        }
    }

    fn write_cache(path: &Path, fetched_at: u64, report: UsageFetchReport) {
        let document = serde_json::json!({
            "fetched_at": fetched_at,
            "report": report,
        });
        std::fs::write(path, serde_json::to_string(&document).unwrap()).unwrap();
    }

    fn set_mtime_old(path: &Path) {
        let modified = SystemTime::now()
            .checked_sub(Duration::from_secs(3600))
            .expect("mtime age");
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open cache")
            .set_modified(modified)
            .expect("set mtime");
    }

    fn read_creds(home: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        [
            home.join(".claude/.credentials.json"),
            home.join(".kimi-code/credentials/kimi-code.json"),
            home.join(".grok/auth.json"),
            home.join(".codex/auth.json"),
        ]
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
    }

    #[tokio::test]
    async fn quota_refresh_rejects_impossible_provider_start_times() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::AppPaths::with_root(dir.path().join("runtime")).unwrap();
        write_creds(dir.path());
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let mut context = ctx(dir.path(), &base);
        let path = paths.subscription_cache_path();
        context.cache_path = Some(path.clone());
        let now = unix_now();
        cache::CLOCK.set(Some(now));
        let fresh = fetch_all(&context, true).await;
        assert_eq!(fresh.report.outputs.len(), 4);
        let mut original: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        original["report"]["outputs"][2]["plan"] = json!("stale");
        for bypass in [false, true] {
            for bad in [u64::MAX, (now + 1) * 1_000_000_000, now * 1_000_000_000 + 1] {
                original["providers"]["grok"]["started_ns"] = json!(bad);
                std::fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
                hits.store(0, Ordering::SeqCst);
                let current = fetch_all(&context, bypass).await;
                assert_ne!(current.report.outputs[2].plan.as_deref(), Some("stale"));
                assert_eq!(hits.load(Ordering::SeqCst), if bypass { 5 } else { 2 });
                assert!(!std::fs::read_to_string(&path).unwrap().contains("stale"));
            }
        }
        cache::CLOCK.set(None);
        server.abort();
    }

    #[tokio::test]
    async fn quota_ttl_uses_record_time_with_an_inclusive_boundary() {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::AppPaths::with_root(dir.path().join("runtime")).unwrap();
        std::fs::create_dir_all(&paths.cache_dir).unwrap();
        write_creds(dir.path());
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let mut context = ctx(dir.path(), &base);
        let path = paths.subscription_cache_path();
        context.cache_path = Some(path.clone());
        let mut policy = SharedPolicy::load(&paths).unwrap();
        const NOW: u64 = 1_800_000_000;
        cache::CLOCK.set(Some(NOW));
        for seconds in [300_u64, 600] {
            if seconds == 600 {
                policy = policy.save(&[PolicyChange::QuotaTtl(600)]).unwrap();
            }
            assert_eq!(u64::from(policy.quota_ttl_seconds()), seconds);
            for (at, hit) in [
                (NOW - seconds + 1, true),
                (NOW - seconds, true),
                (NOW - seconds - 1, false),
                (NOW + 1, false),
                (0, false),
            ] {
                write_cache(&path, at, marker_report());
                let result = fetch_all(&context, false).await;
                assert_eq!(result.cache_hit, hit, "ttl={seconds}, at={at}");
                assert_eq!(hits.swap(0, Ordering::SeqCst), if hit { 0 } else { 5 });
            }
        }
        cache::CLOCK.set(None);
        server.abort();
    }

    mod quota_cache_ttl {
        use super::*;
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use tokio::sync::Notify;

        const START: u64 = 1_800_000_000;

        #[tokio::test]
        async fn queued_cache_respects_shorter_ttl_but_live_results_remain() -> anyhow::Result<()> {
            let _lock = ENV_LOCK.lock().await;
            let _env = isolate_credential_env();
            let home = tempfile::tempdir()?;
            let paths = crate::AppPaths::with_root(home.path().to_owned())?;
            write_creds(home.path());
            let (base, hits, server) = spawn_server(StatusCode::TOO_MANY_REQUESTS).await;
            let mut context = ctx(home.path(), &base);
            context.cache_path = Some(paths.subscription_cache_path());

            cache::CLOCK.set(Some(START));
            let mut live = fetch_all_cancellable(&context, true, None, || false).await;
            cache::CLOCK.set(Some(START + 120));
            let mut queued = fetch_all_cancellable(&context, false, None, || false).await;
            server.abort();
            assert_eq!(hits.load(Ordering::SeqCst), 5);
            assert!(queued.outcome.cache_hit);
            assert_eq!(queued.observation("Kimi"), Some((START, true)));
            assert_eq!(
                queued.diagnostic(0),
                Some(&DiagnosticHint::Http { status: 429 })
            );

            SharedPolicy::load(&paths)?.save(&[PolicyChange::QuotaTtl(60)])?;
            let current = QuotaAccess::load(&paths);
            queued.restrict_to(current);
            live.restrict_to(current);
            cache::CLOCK.set(None);
            assert_eq!(live.observation("Kimi"), Some((START, false)));
            assert_eq!(
                live.outcome.report.outputs[0].metrics[0].remaining_percent,
                34.
            );
            assert_eq!(
                live.diagnostic(0),
                Some(&DiagnosticHint::Http { status: 429 })
            );
            assert_eq!(queued.observation("Kimi"), None);
            assert_eq!(queued.outcome.report, UsageFetchReport::default());
            assert!(!queued.outcome.cache_hit);
            assert!(queued.metric(0, 0).is_none());
            assert!(queued.diagnostic(0).is_none());
            Ok(())
        }

        #[tokio::test]
        async fn delayed_refresh_cannot_replace_expired_newer_reading() -> anyhow::Result<()> {
            let _lock = ENV_LOCK.lock().await;
            let _env = isolate_credential_env();
            let home = tempfile::tempdir()?;
            let paths = crate::AppPaths::with_root(home.path().to_owned())?;
            write_creds(home.path());
            let policy = SharedPolicy::load(&paths)?
                .save(&[
                    PolicyChange::QuotaTtl(60),
                    PolicyChange::QuotaEnabled("claude".into(), false),
                    PolicyChange::QuotaEnabled("grok".into(), false),
                    PolicyChange::QuotaEnabled("kimi".into(), false),
                ])?
                .save(&[PolicyChange::QuotaEnabled("kimi".into(), true)])?;
            // 另一端可复用旧版 Codex 缓存，迟到的强刷仍需合并它自己的 Codex 读数。
            std::fs::create_dir_all(&paths.cache_dir)?;
            let path = paths.subscription_cache_path();
            write_cache(&path, START - 1, UsageFetchReport::default());
            let (base, hits, server) = spawn_server(StatusCode::OK).await;
            let mut context = ctx(home.path(), &base);
            context.cache_path = Some(path);
            let mut old = context.clone();
            let entered = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let ready = entered.clone();
            let resume = release.clone();
            let app = axum::Router::new().route(
                "/slow",
                get(move || async move {
                    ready.notify_one();
                    resume.notified().await;
                    Json(json!({"usage": {"limit": "100", "remaining": "7"}}))
                }),
            );
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            old.endpoints.kimi_usage = format!("http://{}/slow", listener.local_addr()?);
            let slow = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            cache::CLOCK.set(Some(START));
            let pending =
                tokio::spawn(
                    async move { fetch_all_cancellable(&old, true, None, || false).await },
                );
            tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
            cache::CLOCK.set(Some(START + 1));
            let other = fetch_all_cancellable(&context, false, None, || false).await;
            assert_eq!(other.observation("Kimi"), Some((START + 1, false)));
            assert_eq!(
                other.outcome.report.outputs[0].metrics[0].remaining_percent,
                34.
            );

            cache::CLOCK.set(Some(START + 62));
            release.notify_one();
            let late = pending.await?;
            policy.save(&[PolicyChange::QuotaTtl(300)])?;
            let restored = fetch_all_cancellable(&context, false, None, || false).await;
            cache::CLOCK.set(None);
            slow.abort();
            server.abort();
            assert!(restored.outcome.cache_hit);
            assert_eq!(restored.observation("Kimi"), Some((START + 1, true)));
            assert_eq!(
                restored.outcome.report.outputs[0].metrics[0].remaining_percent,
                34.
            );
            assert!(restored.observation("Codex").is_some());
            assert_eq!(hits.load(Ordering::SeqCst), 2);
            assert_eq!(late.observation("Kimi"), None);
            assert_eq!(late.outcome.report.outputs[0].provider, "Codex");
            Ok(())
        }
    }

    #[tokio::test]
    async fn quota_grok_reports_http_failure_unless_one_endpoint_has_data() -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};

        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let home = tempfile::tempdir()?;
        write_creds(home.path());
        let paths = crate::AppPaths::with_root(home.path().to_owned())?;
        SharedPolicy::load(&paths)?.save(
            &["claude", "kimi", "codex"].map(|id| PolicyChange::QuotaEnabled(id.into(), false)),
        )?;
        for status in [401, 429, 503] {
            let (base, hits, server) = spawn_server(StatusCode::from_u16(status)?).await;
            let mut context = ctx(home.path(), &base);
            let api = &mut context.endpoints;
            let tasks = std::mem::replace(&mut api.grok_task_usage, api.claude_usage.clone());
            api.grok_subscriptions = api.claude_usage.clone();
            for cached in [false, true] {
                let failed = fetch_all_with_presentation(&context, !cached).await;
                assert_eq!(failed.outcome.cache_hit, cached);
                assert_eq!(failed.diagnostic(0), Some(&DiagnosticHint::Http { status }));
                assert_eq!(hits.load(Ordering::SeqCst), 2);
            }
            context.endpoints.grok_task_usage = tasks;
            let partial = fetch_all(&context, true).await;
            assert!(!partial.report.outputs[0].metrics.is_empty());
            server.abort();
        }
        Ok(())
    }

    #[tokio::test]
    async fn quota_changed_claude_login_on_error_never_prints_file_contents() -> anyhow::Result<()>
    {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};

        let home = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(home.path().to_owned())?;
        SharedPolicy::load(&paths)?.save(
            &["grok", "kimi", "codex"].map(|id| PolicyChange::QuotaEnabled(id.into(), false)),
        )?;
        let path = claude::credentials_path(home.path());
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(
            &path,
            r#"{"claudeAiOauth":{"accessToken":"synthetic-before"}}"#,
        )?;
        let app = axum::Router::new().route(
            "/oauth/usage",
            get(move || async move {
                std::fs::write(path, "synthetic-after").unwrap();
                StatusCode::UNAUTHORIZED
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let context = ctx(home.path(), &format!("http://{}", listener.local_addr()?));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let failed = fetch_all_with_presentation(&context, true).await;
        server.abort();
        assert_eq!(
            failed.diagnostic(0),
            Some(&DiagnosticHint::CredentialsModified)
        );
        assert!(
            !failed.outcome.report.diagnostics[0]
                .message
                .contains("synthetic-")
        );
        Ok(())
    }

    #[tokio::test]
    async fn quota_partial_legacy_cache_preserves_new_limit_errors_and_units() -> anyhow::Result<()>
    {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};

        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let home = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(home.path().join("runtime"))?;
        write_creds(home.path());
        std::fs::create_dir_all(&paths.cache_dir)?;
        let cache = paths.subscription_cache_path();
        std::fs::write(
            &cache,
            serde_json::to_vec(&json!({
                "fetched_at": unix_now(),
                "report": {
                    "outputs": [{"provider":"Codex", "metrics":[
                        {"label":"Legacy", "used_percent":20.0, "remaining_percent":80.0}
                    ]}],
                    "diagnostics": []
                }
            }))?,
        )?;
        let change = |id: &str, enabled| PolicyChange::QuotaEnabled(id.into(), enabled);
        SharedPolicy::load(&paths)?
            .save(&[
                change("claude", false),
                change("kimi", false),
                change("grok", false),
            ])?
            .save(&[change("claude", true), change("kimi", true)])?;
        let (base, hits, server) = spawn_server(StatusCode::TOO_MANY_REQUESTS).await;
        let mut ctx = ctx(home.path(), &base);
        ctx.cache_path = Some(cache);
        for cached in [false, true] {
            let result = fetch_all_with_provider_deadline(
                &ctx,
                false,
                Instant::now() + Duration::from_secs(5),
            )
            .await;
            assert_eq!(result.outcome.cache_hit, cached);
            assert_eq!(result.observation("Codex").map(|v| v.1), Some(true));
            assert_eq!(result.observation("Kimi").map(|v| v.1), Some(cached));
            assert_eq!(
                result.diagnostic(0),
                Some(&DiagnosticHint::Http { status: 429 })
            );
            assert_eq!(result.outcome.report.outputs[0].provider, "Kimi");
            assert_eq!(
                result.metric(0, 0).unwrap().remaining,
                Some(RemainingHint::Integer {
                    remaining: 34,
                    limit: 100
                })
            );
            assert_eq!(result.outcome.report.outputs[1].provider, "Codex");
            assert!(result.metric(1, 0).is_none());
            assert_eq!(hits.load(Ordering::SeqCst), 2);
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn quota_desktop_and_tui_reject_revoked_inflight_and_keep_newer_rows() {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use tokio::sync::Notify;

        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        for desktop_first in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let paths = crate::AppPaths::with_root(dir.path().join("runtime")).unwrap();
            write_creds(dir.path());
            let mut new = ctx(dir.path(), &base);
            new.cache_path = Some(paths.subscription_cache_path());
            let mut old = new.clone();
            let entered = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let ready = entered.clone();
            let finish = release.clone();
            let app = axum::Router::new().route(
                "/slow",
                get(move || async move {
                    ready.notify_one();
                    finish.notified().await;
                    Json(json!({"usage": 7, "limit": 100}))
                }),
            );
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            old.endpoints.grok_task_usage =
                format!("http://{}/slow", listener.local_addr().unwrap());
            old.endpoints.kimi_usage = format!("{base}/missing");
            let slow = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let client = |ctx: FetchContext, desktop: bool| async move {
                if desktop {
                    fetch_all_with_provider_deadline(
                        &ctx,
                        true,
                        Instant::now() + Duration::from_secs(5),
                    )
                    .await
                } else {
                    fetch_all_with_presentation(&ctx, true).await
                }
            };
            let pending = tokio::spawn(client(old, desktop_first));
            tokio::time::timeout(Duration::from_secs(3), entered.notified())
                .await
                .unwrap();
            let off = SharedPolicy::load(&paths)
                .unwrap()
                .save(&[PolicyChange::QuotaEnabled("grok".into(), false)])
                .unwrap();
            let newer = client(new.clone(), !desktop_first).await;
            assert_eq!(newer.outcome.report.outputs.len(), 3);
            assert!(
                newer
                    .outcome
                    .report
                    .outputs
                    .iter()
                    .any(|o| o.provider == "Kimi")
            );
            let count = hits.load(Ordering::SeqCst);
            off.save(&[PolicyChange::QuotaEnabled("grok".into(), true)])
                .unwrap();
            release.notify_one();
            let late = pending.await.unwrap();
            assert!(
                late.outcome
                    .report
                    .outputs
                    .iter()
                    .all(|o| o.provider != "Grok Build")
            );
            assert_eq!(
                count,
                hits.load(Ordering::SeqCst),
                "revoked Grok must not issue a follow-up request"
            );
            let cached = std::fs::read_to_string(paths.subscription_cache_path()).unwrap();
            assert!(!cached.contains("grok@example.com"));
            let fresh = fetch_all_with_presentation(&new, false).await;
            assert_eq!(fresh.outcome.report.outputs.len(), 4);
            assert_eq!(fresh.outcome.report.outputs[1].provider, "Kimi");
            assert_eq!(
                fresh.outcome.report.outputs[1].metrics[0].remaining_percent,
                34.
            );
            assert_eq!(
                hits.load(Ordering::SeqCst),
                count + 2,
                "only the reopened provider needs a fresh check"
            );
            slow.abort();
        }
        server.abort();
    }

    #[test]
    fn quota_revisions_detect_stale_grants_without_blocking_other_provider_edits()
    -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        let root = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(root.path().to_owned())?;
        let path = root.path().join("sync-policy.json");
        std::fs::write(
            &path,
            r#"{"version":1,"quota":{"future":"keep","providers":{"codex":true}}}"#,
        )?;
        let initial = SharedPolicy::load(&paths)?;
        let codex = |enabled| PolicyChange::QuotaEnabled("codex".into(), enabled);
        initial.save(&[codex(false)])?.save(&[codex(true)])?;
        assert!(initial.save(&[codex(false)]).is_err());
        let merged = initial.save(&[PolicyChange::QuotaEnabled("kimi".into(), false)])?;
        assert!(merged.quota_enabled("codex") && !merged.quota_enabled("kimi"));
        let current: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert_eq!(current["quota"]["future"], "keep");
        assert_eq!(current["quota"]["revisions"], json!({"codex":2,"kimi":1}));
        for invalid in [json!({"unknown":1}), json!({"codex":-1}), json!(null)] {
            std::fs::write(
                &path,
                serde_json::to_vec(&json!({"version":1,"quota":{"revisions":invalid}}))?,
            )?;
            assert!(!QuotaAccess::load(&paths).valid());
        }
        let bytes =
            serde_json::to_vec(&json!({"version":1,"quota":{"revisions":{"codex":u64::MAX}}}))?;
        std::fs::write(&path, &bytes)?;
        assert!(SharedPolicy::load(&paths)?.save(&[codex(false)]).is_err());
        assert_eq!(std::fs::read(&path)?, bytes);
        Ok(())
    }

    #[tokio::test]
    async fn quota_policy_disables_cached_and_forced_requests_before_discovery() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let paths = crate::AppPaths::with_root(dir.path().join("runtime")).unwrap();
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let mut context = ctx(dir.path(), &base);
        context.cache_path = Some(paths.subscription_cache_path());
        let warm = fetch_all(&context, true).await;
        assert_eq!(warm.report.outputs.len(), 4);
        PROBES.set([0; 4]);
        assert_eq!(hits.swap(0, Ordering::SeqCst), 5);

        for policy in [
            include_str!("../../tests/fixtures/policy/all-disabled.json"),
            "{",
            r#"{"version":1,"quota":{"ttl_seconds":59}}"#,
        ] {
            std::fs::write(paths.root_dir.join("sync-policy.json"), policy).unwrap();
            for bypass in [false, true] {
                let result = fetch_all(&context, bypass).await;
                assert!(result.report.outputs.is_empty());
                assert_eq!(PROBES.get(), [0; 4]);
                assert_eq!(hits.load(Ordering::SeqCst), 0);
            }
        }
        std::fs::write(
            paths.root_dir.join("sync-policy.json"),
            include_str!("../../tests/fixtures/policy/subset.json"),
        )
        .unwrap();
        let result = fetch_all(&context, true).await;
        let providers: Vec<_> = result
            .report
            .outputs
            .iter()
            .map(|o| o.provider.as_str())
            .collect();
        assert_eq!(providers, ["Claude", "Kimi", "Codex"]);
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        assert_eq!(PROBES.get(), [1, 1, 0, 1]);
        server.abort();
    }

    #[tokio::test]
    async fn presentation_live_cache_and_legacy_readers_preserve_report_and_requests() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let before = read_creds(dir.path());
        let (base, hits, server) = spawn_server(StatusCode::TOO_MANY_REQUESTS).await;
        let ctx = ctx(dir.path(), &base);
        let live = fetch_all_with_presentation(&ctx, true).await;
        assert!(!live.outcome.cache_hit);
        assert_eq!(hits.load(Ordering::SeqCst), 5);
        assert!(live.presentation.matches(&live.outcome.report));
        assert_eq!(
            live.presentation.diagnostics,
            vec![Some(DiagnosticHint::Http { status: 429 })]
        );
        assert_eq!(
            live.metric(0, 0).unwrap().remaining,
            Some(RemainingHint::Integer {
                remaining: 34,
                limit: 100
            })
        );
        assert_eq!(
            live.metric(1, 0).unwrap().remaining,
            Some(RemainingHint::Rounded {
                remaining: 70.0,
                limit: 100.0
            })
        );
        let cached = fetch_all_with_presentation(&ctx, false).await;
        assert!(cached.outcome.cache_hit);
        assert_eq!(cached.outcome.report, live.outcome.report);
        assert_eq!(cached.presentation, live.presentation);
        assert_eq!(hits.load(Ordering::SeqCst), 5);

        #[derive(serde::Deserialize)]
        struct OldReader {
            fetched_at: u64,
            report: UsageFetchReport,
        }
        let path = ctx.cache_path.as_ref().unwrap();
        let bytes = std::fs::read(path).unwrap();
        let old: OldReader = serde_json::from_slice(&bytes).unwrap();
        assert!(old.fetched_at > 0);
        assert_eq!(old.report, live.outcome.report);
        let metadata = serde_json::to_string(&live.presentation).unwrap();
        for forbidden in [
            "claude-token",
            "kimi-token",
            "grok-token",
            "codex-token",
            "@",
            "language",
            "usage unavailable",
        ] {
            assert!(!metadata.contains(forbidden), "metadata leaked {forbidden}");
        }

        let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut unknown_window = original["presentation"].clone();
        unknown_window["metrics"][0][0]["window"] = serde_json::json!("future_window");
        let mut invalid_quantity = original["presentation"].clone();
        invalid_quantity["metrics"][0][0]["remaining"] =
            serde_json::json!({"Integer":{"remaining":34}});
        let mut wrong_shape = original["presentation"].clone();
        wrong_shape["metrics"] = serde_json::json!([]);
        let mut extra_field = original["presentation"].clone();
        extra_field["diagnostics"][0]["Http"]["language"] = serde_json::json!("zh");
        for malformed in [
            serde_json::json!("broken"),
            serde_json::json!({"fingerprint":"wrong","metrics":[],"diagnostics":[]}),
            serde_json::json!(null),
            unknown_window,
            invalid_quantity,
            wrong_shape,
            extra_field,
        ] {
            let mut doc = original.clone();
            doc["presentation"] = malformed;
            std::fs::write(path, serde_json::to_vec(&doc).unwrap()).unwrap();
            let loaded = fetch_all_with_presentation(&ctx, false).await;
            assert!(loaded.outcome.cache_hit);
            assert_eq!(loaded.outcome.report, live.outcome.report);
            assert!(!loaded.presentation.matches(&loaded.outcome.report));
        }
        let mut old_doc = original.clone();
        old_doc.as_object_mut().unwrap().remove("presentation");
        std::fs::write(path, serde_json::to_vec(&old_doc).unwrap()).unwrap();
        let old = fetch_all(&ctx, false).await;
        assert!(old.cache_hit);
        assert_eq!(old.report, live.outcome.report);
        let mut mismatched = original;
        mismatched["report"]["outputs"][0]["plan"] = serde_json::json!("changed");
        std::fs::write(path, serde_json::to_vec(&mismatched).unwrap()).unwrap();
        let loaded = fetch_all_with_presentation(&ctx, false).await;
        assert!(loaded.outcome.cache_hit);
        assert!(!loaded.presentation.matches(&loaded.outcome.report));
        assert_eq!(hits.load(Ordering::SeqCst), 5);
        assert_eq!(read_creds(dir.path()), before);
        server.abort();
    }

    #[tokio::test]
    async fn presentation_known_credentials_error_is_captured_before_string_erasure() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        let path = dir.path().join(".claude/.credentials.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        let codex_path = dir.path().join(".codex/auth.json");
        std::fs::write(&codex_path, "{}").unwrap();
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let result = fetch_all_with_presentation(&ctx(dir.path(), &base), true).await;
        assert_eq!(
            result.outcome.report.diagnostics[0].message,
            "No Claude OAuth credentials. Run 'claude' to log in."
        );
        assert_eq!(
            result.presentation.diagnostics,
            vec![
                Some(DiagnosticHint::MissingOauth),
                Some(DiagnosticHint::MissingCredentials)
            ]
        );
        assert_eq!(
            result.outcome.report.diagnostics[1].message,
            "No Codex credentials found. Run 'codex' to log in."
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        assert_eq!(std::fs::read(&codex_path).unwrap(), b"{}");
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        server.abort();
    }

    #[tokio::test]
    async fn fetch_all_reads_four_providers_without_writing_credentials() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let claude_before = std::fs::read(dir.path().join(".claude/.credentials.json")).unwrap();
        let kimi_before =
            std::fs::read(dir.path().join(".kimi-code/credentials/kimi-code.json")).unwrap();
        let (base, _hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), true).await;
        server.abort();
        assert!(!outcome.cache_hit);
        let report = outcome.report;

        assert_eq!(report.outputs.len(), 4, "{report:?}");
        assert!(report.diagnostics.is_empty(), "{report:?}");
        assert!(
            report
                .outputs
                .iter()
                .any(|output| output.provider == "Claude")
        );
        assert!(
            report
                .outputs
                .iter()
                .any(|output| output.provider == "Kimi")
        );
        assert!(
            report
                .outputs
                .iter()
                .any(|output| output.provider == "Grok Build")
        );
        assert!(
            report
                .outputs
                .iter()
                .any(|output| output.provider == "Codex")
        );
        assert_eq!(
            std::fs::read(dir.path().join(".claude/.credentials.json")).unwrap(),
            claude_before
        );
        assert_eq!(
            std::fs::read(dir.path().join(".kimi-code/credentials/kimi-code.json")).unwrap(),
            kimi_before
        );
    }

    #[tokio::test]
    async fn one_provider_failure_keeps_other_rows() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let claude_before = std::fs::read(dir.path().join(".claude/.credentials.json")).unwrap();
        let (base, _hits, server) = spawn_server(StatusCode::TOO_MANY_REQUESTS).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), true).await;
        server.abort();
        assert!(!outcome.cache_hit);
        let report = outcome.report;

        assert_eq!(report.outputs.len(), 3, "{report:?}");
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].provider, "Claude");
        assert!(report.diagnostics[0].message.contains("429"));
        assert_eq!(
            std::fs::read(dir.path().join(".claude/.credentials.json")).unwrap(),
            claude_before
        );
    }

    #[tokio::test]
    async fn missing_credentials_are_skipped() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), true).await;
        server.abort();
        assert!(!outcome.cache_hit);
        assert!(outcome.report.outputs.is_empty());
        assert!(outcome.report.diagnostics.is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn expired_fetched_at_is_live_cache_miss() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let before = read_creds(dir.path());
        let fetch_ctx = ctx(dir.path(), "http://127.0.0.1:1");
        let cache_path = fetch_ctx.cache_path.clone().unwrap();
        write_cache(&cache_path, 1, marker_report());
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), false).await;
        server.abort();

        assert!(!outcome.cache_hit);
        assert!(hits.load(Ordering::SeqCst) > 0);
        assert!(
            outcome
                .report
                .outputs
                .iter()
                .any(|output| output.provider == "Claude"),
            "{:?}",
            outcome.report
        );
        assert!(
            !outcome
                .report
                .outputs
                .iter()
                .any(|output| output.provider == "Cached"),
            "{:?}",
            outcome.report
        );
        assert_eq!(read_creds(dir.path()), before);
    }

    #[tokio::test]
    async fn corrupt_cache_is_not_reported_as_hit() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let before = read_creds(dir.path());
        let fetch_ctx = ctx(dir.path(), "http://127.0.0.1:1");
        let cache_path = fetch_ctx.cache_path.clone().unwrap();
        std::fs::write(&cache_path, "{not-json").unwrap();
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), false).await;
        server.abort();

        assert!(!outcome.cache_hit);
        assert!(hits.load(Ordering::SeqCst) > 0);
        assert_eq!(read_creds(dir.path()), before);
    }

    #[tokio::test]
    async fn fresh_fetched_at_with_old_mtime_is_cache_hit() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let before = read_creds(dir.path());
        let fetch_ctx = ctx(dir.path(), "http://127.0.0.1:1");
        let cache_path = fetch_ctx.cache_path.clone().unwrap();
        write_cache(&cache_path, unix_now(), marker_report());
        set_mtime_old(&cache_path);
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), false).await;
        server.abort();

        assert!(outcome.cache_hit);
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(outcome.report, marker_report());
        assert_eq!(read_creds(dir.path()), before);
    }

    #[tokio::test]
    async fn bypass_cache_is_live_miss() {
        let _lock = ENV_LOCK.lock().await;
        let _env = isolate_credential_env();
        let dir = tempfile::tempdir().unwrap();
        write_creds(dir.path());
        let before = read_creds(dir.path());
        let fetch_ctx = ctx(dir.path(), "http://127.0.0.1:1");
        let cache_path = fetch_ctx.cache_path.clone().unwrap();
        write_cache(&cache_path, unix_now(), marker_report());
        let (base, hits, server) = spawn_server(StatusCode::OK).await;
        let outcome = fetch_all(&ctx(dir.path(), &base), true).await;
        server.abort();

        assert!(!outcome.cache_hit);
        assert!(hits.load(Ordering::SeqCst) > 0);
        assert!(
            !outcome
                .report
                .outputs
                .iter()
                .any(|output| output.provider == "Cached"),
            "{:?}",
            outcome.report
        );
        assert_eq!(read_creds(dir.path()), before);
    }
}
