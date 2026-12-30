//! Read-only subscription quota fetchers for the dash Usage tab.

mod cache;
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
    pub(crate) presentation: QuotaPresentationHints,
}

impl QuotaFetchOutcome {
    /// Original units and window identity for an output's metric, if available.
    pub fn metric(&self, output: usize, metric: usize) -> Option<&MetricHint> {
        self.presentation.metrics.get(output)?.get(metric)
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
    fetch(ctx, bypass_cache, None).await
}

/// Like [`fetch_all`], but retain presentation hints and bound each live provider's
/// credential and request sequence by `deadline`. Expiry contributes a timeout
/// diagnostic for that provider without discarding completed results.
pub async fn fetch_all_with_provider_deadline(
    ctx: &FetchContext,
    bypass_cache: bool,
    deadline: Instant,
) -> QuotaFetchOutcome {
    fetch(ctx, bypass_cache, Some(deadline)).await
}

#[cfg(test)]
pub(crate) static QUOTA_FETCHES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

async fn fetch(
    ctx: &FetchContext,
    bypass_cache: bool,
    deadline: Option<Instant>,
) -> QuotaFetchOutcome {
    #[cfg(test)]
    QUOTA_FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if !bypass_cache
        && let Some(path) = &ctx.cache_path
        && let Some((report, presentation)) = cache::load_with_presentation(path)
    {
        return QuotaFetchOutcome {
            outcome: UsageFetchOutcome {
                report,
                cache_hit: true,
            },
            presentation,
        };
    }

    let (report, presentation) = fetch_live(ctx, deadline).await;
    if let Some(path) = &ctx.cache_path {
        cache::save_with_presentation(path, &report, &presentation);
    }
    QuotaFetchOutcome {
        outcome: UsageFetchOutcome {
            report,
            cache_hit: false,
        },
        presentation,
    }
}

async fn fetch_live(
    ctx: &FetchContext,
    deadline: Option<Instant>,
) -> (UsageFetchReport, QuotaPresentationHints) {
    let home = &ctx.user_home;
    let endpoints = &ctx.endpoints;
    let claude = maybe_fetch(
        "Claude",
        claude::has_credentials(home),
        deadline,
        claude::fetch(home, &endpoints.claude_usage, ctx.timeout),
    );
    let kimi = maybe_fetch(
        "Kimi",
        kimi::has_credentials(home),
        deadline,
        kimi::fetch(home, &endpoints.kimi_usage, ctx.timeout),
    );
    let grok = maybe_fetch(
        "Grok Build",
        grok::has_credentials(home),
        deadline,
        grok::fetch(
            home,
            &endpoints.grok_subscriptions,
            &endpoints.grok_task_usage,
            ctx.timeout,
        ),
    );
    let codex = maybe_fetch(
        "Codex",
        codex::has_credentials(home),
        deadline,
        codex::fetch(home, &endpoints.codex_usage, ctx.timeout),
    );

    let (claude, kimi, grok, codex) = tokio::join!(claude, kimi, grok, codex);
    let mut report = UsageFetchReport::default();
    let mut presentation = QuotaPresentationHints::default();
    for (part, hints) in [claude, kimi, grok, codex] {
        report.extend(part);
        presentation.metrics.extend(hints.metrics);
        presentation.diagnostics.extend(hints.diagnostics);
    }
    presentation.bind(&report);
    (report, presentation)
}

async fn maybe_fetch<Fut>(
    provider: &'static str,
    enabled: bool,
    deadline: Option<Instant>,
    fetch: Fut,
) -> (UsageFetchReport, QuotaPresentationHints)
where
    Fut: std::future::Future<Output = anyhow::Result<presentation::PresentedOutput>>,
{
    if !enabled {
        return (
            UsageFetchReport::default(),
            QuotaPresentationHints::default(),
        );
    }
    let result = if let Some(deadline) = deadline {
        tokio::time::timeout_at(deadline.into(), fetch)
            .await
            .unwrap_or_else(|_| {
                Err(presentation::error(
                    format!("{provider} usage request timed out"),
                    DiagnosticHint::Timeout,
                ))
            })
    } else {
        fetch.await
    };
    let mut hints = QuotaPresentationHints::default();
    let report = match result {
        Ok((output, metrics)) => {
            hints.metrics.push(metrics);
            UsageFetchReport {
                outputs: vec![output],
                diagnostics: Vec::new(),
            }
        }
        Err(error) => {
            hints
                .diagnostics
                .push(presentation::diagnostic_hint(&error));
            UsageFetchReport {
                outputs: Vec::new(),
                diagnostics: vec![UsageFetchDiagnostic::error(provider, error.to_string())],
            }
        }
    };
    (report, hints)
}

#[cfg(test)]
mod tests {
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
            live.presentation.metrics[0][0].remaining,
            Some(RemainingHint::Integer {
                remaining: 34,
                limit: 100
            })
        );
        assert_eq!(
            live.presentation.metrics[1][0].remaining,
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
