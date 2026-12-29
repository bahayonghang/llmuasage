use std::{
    collections::HashMap,
    future::Future,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use chrono::{FixedOffset, NaiveDate};
use chrono_tz::Tz;
use rusqlite::InterruptHandle;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::compression::CompressionLayer;
use tracing::{debug, error, info};

use crate::{
    error::{LlmusageError, Result as LlmusageResult},
    models::SourceKind,
    query::{
        ActivityPayload, BehaviorSupport, CostLine, Dashboard, DiagnosticsPayload,
        ExplorerDimension, ExplorerFilters, ExplorerGranularity, ExplorerMetric, ExplorerQuery,
        ExplorerTokenType, LogsQuery, ModelBreakdown, ModelComparePayload, OptimizePayload,
        OverviewPayload, QueryFilter, SourceBreakdown, StatisticsWindow, TokenSummary,
        ToolsPayload, TopSessionRow, TopSessionsQuery, TopSessionsSort, TrendPoint,
    },
    store::Store,
    sync::{JobRegistry, JobStartError, SyncOptions},
};

const WEB_API_TIMEOUT: Duration = Duration::from_secs(5);
const WEB_BEHAVIOR_API_TIMEOUT: Duration = Duration::from_secs(3);
const WEB_DASHBOARD_QUERY_PERMITS: usize = 4;
/// Web/API read connections fail lock waits fast so section timeouts and
/// degraded fallbacks trigger inside the request budget; sync writers keep
/// the 30s default from `Store::open_connection`.
const WEB_READ_BUSY_TIMEOUT: Duration = Duration::from_millis(1_500);
/// Request-boundary cache TTL for `Dashboard::diagnostics()`.
///
/// Baseline (research/baseline.md): one cold diagnostics pass costs ~50ms on
/// a representative 2.7k-file database (~120ms on a 5k-file stress fixture)
/// and every dashboard load used to pay it. 30s keeps that cost amortized
/// while bounding how long an externally deleted file can go unnoticed; sync
/// job completion invalidates the entry immediately, which covers the main
/// freshness path. The query layer itself keeps cold-read semantics.
const DIAGNOSTICS_CACHE_TTL: Duration = Duration::from_secs(30);
const WEB_SERVER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// Controls whether mutation routes are mounted and how write access is guarded.
///
/// The default is `LocalOnly`, which mounts mutation routes and requires a
/// loopback TCP peer plus an Origin/Host allowlist for the bound port.
/// `PublicReadOnly` is set by `serve --public`: mutation routes are **not
/// mounted at all** (404/405 for any write attempt), so Host-header spoofing
/// cannot reach them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteExposure {
    /// Mutation routes accessible only from loopback peers (default).
    LocalOnly,
    /// Mutation routes not mounted; server intended for 0.0.0.0 binding.
    PublicReadOnly,
}

#[cfg(test)]
const PUBLIC_READ_ROUTE_INVENTORY: &[&str] =
    &["/", "/assets/{*path}", "/api/dashboard", "/api/health"];
#[cfg(test)]
const LOOPBACK_ONLY_READ_ROUTE_INVENTORY: &[&str] = &[
    "/api/statistics/recent-sessions",
    "/api/statistics/sessions",
    "/api/statistics/distribution",
    "/api/overview",
    "/api/trends",
    "/api/trends_daily",
    "/api/models",
    "/api/sources",
    "/api/projects",
    "/api/costs",
    "/api/activity",
    "/api/tools",
    "/api/explorer",
    "/api/optimize",
    "/api/compare/models",
    "/api/compare",
    "/api/home_overview",
    "/api/source-summary",
    "/api/heatmap",
    "/api/sessions",
    "/api/hour_of_week",
    "/api/logs",
    "/api/diagnostics",
    "/api/jobs/{id}",
];

mod assets;
mod brand;
mod shell;
mod source_summary;
use source_summary::SourceEvidence;

/// Request-boundary cache for information independent of the current range.
/// Diagnostics and local source evidence have separate entries. Sync completion
/// invalidates both; concurrent readers share one refresh per entry.
struct DashboardCache<T> {
    ttl: Duration,
    entry: std::sync::RwLock<Option<CacheEntry<T>>>,
    compute: tokio::sync::Mutex<()>,
    generation: AtomicU64,
}

struct CacheEntry<T> {
    payload: T,
    computed_at: Instant,
}

#[derive(Debug, Clone, Copy, Serialize)]
struct DashboardQuerySnapshot {
    dashboard_query_inflight: usize,
    timed_out_tasks: u64,
    orphaned_tasks: usize,
    orphan_duration_ms: Option<u64>,
}

struct DashboardQuerySupervisor {
    next_query_id: AtomicU64,
    inflight: AtomicUsize,
    timed_out_tasks: AtomicU64,
    orphaned_tasks: AtomicUsize,
    orphan_duration_ms: AtomicU64,
    has_orphan_duration: AtomicBool,
}

impl DashboardQuerySupervisor {
    fn new() -> Self {
        Self {
            next_query_id: AtomicU64::new(1),
            inflight: AtomicUsize::new(0),
            timed_out_tasks: AtomicU64::new(0),
            orphaned_tasks: AtomicUsize::new(0),
            orphan_duration_ms: AtomicU64::new(0),
            has_orphan_duration: AtomicBool::new(false),
        }
    }

    fn next_query_id(&self) -> u64 {
        self.next_query_id.fetch_add(1, Ordering::Relaxed)
    }

    fn begin_work(self: &Arc<Self>) -> DashboardQueryWorkGuard {
        self.inflight.fetch_add(1, Ordering::AcqRel);
        DashboardQueryWorkGuard {
            supervisor: Arc::clone(self),
        }
    }

    fn supervise<T>(
        self: &Arc<Self>,
        task: JoinHandle<LlmusageResult<T>>,
        query_id: u64,
        section: &'static str,
    ) where
        T: Send + 'static,
    {
        self.timed_out_tasks.fetch_add(1, Ordering::AcqRel);
        self.orphaned_tasks.fetch_add(1, Ordering::AcqRel);
        let supervisor = Arc::clone(self);
        let orphan_started = Instant::now();
        let _supervisor_task = tokio::spawn(async move {
            let outcome = match task.await {
                Ok(Ok(_)) => "ok",
                Ok(Err(LlmusageError::Cancelled { .. })) => "cancelled",
                Ok(Err(_)) => "error",
                Err(error) if error.is_cancelled() => "join_cancelled",
                Err(_) => "join_error",
            };
            let elapsed_ms = orphan_started.elapsed().as_millis() as u64;
            supervisor
                .orphan_duration_ms
                .store(elapsed_ms, Ordering::Release);
            supervisor
                .has_orphan_duration
                .store(true, Ordering::Release);
            supervisor.orphaned_tasks.fetch_sub(1, Ordering::AcqRel);
            debug!(
                event_code = "web.mod.01",
                query_id,
                section,
                orphan_duration_ms = elapsed_ms,
                join_outcome = outcome,
                "Dashboard query orphan settled"
            );
        });
    }

    fn snapshot(&self) -> DashboardQuerySnapshot {
        DashboardQuerySnapshot {
            dashboard_query_inflight: self.inflight.load(Ordering::Acquire),
            timed_out_tasks: self.timed_out_tasks.load(Ordering::Acquire),
            orphaned_tasks: self.orphaned_tasks.load(Ordering::Acquire),
            orphan_duration_ms: self
                .has_orphan_duration
                .load(Ordering::Acquire)
                .then(|| self.orphan_duration_ms.load(Ordering::Acquire)),
        }
    }
}

struct DashboardQueryWorkGuard {
    supervisor: Arc<DashboardQuerySupervisor>,
}

impl Drop for DashboardQueryWorkGuard {
    fn drop(&mut self) {
        self.supervisor.inflight.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Serialize)]
struct WebDiagnosticsPayload {
    #[serde(flatten)]
    diagnostics: DiagnosticsPayload,
    #[serde(flatten)]
    dashboard_queries: DashboardQuerySnapshot,
}

impl<T: Clone> DashboardCache<T> {
    fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entry: std::sync::RwLock::new(None),
            compute: tokio::sync::Mutex::new(()),
            generation: AtomicU64::new(0),
        }
    }

    fn get_fresh(&self) -> Option<T> {
        let guard = self.entry.read().ok()?;
        let entry = guard.as_ref()?;
        (entry.computed_at.elapsed() < self.ttl).then(|| entry.payload.clone())
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn store_if_generation(&self, payload: T, expected_generation: u64) -> bool {
        if let Ok(mut guard) = self.entry.write() {
            if self.generation.load(Ordering::Acquire) != expected_generation {
                return false;
            }
            *guard = Some(CacheEntry {
                payload,
                computed_at: Instant::now(),
            });
            return true;
        }
        false
    }

    fn invalidate(&self) {
        if let Ok(mut guard) = self.entry.write() {
            self.generation.fetch_add(1, Ordering::AcqRel);
            *guard = None;
        }
    }
}

#[derive(Clone)]
pub struct WebState {
    pub store: Store,
    pub jobs: JobRegistry,
    #[doc(hidden)]
    pub dashboard_query_semaphore: Arc<Semaphore>,
    diagnostics_cache: Arc<DashboardCache<DiagnosticsPayload>>,
    source_cache: Arc<DashboardCache<Vec<SourceEvidence>>>,
    dashboard_query_supervisor: Arc<DashboardQuerySupervisor>,
    listener_port: u16,
    statistics_window: StatisticsWindow,
    record_scope: crate::query::RecordScope,
}

impl WebState {
    pub fn new(store: Store) -> Self {
        Self::with_jobs_and_query_limit(store, JobRegistry::default(), WEB_DASHBOARD_QUERY_PERMITS)
    }

    fn with_jobs_and_query_limit(store: Store, jobs: JobRegistry, permits: usize) -> Self {
        Self::with_diagnostics_cache_ttl(store, jobs, permits, DIAGNOSTICS_CACHE_TTL)
    }

    fn with_diagnostics_cache_ttl(
        store: Store,
        jobs: JobRegistry,
        permits: usize,
        diagnostics_cache_ttl: Duration,
    ) -> Self {
        let diagnostics_cache = Arc::new(DashboardCache::new(diagnostics_cache_ttl));
        let source_cache = Arc::new(DashboardCache::new(diagnostics_cache_ttl));
        jobs.register_terminal_hook({
            let cache = Arc::downgrade(&diagnostics_cache);
            let sources = Arc::downgrade(&source_cache);
            move || {
                if let Some(cache) = cache.upgrade() {
                    cache.invalidate();
                }
                if let Some(sources) = sources.upgrade() {
                    sources.invalidate();
                }
            }
        });
        Self {
            store,
            jobs,
            dashboard_query_semaphore: Arc::new(Semaphore::new(permits.max(1))),
            diagnostics_cache,
            source_cache,
            dashboard_query_supervisor: Arc::new(DashboardQuerySupervisor::new()),
            listener_port: 0,
            statistics_window: StatisticsWindow::default(),
            record_scope: Default::default(),
        }
    }

    fn with_listener_port(self, listener_port: u16) -> Self {
        Self {
            listener_port,
            ..self
        }
    }
}

pub(crate) struct BoundWebServer {
    addr: SocketAddr,
    shutdown: CancellationToken,
    task: Option<JoinHandle<std::io::Result<()>>>,
}

impl BoundWebServer {
    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    #[cfg(test)]
    pub(crate) fn from_test_task(task: JoinHandle<std::io::Result<()>>) -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            shutdown: CancellationToken::new(),
            task: Some(task),
        }
    }

    pub(crate) async fn wait(&mut self) -> Result<()> {
        wait_for_server_task(
            self.task
                .as_mut()
                .context("Web server task is no longer owned")?,
        )
        .await
    }

    pub(crate) async fn shutdown(self) -> Result<()> {
        self.shutdown_with_timeout(WEB_SERVER_SHUTDOWN_TIMEOUT)
            .await
    }

    async fn shutdown_with_timeout(mut self, timeout: Duration) -> Result<()> {
        self.shutdown.cancel();
        let mut task = self
            .task
            .take()
            .context("Web server task is no longer owned")?;
        match tokio::time::timeout(timeout, &mut task).await {
            Ok(result) => server_task_result(result),
            Err(_) => {
                task.abort();
                let _ = task.await;
                bail!(
                    "Web server at {} did not stop within {} seconds",
                    self.addr,
                    timeout.as_secs_f64()
                );
            }
        }
    }

    pub(crate) fn detach_with_error_logging(mut self) -> SocketAddr {
        let addr = self.addr;
        if let Some(task) = self.task.take() {
            tokio::spawn(async move {
                if let Err(err) = server_task_result(task.await) {
                    error!(event_code = "web.mod.02", %addr, error = %err, "detached Web server stopped unexpectedly");
                }
            });
        }
        addr
    }
}

impl Drop for BoundWebServer {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            self.shutdown.cancel();
            task.abort();
        }
    }
}

async fn wait_for_server_task(task: &mut JoinHandle<std::io::Result<()>>) -> Result<()> {
    server_task_result(task.await)
}

fn server_task_result(
    result: std::result::Result<std::io::Result<()>, tokio::task::JoinError>,
) -> Result<()> {
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => Err(err).context("Web server task returned an error"),
        Err(err) if err.is_panic() => Err(err).context("Web server task panicked"),
        Err(err) => Err(err).context("Web server task was cancelled"),
    }
}

pub async fn serve(store: Store, preferred_port: Option<u16>) -> Result<SocketAddr> {
    serve_on(store, preferred_port, IpAddr::V4(Ipv4Addr::LOCALHOST)).await
}

pub(crate) async fn serve_on(
    store: Store,
    preferred_port: Option<u16>,
    bind_ip: IpAddr,
) -> Result<SocketAddr> {
    Ok(
        bind_server(store, preferred_port, bind_ip, WriteExposure::LocalOnly)
            .await?
            .detach_with_error_logging(),
    )
}

pub(crate) async fn bind_server(
    store: Store,
    preferred_port: Option<u16>,
    bind_ip: IpAddr,
    write_exposure: WriteExposure,
) -> Result<BoundWebServer> {
    /*
     * ========================================================================
     * 步骤1：绑定本地监听端口
     * ========================================================================
     * 目标：
     * 1) 监听调用方指定的 IPv4 地址
     * 2) 复用既有端口探测顺序
     * 3) 命中端口后再组装路由，把真实监听端口写入写守卫 allowlist
     */
    info!(event_code = "web.mod.03", "开始绑定本地 Web UI 监听端口");

    let ports = if let Some(port) = preferred_port {
        vec![port]
    } else {
        vec![37421, 37422, 37423, 0]
    };

    let mut bind_errors = Vec::new();
    for port in ports {
        let attempted_addr = SocketAddr::new(bind_ip, port);
        match TcpListener::bind(attempted_addr).await {
            Ok(listener) => {
                let addr = listener.local_addr()?;
                info!(event_code = "web.mod.04", "开始组装本地 Web UI 路由");
                let state = WebState::new(store).with_listener_port(addr.port());
                let app = match write_exposure {
                    WriteExposure::LocalOnly => loopback_router(),
                    WriteExposure::PublicReadOnly => public_router(),
                };
                // 对 CSS/JS/SVG 与 JSON API 做 gzip/br 压缩协商；未发 Accept-Encoding 的客户端不受影响。
                let app = app.layer(CompressionLayer::new()).with_state(state);
                info!(event_code = "web.mod.05", exposure = ?write_exposure,
                    "完成本地 Web UI 路由组装"
                );
                let shutdown = CancellationToken::new();
                let shutdown_signal = shutdown.clone();
                let task = tokio::spawn(async move {
                    axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .with_graceful_shutdown(shutdown_signal.cancelled_owned())
                    .await
                });
                info!(event_code = "web.mod.06", %addr, "完成本地 Web UI 监听端口绑定");
                return Ok(BoundWebServer {
                    addr,
                    shutdown,
                    task: Some(task),
                });
            }
            Err(err) => bind_errors.push(format!("{attempted_addr}: {err}")),
        }
    }

    bail!(
        "Unable to bind the Web dashboard listener; attempts: {}",
        bind_errors.join("; ")
    );
}

fn browser_shell_router(index: axum::routing::MethodRouter<WebState>) -> Router<WebState> {
    Router::new()
        .route("/", index)
        .route("/assets/{*path}", get(asset_file))
        .layer(middleware::from_fn(browser_isolation_headers))
}

async fn browser_isolation_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

fn public_router() -> Router<WebState> {
    browser_shell_router(get(index_public))
        .route("/api/dashboard", get(api_public_dashboard))
        .route("/api/health", get(api_public_health))
}

fn loopback_router() -> Router<WebState> {
    browser_shell_router(get(index_live))
        .route("/api/dashboard", get(api_dashboard))
        .route(
            "/api/statistics/distribution",
            get(api_statistics_distribution),
        )
        .route("/api/statistics/recent-sessions", get(api_recent_sessions))
        .route("/api/statistics/sessions", get(api_session_analysis))
        .route("/api/overview", get(api_overview))
        .route("/api/trends", get(api_trends))
        .route("/api/trends_daily", get(api_trends_daily))
        .route("/api/models", get(api_models))
        .route("/api/sources", get(api_sources))
        .route("/api/projects", get(api_projects))
        .route("/api/costs", get(api_costs))
        .route("/api/activity", get(api_activity))
        .route("/api/tools", get(api_tools))
        .route("/api/explorer", get(api_explorer))
        .route("/api/optimize", get(api_optimize))
        .route("/api/compare/models", get(api_compare_models))
        .route("/api/compare", get(api_compare))
        .route("/api/source-summary", get(api_source_summary))
        .route("/api/home_overview", get(api_home_overview))
        .route("/api/heatmap", get(api_heatmap))
        .route("/api/sessions", get(api_sessions))
        .route("/api/hour_of_week", get(api_hour_of_week))
        .route("/api/logs", get(api_logs))
        .route("/api/diagnostics", get(api_diagnostics))
        .route("/api/jobs/{id}", get(api_jobs_get))
        .route("/api/health", get(api_health))
        .route("/api/diagnostics/forget", post(api_diagnostics_forget))
        .route("/api/jobs", post(api_jobs_start))
        .route("/api/jobs/{id}/cancel", post(api_jobs_cancel))
}

pub fn snapshot_index_html() -> String {
    shell::snapshot_index_html()
}

pub fn live_index_html() -> String {
    shell::live_index_html()
}

pub(crate) fn asset_manifest() -> &'static [assets::WebAsset] {
    assets::asset_manifest()
}

async fn index_live() -> Html<&'static str> {
    // 根页面只依赖编译期版本号与 registry，进程内内容固定，生成一次后复用。
    static INDEX_HTML: OnceLock<String> = OnceLock::new();
    Html(INDEX_HTML.get_or_init(live_index_html))
}

async fn index_public() -> Html<&'static str> {
    static INDEX_HTML: OnceLock<String> = OnceLock::new();
    Html(INDEX_HTML.get_or_init(shell::public_index_html))
}

async fn asset_file(Path(path): Path<String>, headers: HeaderMap) -> Response {
    let normalized = path.trim_start_matches('/');
    match assets::find_asset(normalized) {
        Some(asset) => asset.as_response(&headers),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Serialize)]
struct PublicDashboardPayload {
    access: PublicAccessPayload,
    overview: PublicOverviewPayload,
    trends: Vec<PublicTrendPoint>,
    models: Vec<PublicModelBreakdown>,
    sources: Vec<PublicSourceBreakdown>,
    projects: [PublicProjectBreakdown; 0],
    costs: Vec<PublicCostLine>,
    health: PublicDashboardHealth,
    diagnostics: PublicDashboardDiagnostics,
}

#[derive(Serialize)]
struct PublicAccessPayload {
    mode: &'static str,
    local_details_available: bool,
}

#[derive(Serialize)]
struct PublicOverviewPayload {
    generated_at: String,
    total: PublicTokenSummary,
    last_24h: PublicTokenSummary,
    source_count: i64,
    bucket_count: i64,
    total_events: i64,
    last_24h_events: i64,
    total_cost_usd: f64,
    cache_efficiency: f64,
    last_sync_at: Option<String>,
    last_export_at: Option<String>,
}

#[derive(Serialize)]
struct PublicTokenSummary {
    input_tokens: i64,
    cache_creation_tokens: i64,
    cache_read_tokens: i64,
    output_tokens: i64,
    reasoning_output_tokens: i64,
    total_tokens: i64,
}

#[derive(Serialize)]
struct PublicTrendPoint {
    label: String,
    total_tokens: i64,
}

#[derive(Serialize)]
struct PublicModelBreakdown {
    model: String,
    input_tokens: i64,
    cache_creation_tokens: i64,
    cache_read_tokens: i64,
    output_tokens: i64,
    reasoning_output_tokens: i64,
    total_tokens: i64,
    event_count: i64,
    cost_with_cache_usd: f64,
    cost_without_cache_usd: f64,
    cache_savings_usd: f64,
    pricing_status: String,
}

#[derive(Serialize)]
struct PublicSourceBreakdown {
    source: String,
    total_tokens: i64,
    last_event_at: Option<String>,
    event_count: i64,
}

#[derive(Serialize)]
struct PublicProjectBreakdown;

#[derive(Serialize)]
struct PublicCostLine {
    source: String,
    model: String,
    total_tokens: i64,
    estimated_cost_usd: f64,
    event_count: i64,
}

#[derive(Serialize)]
struct PublicDashboardHealth {
    available: bool,
}

#[derive(Serialize)]
struct PublicDashboardDiagnostics {
    available: bool,
}

#[derive(Serialize)]
struct PublicHealthPayload {
    status: &'static str,
    exposure: &'static str,
}

impl From<TokenSummary> for PublicTokenSummary {
    fn from(value: TokenSummary) -> Self {
        Self {
            input_tokens: value.input_tokens,
            cache_creation_tokens: value.cache_creation_tokens,
            cache_read_tokens: value.cache_read_tokens,
            output_tokens: value.output_tokens,
            reasoning_output_tokens: value.reasoning_output_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

impl From<OverviewPayload> for PublicOverviewPayload {
    fn from(value: OverviewPayload) -> Self {
        Self {
            generated_at: value.generated_at,
            total: value.total.into(),
            last_24h: value.last_24h.into(),
            source_count: value.source_count,
            bucket_count: value.bucket_count,
            total_events: value.total_events,
            last_24h_events: value.last_24h_events,
            total_cost_usd: value.total_cost_usd,
            cache_efficiency: value.cache_efficiency,
            last_sync_at: value.last_sync_at,
            last_export_at: value.last_export_at,
        }
    }
}

impl From<TrendPoint> for PublicTrendPoint {
    fn from(value: TrendPoint) -> Self {
        Self {
            label: value.label,
            total_tokens: value.total_tokens,
        }
    }
}

impl From<ModelBreakdown> for PublicModelBreakdown {
    fn from(value: ModelBreakdown) -> Self {
        Self {
            model: value.model,
            input_tokens: value.input_tokens,
            cache_creation_tokens: value.cache_creation_tokens,
            cache_read_tokens: value.cache_read_tokens,
            output_tokens: value.output_tokens,
            reasoning_output_tokens: value.reasoning_output_tokens,
            total_tokens: value.total_tokens,
            event_count: value.event_count,
            cost_with_cache_usd: value.cost_with_cache_usd,
            cost_without_cache_usd: value.cost_without_cache_usd,
            cache_savings_usd: value.cache_savings_usd,
            pricing_status: value.pricing_status,
        }
    }
}

impl From<SourceBreakdown> for PublicSourceBreakdown {
    fn from(value: SourceBreakdown) -> Self {
        Self {
            source: value.source,
            total_tokens: value.total_tokens,
            last_event_at: value.last_event_at,
            event_count: value.event_count,
        }
    }
}

impl From<CostLine> for PublicCostLine {
    fn from(value: CostLine) -> Self {
        Self {
            source: value.source,
            model: value.model,
            total_tokens: value.total_tokens,
            estimated_cost_usd: value.estimated_cost_usd,
            event_count: value.event_count,
        }
    }
}

/// Extract the clock once for every query dispatched by this HTTP request.
struct StatisticsRequest {
    state: WebState,
    params: HashMap<String, String>,
}

impl axum::extract::FromRequestParts<WebState> for StatisticsRequest {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        shared: &WebState,
    ) -> std::result::Result<Self, Response> {
        let Query(params) = Query::<HashMap<String, String>>::from_request_parts(parts, shared)
            .await
            .map_err(IntoResponse::into_response)?;
        let statistics_window = StatisticsWindow::parse(
            params.get("range").map(String::as_str),
            params.get("as_of").map(String::as_str),
        )
        .map_err(|detail| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":{"code":"invalid_query","detail":detail}})),
            )
                .into_response()
        })?;
        let record_scope = crate::query::RecordScope::parse(
            params.get("start_at").map(String::as_str),
            params.get("end_at").map(String::as_str),
            params.get("canonical_session").map(String::as_str),
        )
        .map_err(|detail| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":{"code":"invalid_query","detail":detail}})),
            )
                .into_response()
        })?;
        let state = WebState {
            record_scope,
            statistics_window,
            ..shared.clone()
        };
        Ok(Self { state, params })
    }
}

async fn api_public_dashboard(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = public_dashboard_filter_from_params(&params);
    let window = dashboard_window_from_params(&params).to_string();
    api_json_async(
        "/api/dashboard",
        load_via_dashboard(state, "public-dashboard", move |dashboard| {
            Ok(PublicDashboardPayload {
                access: PublicAccessPayload {
                    mode: "public_read_only",
                    local_details_available: false,
                },
                overview: dashboard.overview(&filter)?.into(),
                trends: dashboard
                    .trends(&window, &filter)?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                models: dashboard
                    .model_breakdown(&filter)?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                sources: dashboard
                    .source_breakdown(&filter)?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                projects: [],
                costs: dashboard
                    .cost_breakdown(&filter)?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                health: PublicDashboardHealth { available: false },
                diagnostics: PublicDashboardDiagnostics { available: false },
            })
        }),
    )
    .await
}

async fn api_public_health() -> Json<PublicHealthPayload> {
    Json(PublicHealthPayload {
        status: "ok",
        exposure: "public_read_only",
    })
}

async fn api_dashboard(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    let scope = dashboard_scope_from_params(&params);
    let window = dashboard_window_from_params(&params).to_string();
    api_json_async(
        "/api/dashboard",
        load_dashboard_snapshot_resilient(state, filter, scope, window),
    )
    .await
}

async fn api_recent_sessions(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let Ok(size) = params
        .get("page_size")
        .map(|s| s.parse::<u32>())
        .transpose()
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":{"code":"invalid_query","detail":"invalid page size"}})),
        )
            .into_response();
    };
    let filter = dashboard_filter_from_params(&params);
    let scope = state.record_scope.clone();
    let cursor = params.get("cursor").cloned();
    let validate = match params.get("validate_cursor").map(String::as_str) {
        None | Some("false") => false,
        Some("true") => true,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":{"code":"invalid_query","detail":"invalid validate_cursor"}})),
            )
                .into_response();
        }
    };
    let result = load_via_dashboard(state, "recent-sessions", move |dashboard| {
        if validate {
            let cursor = cursor
                .as_deref()
                .ok_or(LlmusageError::InvalidSessionCursor)?;
            dashboard.validate_recent_session_cursor(&filter, &scope, cursor)?;
            return Ok(None);
        }
        dashboard
            .recent_sessions(&filter, &scope, size.unwrap_or_default(), cursor.as_deref())
            .map(Some)
    })
    .await;
    match result {
        Err(crate::LlmusageError::InvalidSessionCursor) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":{"code":"invalid_cursor"}})),
        )
            .into_response(),
        Err(crate::LlmusageError::StaleSessionCursor) => (
            StatusCode::CONFLICT,
            Json(json!({"error":{"code":"stale_cursor"}})),
        )
            .into_response(),
        result => api_json("/api/statistics/recent-sessions", result),
    }
}

async fn api_session_analysis(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/statistics/sessions",
        load_via_dashboard(state, "session-analysis", move |dashboard| {
            dashboard.session_analysis(&filter)
        }),
    )
    .await
}

async fn api_statistics_distribution(
    StatisticsRequest { state, params }: StatisticsRequest,
) -> Response {
    let metric = match params.get("metric").map(String::as_str) {
        None | Some("tokens") => crate::query::StatisticsMetric::Tokens,
        Some("cost") => crate::query::StatisticsMetric::Cost,
        Some("records") => crate::query::StatisticsMetric::Records,
        _ => return (StatusCode::BAD_REQUEST, Json(json!({"error":{"code":"invalid_query","detail":"expected tokens, records or cost"}}))).into_response(),
    };
    let split =
        match params.get("split").map(String::as_str) {
            None => None,
            Some("source") => Some(crate::query::StatisticsSplit::Source),
            Some("model") => Some(crate::query::StatisticsSplit::Model),
            _ => return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":{"code":"invalid_query","detail":"expected source or model"}})),
            )
                .into_response(),
        };
    let scope = state.record_scope.clone();
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/statistics/distribution",
        load_via_dashboard(state, "statistics-distribution", move |d| {
            d.record_distribution(&filter, metric, split, &scope)
        }),
    )
    .await
}

async fn api_overview(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/overview",
        load_via_dashboard(state, "overview", move |d| d.overview(&filter)),
    )
    .await
}

async fn api_trends(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let window = params
        .get("window")
        .cloned()
        .unwrap_or_else(|| "day".to_string());
    let filter = if state.statistics_window.as_of().is_some() {
        dashboard_filter_from_params(&params)
    } else {
        dashboard_filter_from_params_without_window(&params)
    };
    api_json_async(
        "/api/trends",
        load_via_dashboard(state, "trends", move |d| d.trends(&window, &filter)),
    )
    .await
}

async fn api_trends_daily(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/trends_daily",
        load_via_dashboard(state, "trends-daily", move |d| d.trends_daily(&filter)),
    )
    .await
}

async fn api_models(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/models",
        load_via_dashboard(state, "models", move |d| d.model_breakdown(&filter)),
    )
    .await
}

async fn api_sources(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/sources",
        load_via_dashboard(state, "sources", move |d| d.source_breakdown(&filter)),
    )
    .await
}

async fn api_projects(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/projects",
        load_via_dashboard(state, "projects", move |d| d.project_breakdown(&filter)),
    )
    .await
}

async fn api_costs(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/costs",
        load_via_dashboard(state, "costs", move |d| d.cost_breakdown(&filter)),
    )
    .await
}

async fn api_activity(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/activity",
        load_behavior_api(
            state,
            "activity",
            move |d| d.activity_breakdown(&filter),
            degraded_activity,
        ),
    )
    .await
}

async fn api_tools(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/tools",
        load_behavior_api(
            state,
            "tools",
            move |d| d.tool_breakdown(&filter),
            degraded_tools,
        ),
    )
    .await
}

async fn api_explorer(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let query = match explorer_query_from_params(&params) {
        Ok(query) => query,
        Err(detail) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": {
                        "code": "invalid_query",
                        "message": "Explorer 查询参数无效",
                        "detail": detail,
                        "endpoint": "/api/explorer",
                    }
                })),
            )
                .into_response();
        }
    };
    api_json_async(
        "/api/explorer",
        load_via_dashboard(state, "explorer", move |dashboard| {
            dashboard.explorer(&query)
        }),
    )
    .await
}

async fn api_optimize(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/optimize",
        load_behavior_api(
            state,
            "optimize",
            move |d| d.optimize(&filter),
            degraded_optimize,
        ),
    )
    .await
}

async fn api_compare_models(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/compare/models",
        load_via_dashboard(state, "compare-models", move |d| d.compare_models(&filter)),
    )
    .await
}

async fn api_compare(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/compare",
        load_behavior_api(
            state,
            "compare",
            move |d| {
                d.model_compare(
                    &filter,
                    params.get("model_a").map(String::as_str),
                    params.get("model_b").map(String::as_str),
                )
            },
            degraded_compare,
        ),
    )
    .await
}

async fn api_source_summary(State(state): State<WebState>) -> Response {
    api_json_async(
        "/api/source-summary",
        load_cached(
            &state,
            &state.source_cache,
            "source-summary",
            source_summary::load,
        ),
    )
    .await
}

async fn api_home_overview(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    if parse_bool_query(params.get("compact")) {
        return api_json_async(
            "/api/home_overview",
            load_via_dashboard(state, "home-overview", move |d| {
                d.home_overview_compact(&filter)
            }),
        )
        .await;
    }
    api_json_async(
        "/api/home_overview",
        load_via_dashboard(state, "home-overview", move |d| d.home_overview(&filter)),
    )
    .await
}

async fn api_heatmap(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let scope = state.record_scope.clone();
    let days = params
        .get("days")
        .and_then(|raw| raw.parse::<u32>().ok())
        .unwrap_or(365);
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/heatmap",
        load_via_dashboard(state, "heatmap", move |d| {
            d.record_heatmap(&filter, days, &scope)
        }),
    )
    .await
}

#[derive(Debug, Serialize)]
struct TopSessionsPayload {
    support: BehaviorSupport,
    rows: Vec<TopSessionRow>,
}

async fn api_sessions(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let query = TopSessionsQuery {
        filter: dashboard_filter_from_params(&params),
        sort: params
            .get("sort")
            .and_then(|raw| TopSessionsSort::parse(raw))
            .unwrap_or_default(),
        limit: params
            .get("limit")
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or(10),
    };
    let include_pricing = parse_bool_query(params.get("include_pricing"));
    let query_started = Instant::now();
    let result = load_behavior_api(
        state,
        "sessions",
        move |dashboard| {
            Ok(TopSessionsPayload {
                support: supported_section(),
                rows: if include_pricing {
                    dashboard.ranked_sessions(&query)?
                } else {
                    dashboard.top_sessions(&query)?
                },
            })
        },
        |reason| TopSessionsPayload {
            support: degraded_support(reason),
            rows: Vec::new(),
        },
    )
    .await;
    let query_ms = query_started.elapsed().as_secs_f64() * 1_000.0;
    let mut response = api_json("/api/sessions", result);
    if let Ok(value) = HeaderValue::from_str(&format!("sessions-query;dur={query_ms:.2}")) {
        response.headers_mut().insert("server-timing", value);
    }
    response
}

async fn api_hour_of_week(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let filter = dashboard_filter_from_params(&params);
    api_json_async(
        "/api/hour_of_week",
        load_via_dashboard(state, "hour-of-week", move |dashboard| {
            dashboard.hour_of_week(&filter)
        }),
    )
    .await
}

async fn api_logs(StatisticsRequest { state, params }: StatisticsRequest) -> Response {
    let scope = state.record_scope.clone();
    let cursor = params
        .get("cursor")
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty());

    if query_string(&params, "event_key").is_none()
        && let Some(cursor) = cursor.as_deref()
        && crate::query::logs::try_decode_cursor(cursor).is_none()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "code": "invalid_cursor",
                    "message": "logs cursor 必须是 base64url(JSON{event_at,event_key})",
                }
            })),
        )
            .into_response();
    }

    let filter = dashboard_filter_from_params(&params);
    let query = LogsQuery {
        filter,
        page_size: params
            .get("page_size")
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or(50),
        cursor,
        include_total: parse_bool_query(params.get("include_total")),
        include_raw_json: parse_bool_query(
            params
                .get("include_raw")
                .or_else(|| params.get("include_raw_json")),
        ),
        session: if params.contains_key("canonical_session") {
            None
        } else {
            query_string(&params, "session")
        },
        event_key: query_string(&params, "event_key"),
    };

    api_json_async(
        "/api/logs",
        load_via_dashboard(state, "logs", move |d| d.record_logs(&query, &scope)),
    )
    .await
}

async fn api_health(State(state): State<WebState>) -> Response {
    api_json_async(
        "/api/health",
        load_via_dashboard(state, "health", |d| d.health()),
    )
    .await
}

async fn api_diagnostics(State(state): State<WebState>) -> Response {
    api_json_async("/api/diagnostics", async {
        let diagnostics = load_diagnostics_cached(&state).await?;
        Ok(WebDiagnosticsPayload {
            diagnostics,
            dashboard_queries: state.dashboard_query_supervisor.snapshot(),
        })
    })
    .await
}

#[derive(Debug, Deserialize)]
struct ForgetRequest {
    /// Absolute file path the user wants llmusage to forget.
    file_path: String,
    /// Source identifier (`codex` / `claude` / `opencode`). Required when the
    /// same path could exist in multiple sources.
    source: Option<String>,
}

async fn api_diagnostics_forget(
    State(state): State<WebState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<ForgetRequest>,
) -> Response {
    if let Some(response) = reject_untrusted_write(peer, &headers, state.listener_port) {
        return response;
    }
    let Some(source_str) = payload.source.as_deref() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "code": "missing_source",
                    "message": "POST /api/diagnostics/forget 必须显式传 source 字段",
                }
            })),
        )
            .into_response();
    };
    let Some(source) = SourceKind::parse_id(source_str) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "code": "unknown_source",
                    "message": format!("未知 source: {source_str}"),
                }
            })),
        )
            .into_response();
    };

    match state
        .store
        .mark_source_file_deleted(source, "local", &payload.file_path)
    {
        Ok(()) => {
            state.diagnostics_cache.invalidate();
            Json(json!({
                "ok": true,
                "source": source.as_str(),
                "file_path": payload.file_path,
            }))
            .into_response()
        }
        Err(err) => {
            error!(event_code = "web.mod.07", endpoint = "/api/diagnostics/forget", error = %err, "forget failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "error": {
                        "code": "internal_error",
                        "message": "登记 forget 失败",
                    }
                })),
            )
                .into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
struct JobStartRequest {
    recent_days: Option<u32>,
    source: Option<String>,
    parallelism: Option<usize>,
}

impl From<JobStartRequest> for SyncOptions {
    fn from(request: JobStartRequest) -> Self {
        Self {
            rebuild: false,
            recent_days: request.recent_days,
            source: request.source,
            parallelism: request.parallelism,
        }
    }
}

async fn api_jobs_start(
    State(state): State<WebState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(request): Json<JobStartRequest>,
) -> Response {
    if let Some(response) = reject_untrusted_write(peer, &headers, state.listener_port) {
        return response;
    }
    let (job_id, _rx) = match state.jobs.try_start(&state.store, request.into()) {
        Ok(started) => started,
        Err(JobStartError::InvalidRequest(error)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": {
                        "code": error.code.as_str(),
                        "message": error.message,
                    }
                })),
            )
                .into_response();
        }
        Err(JobStartError::Active(rejected)) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": {
                        "code": "sync_job_active",
                        "message": "已有同步任务正在运行或取消中",
                        "active_job_id": rejected.active_job_id,
                    }
                })),
            )
                .into_response();
        }
    };
    let Some(snapshot) = state.jobs.snapshot(&job_id) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "error": {
                    "code": "job_not_found",
                    "message": "刚创建的 job 未能在 registry 中找到",
                }
            })),
        )
            .into_response();
    };
    Json(json!({
        "job_id": job_id,
        "snapshot": snapshot,
    }))
    .into_response()
}

async fn api_jobs_get(State(state): State<WebState>, Path(id): Path<String>) -> Response {
    match state.jobs.snapshot(&id) {
        Some(snapshot) => Json(json!(snapshot)).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": {
                    "code": "job_not_found",
                    "message": format!("未知 job: {id}"),
                }
            })),
        )
            .into_response(),
    }
}

async fn api_jobs_cancel(
    State(state): State<WebState>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = reject_untrusted_write(peer, &headers, state.listener_port) {
        return response;
    }
    if !state.jobs.cancel(&id) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": {
                    "code": "job_not_found",
                    "message": format!("未知 job: {id}"),
                }
            })),
        )
            .into_response();
    }
    Json(json!({
        "ok": true,
        "snapshot": state.jobs.snapshot(&id),
    }))
    .into_response()
}

/// Guard for mutation routes in `LocalOnly` mode.
///
/// Requires a loopback TCP peer, then an Origin/Host allowlist for the bound
/// port. Origin is checked when present; otherwise Host must be a loopback
/// name with that port. Client headers never replace the peer check.
fn reject_untrusted_write(
    peer: SocketAddr,
    headers: &HeaderMap,
    listener_port: u16,
) -> Option<Response> {
    if let Some(response) = reject_non_local_write(peer) {
        return Some(response);
    }
    reject_cross_site_write(headers, listener_port)
}

/// Checks the real TCP peer address (not the client-controlled Host header)
/// so that Host-header spoofing from a remote peer is ineffective.
fn reject_non_local_write(peer: SocketAddr) -> Option<Response> {
    if peer.ip().is_loopback() {
        return None;
    }
    Some(write_guard_error(
        "remote_write_rejected",
        "写入 API 只接受本地连接",
        None,
    ))
}

fn reject_cross_site_write(headers: &HeaderMap, listener_port: u16) -> Option<Response> {
    if listener_port == 0 {
        return Some(write_guard_error(
            "cross_origin_write_rejected",
            "写入 API 只接受本地面板来源",
            None,
        ));
    }
    match unique_header(headers, header::ORIGIN) {
        UniqueHeader::Value(origin) if loopback_write_origin_allowed(origin, listener_port) => None,
        UniqueHeader::Missing => match unique_header(headers, header::HOST) {
            UniqueHeader::Value(host) if loopback_write_host_allowed(host, listener_port) => None,
            _ => Some(write_guard_error(
                "untrusted_host_write_rejected",
                "写入 API 只接受本地面板 Host",
                None,
            )),
        },
        _ => Some(write_guard_error(
            "cross_origin_write_rejected",
            "写入 API 只接受本地面板来源",
            None,
        )),
    }
}

enum UniqueHeader<'a> {
    Missing,
    Invalid,
    Value(&'a str),
}

fn unique_header(headers: &HeaderMap, name: axum::http::HeaderName) -> UniqueHeader<'_> {
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else {
        return UniqueHeader::Missing;
    };
    if values.next().is_some() {
        return UniqueHeader::Invalid;
    }
    match value.to_str() {
        Ok(text) if !text.trim().is_empty() => UniqueHeader::Value(text),
        _ => UniqueHeader::Invalid,
    }
}

fn loopback_write_origin_allowed(origin: &str, listener_port: u16) -> bool {
    let origin = origin.trim();
    let Some(host) = strip_http_scheme(origin) else {
        return false;
    };
    if host
        .bytes()
        .any(|byte| matches!(byte, b'/' | b'\\' | b'?' | b'#' | b'@' | 0))
    {
        return false;
    }
    loopback_write_host_allowed(host, listener_port)
}

fn strip_http_scheme(origin: &str) -> Option<&str> {
    origin
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("http://"))
        .and_then(|_| origin.get(7..))
}

fn loopback_write_host_allowed(host: &str, listener_port: u16) -> bool {
    let Some((name, port)) = split_host_port(host) else {
        return false;
    };
    port == listener_port && is_allowed_loopback_name(name)
}

fn split_host_port(host: &str) -> Option<(&str, u16)> {
    let host = host.trim();
    if let Some(rest) = host.strip_prefix('[') {
        let (name, suffix) = rest.split_once(']')?;
        let port = suffix.strip_prefix(':')?.parse().ok()?;
        return (!name.is_empty()).then_some((name, port));
    }
    let (name, port) = host.rsplit_once(':')?;
    if name.is_empty() || name.contains(['[', ']', ':']) {
        return None;
    }
    Some((name, port.parse().ok()?))
}

fn is_allowed_loopback_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("localhost")
        || name == "127.0.0.1"
        || name.eq_ignore_ascii_case("::1")
}

fn write_guard_error(code: &str, message: &str, detail: Option<String>) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": {
                "code": code,
                "message": message,
                "detail": detail,
            }
        })),
    )
        .into_response()
}

struct DashboardQueryGuard {
    cancelled: Arc<AtomicBool>,
    interrupt: Option<InterruptHandle>,
    armed: bool,
}

impl DashboardQueryGuard {
    fn new(cancelled: Arc<AtomicBool>) -> Self {
        Self {
            cancelled,
            interrupt: None,
            armed: true,
        }
    }

    fn attach(&mut self, interrupt: InterruptHandle) {
        self.interrupt = Some(interrupt);
    }

    fn interrupt(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(interrupt) = &self.interrupt {
            interrupt.interrupt();
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
        self.interrupt = None;
    }
}

impl Drop for DashboardQueryGuard {
    fn drop(&mut self) {
        if self.armed {
            self.interrupt();
        }
    }
}

async fn load_via_dashboard<T, F>(state: WebState, section: &'static str, f: F) -> LlmusageResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Dashboard) -> LlmusageResult<T> + Send + 'static,
{
    load_via_dashboard_with_timeout(state, section, WEB_API_TIMEOUT, f).await
}

/// Loads `Dashboard::diagnostics()` through the request-boundary cache.
///
/// TTL hits return a clone without touching the database; a miss/expiry runs
/// one cold `Dashboard::diagnostics()` via the normal permit/spawn_blocking
/// path while concurrent callers wait on the single-flight mutex and reuse
/// the result. Sync job terminal states invalidate the entry through the
/// `JobRegistry` hook registered in `WebState`.
async fn load_diagnostics_cached(state: &WebState) -> LlmusageResult<DiagnosticsPayload> {
    load_cached(
        state,
        &state.diagnostics_cache,
        "diagnostics",
        Dashboard::diagnostics,
    )
    .await
}

async fn load_cached<T: Clone + Send + Sync + 'static>(
    state: &WebState,
    cache: &DashboardCache<T>,
    section: &'static str,
    loader: fn(&Dashboard) -> LlmusageResult<T>,
) -> LlmusageResult<T> {
    if let Some(payload) = cache.get_fresh() {
        return Ok(payload);
    }
    let _compute = cache.compute.lock().await;
    loop {
        if let Some(payload) = cache.get_fresh() {
            return Ok(payload);
        }
        let generation = cache.generation();
        let payload = load_via_dashboard(state.clone(), section, loader).await?;
        if cache.store_if_generation(payload.clone(), generation) {
            return Ok(payload);
        }
        // A sync job reached a terminal state while the cold read was in
        // flight. Recompute under the same single-flight lock instead of
        // publishing or returning the pre-sync payload.
    }
}

async fn load_via_dashboard_with_timeout<T, F>(
    state: WebState,
    section: &'static str,
    timeout: Duration,
    f: F,
) -> LlmusageResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Dashboard) -> LlmusageResult<T> + Send + 'static,
{
    let started = Instant::now();
    let permit = match tokio::time::timeout(
        timeout,
        state.dashboard_query_semaphore.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) => {
            return Err(LlmusageError::ConfigInvalid {
                detail: "dashboard query semaphore is closed".to_string(),
            });
        }
        Err(_) => {
            debug!(
                event_code = "web.mod.08",
                section,
                semaphore_wait_ms = started.elapsed().as_millis(),
                query_ms = 0_u128,
                cancelled = true,
                "Dashboard query timed out waiting for a permit"
            );
            return Err(dashboard_timeout_error(timeout));
        }
    };
    let semaphore_wait = started.elapsed();
    let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
        return Err(dashboard_timeout_error(timeout));
    };
    if remaining.is_zero() {
        return Err(dashboard_timeout_error(timeout));
    }

    let query_id = state.dashboard_query_supervisor.next_query_id();
    let work_guard = state.dashboard_query_supervisor.begin_work();
    let supervisor = Arc::clone(&state.dashboard_query_supervisor);
    let store = state.store.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let blocking_cancelled = Arc::clone(&cancelled);
    let (interrupt_tx, interrupt_rx) = oneshot::channel();
    let query_started = Instant::now();
    let mut task = tokio::task::spawn_blocking(move || {
        let _work_guard = work_guard;
        let _permit = permit;
        let dashboard = Dashboard::open_with_busy_timeout(&store, WEB_READ_BUSY_TIMEOUT)?
            .with_statistics_window(state.statistics_window);
        let interrupt = dashboard.interrupt_handle();
        if blocking_cancelled.load(Ordering::SeqCst) {
            interrupt.interrupt();
            return Err(dashboard_cancelled_error());
        }
        if interrupt_tx.send(interrupt).is_err() {
            return Err(dashboard_cancelled_error());
        }
        if blocking_cancelled.load(Ordering::SeqCst) {
            return Err(dashboard_cancelled_error());
        }
        f(&dashboard)
    });
    let mut guard = DashboardQueryGuard::new(cancelled);
    let interrupt = match tokio::time::timeout(remaining, interrupt_rx).await {
        Ok(Ok(interrupt)) => interrupt,
        Ok(Err(_)) => {
            guard.disarm();
            return dashboard_join_result(task.await);
        }
        Err(_) => {
            guard.interrupt();
            supervisor.supervise(task, query_id, section);
            guard.disarm();
            debug!(
                event_code = "web.mod.09",
                query_id,
                section,
                semaphore_wait_ms = semaphore_wait.as_millis(),
                query_ms = query_started.elapsed().as_millis(),
                cancelled = true,
                "Dashboard query timed out before SQLite became interruptible"
            );
            return Err(dashboard_timeout_error(timeout));
        }
    };
    guard.attach(interrupt);

    let Some(query_remaining) = timeout.checked_sub(started.elapsed()) else {
        guard.interrupt();
        supervisor.supervise(task, query_id, section);
        guard.disarm();
        debug!(
            event_code = "web.mod.10",
            query_id,
            section,
            semaphore_wait_ms = semaphore_wait.as_millis(),
            query_ms = query_started.elapsed().as_millis(),
            cancelled = true,
            "Dashboard query timed out before awaiting blocking work"
        );
        return Err(dashboard_timeout_error(timeout));
    };
    let joined = match tokio::time::timeout(query_remaining, &mut task).await {
        Ok(joined) => joined,
        Err(_) => {
            guard.interrupt();
            supervisor.supervise(task, query_id, section);
            guard.disarm();
            debug!(
                event_code = "web.mod.11",
                query_id,
                section,
                semaphore_wait_ms = semaphore_wait.as_millis(),
                query_ms = query_started.elapsed().as_millis(),
                cancelled = true,
                "Dashboard query timed out"
            );
            return Err(dashboard_timeout_error(timeout));
        }
    };
    guard.disarm();
    let result = dashboard_join_result(joined);
    debug!(
        event_code = "web.mod.12",
        query_id,
        section,
        semaphore_wait_ms = semaphore_wait.as_millis(),
        query_ms = query_started.elapsed().as_millis(),
        cancelled = result
            .as_ref()
            .is_err_and(|error| matches!(error, LlmusageError::Cancelled { .. })),
        "Dashboard query completed"
    );
    result
}

fn dashboard_join_result<T>(
    joined: std::result::Result<LlmusageResult<T>, tokio::task::JoinError>,
) -> LlmusageResult<T> {
    joined.map_err(|err| LlmusageError::ConfigInvalid {
        detail: format!("blocking dashboard task failed: {err}"),
    })?
}

async fn load_behavior_api<T, F, D>(
    state: WebState,
    section: &'static str,
    f: F,
    degraded: D,
) -> LlmusageResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Dashboard) -> LlmusageResult<T> + Send + 'static,
    D: FnOnce(String) -> T,
{
    match load_via_dashboard_with_timeout(state, section, WEB_BEHAVIOR_API_TIMEOUT, f).await {
        Ok(value) => Ok(value),
        Err(err) => Ok(degraded(err.to_string())),
    }
}

fn dashboard_timeout_error(duration: Duration) -> LlmusageError {
    LlmusageError::ConfigInvalid {
        detail: dashboard_timeout_message(duration),
    }
}

fn dashboard_cancelled_error() -> LlmusageError {
    LlmusageError::Cancelled {
        operation: "dashboard query",
    }
}

fn dashboard_timeout_message(duration: Duration) -> String {
    format!(
        "dashboard query exceeded {} ms timeout",
        duration.as_millis()
    )
}

async fn load_dashboard_snapshot_resilient(
    state: WebState,
    filter: QueryFilter,
    scope: DashboardScope,
    window: String,
) -> LlmusageResult<serde_json::Value> {
    if matches!(
        scope,
        DashboardScope::Statistics | DashboardScope::Usage | DashboardScope::Interactive
    ) {
        let bounds = json!({
            "since": filter.since,
            "until": filter.until,
            "rolling": state.statistics_window.rolling_bounds(),
            "as_of": state.statistics_window.as_of(),
        });
        let mut payload = if scope == DashboardScope::Statistics {
            let summary = load_via_dashboard(state, "statistics-summary", move |d| {
                d.statistics_summary(&filter)
            })
            .await?;
            json!({"statistics":summary})
        } else if scope == DashboardScope::Usage {
            json!(
                load_via_dashboard(state, "dashboard:usage", move |dashboard| {
                    dashboard.usage_snapshot(&filter, &window)
                })
                .await?
            )
        } else {
            let diagnostics = load_diagnostics_cached(&state).await?;
            let sources = load_cached(
                &state,
                &state.source_cache,
                "source-summary",
                source_summary::load,
            )
            .await?;
            let interactive =
                load_via_dashboard(state, "dashboard:interactive", move |dashboard| {
                    dashboard.interactive_snapshot_with_diagnostics(&filter, &window, &diagnostics)
                })
                .await?;
            let mut payload = json!(interactive);
            payload["source_summary"] = json!(sources);
            payload
        };
        payload["resolved_range"] = bounds;
        return Ok(payload);
    }

    let diagnostics = load_diagnostics_cached(&state).await?;
    let core = load_via_dashboard(state.clone(), "dashboard:core", {
        let filter = filter.clone();
        move |dashboard| dashboard.core_snapshot_with_diagnostics(&filter, &diagnostics)
    })
    .await?;

    if scope == DashboardScope::Core {
        return Ok(dashboard_core_json(core));
    }

    let activity_filter = filter.clone();
    let activity = load_behavior_api(
        state.clone(),
        "dashboard:activity",
        move |dashboard| dashboard.activity_breakdown(&activity_filter),
        degraded_activity,
    );
    let tools_filter = filter.clone();
    let tools = load_behavior_api(
        state.clone(),
        "dashboard:tools",
        move |dashboard| dashboard.tool_breakdown(&tools_filter),
        degraded_tools,
    );
    let optimize_filter = filter.clone();
    let optimize = load_behavior_api(
        state.clone(),
        "dashboard:optimize",
        move |dashboard| dashboard.optimize(&optimize_filter),
        degraded_optimize,
    );
    let explorer_filter = filter.clone();
    let explorer = load_via_dashboard(state.clone(), "dashboard:explorer", move |dashboard| {
        dashboard.explorer(&ExplorerQuery {
            filter: explorer_filter,
            ..Default::default()
        })
    });
    let compare = load_behavior_api(
        state,
        "dashboard:compare",
        move |dashboard| dashboard.model_compare(&filter, None, None),
        degraded_compare,
    );
    let (activity, tools, optimize, explorer, compare) =
        tokio::join!(activity, tools, optimize, explorer, compare);
    let activity = activity?;
    let tools = tools?;
    let optimize = optimize?;
    let explorer = explorer?;
    let compare = compare?;

    let mut payload = dashboard_core_json(core);
    if let Some(object) = payload.as_object_mut() {
        object.insert("activity".to_string(), json!(activity));
        object.insert("tools".to_string(), json!(tools));
        object.insert("optimize".to_string(), json!(optimize));
        object.insert("explorer".to_string(), json!(explorer));
        object.insert("compare".to_string(), json!(compare));
    }
    Ok(payload)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DashboardScope {
    Statistics,
    Full,
    Core,
    Interactive,
    Usage,
}

fn dashboard_scope_from_params(params: &HashMap<String, String>) -> DashboardScope {
    match params.get("scope").map(String::as_str) {
        Some("statistics") => DashboardScope::Statistics,
        Some("usage") => DashboardScope::Usage,
        Some("core") => DashboardScope::Core,
        Some("interactive") => DashboardScope::Interactive,
        _ => DashboardScope::Full,
    }
}

fn dashboard_window_from_params(params: &HashMap<String, String>) -> &'static str {
    match params
        .get("window")
        .or_else(|| params.get("range"))
        .map(String::as_str)
    {
        Some("week" | "7d") => "week",
        Some("month" | "30d") => "month",
        Some("all") => "all",
        _ => "day",
    }
}

fn dashboard_core_json(core: crate::query::DashboardCoreSnapshot) -> serde_json::Value {
    json!({
        "overview": core.overview,
        "sync_command_center": core.sync_command_center,
        "day_trends": core.day_trends,
        "week_trends": core.week_trends,
        "month_trends": core.month_trends,
        "all_trends": core.all_trends,
        "models": core.models,
        "sources": core.sources,
        "hosts": core.hosts,
        "projects": core.projects,
        "costs": core.costs,
        "health": core.health,
        "diagnostics": core.diagnostics,
    })
}

fn degraded_support(reason: String) -> BehaviorSupport {
    BehaviorSupport {
        supported: false,
        level: "degraded".to_string(),
        reason: Some(reason),
    }
}

fn supported_section() -> BehaviorSupport {
    BehaviorSupport {
        supported: true,
        level: "supported".to_string(),
        reason: None,
    }
}

fn degraded_activity(reason: String) -> ActivityPayload {
    ActivityPayload {
        support: degraded_support(reason),
        breakdown: Vec::new(),
    }
}

fn degraded_tools(reason: String) -> ToolsPayload {
    ToolsPayload {
        support: degraded_support(reason),
        breakdown: Vec::new(),
    }
}

fn degraded_optimize(reason: String) -> OptimizePayload {
    OptimizePayload {
        support: degraded_support(reason),
        score: 100,
        grade: "A".to_string(),
        estimated_savings_tokens: 0,
        estimated_savings_usd: 0.0,
        findings: Vec::new(),
    }
}

fn degraded_compare(reason: String) -> ModelComparePayload {
    ModelComparePayload {
        support: degraded_support(reason.clone()),
        candidates: Vec::new(),
        model_a: None,
        model_b: None,
        metrics: Vec::new(),
        category_head_to_head: Vec::new(),
        working_style: Vec::new(),
        warning: Some(reason),
    }
}

fn dashboard_filter_from_params(params: &HashMap<String, String>) -> QueryFilter {
    let mut filter = dashboard_filter_from_params_without_window(params);

    let range = params
        .get("range")
        .or_else(|| params.get("window"))
        .map(String::as_str);
    let now = params
        .get("as_of")
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(chrono::Utc::now);
    if let Some(range) = range {
        filter.apply_statistics_range(
            range,
            now,
            params.contains_key("range") && params.contains_key("as_of"),
        );
    }

    filter
}

fn public_dashboard_filter_from_params(params: &HashMap<String, String>) -> QueryFilter {
    let mut filter = dashboard_filter_from_params(params);
    filter.project_hash = None;
    filter.host_id = None;
    filter
}

fn dashboard_filter_from_params_without_window(params: &HashMap<String, String>) -> QueryFilter {
    QueryFilter {
        source: params
            .get("source")
            .and_then(|raw| SourceKind::parse_id(raw.trim())),
        model: query_string(params, "model"),
        since: query_date(params, "since"),
        until: query_date(params, "until"),
        project_hash: query_string(params, "project_hash")
            .or_else(|| query_string(params, "project")),
        host_id: query_string(params, "host").or_else(|| query_string(params, "host_id")),
        timezone: query_timezone(params.get("timezone").or_else(|| params.get("tz"))),
    }
}

fn explorer_query_from_params(
    params: &HashMap<String, String>,
) -> std::result::Result<ExplorerQuery, String> {
    let filter = dashboard_filter_from_params(params);
    let granularity = match params.get("granularity").map(String::as_str) {
        Some(raw) => ExplorerGranularity::parse(raw)
            .ok_or_else(|| format!("unsupported granularity: {raw}"))?,
        None => ExplorerGranularity::Day,
    };
    let metric = match params.get("metric").map(String::as_str) {
        Some(raw) => {
            ExplorerMetric::parse(raw).ok_or_else(|| format!("unsupported metric: {raw}"))?
        }
        None => ExplorerMetric::AttributedCostUsd,
    };
    let group_by = match params.get("group_by").map(String::as_str) {
        Some(raw) => {
            ExplorerDimension::parse(raw).ok_or_else(|| format!("unsupported group_by: {raw}"))?
        }
        None => ExplorerDimension::Source,
    };
    let token_type = match params.get("token_type").map(String::as_str) {
        Some(raw) => Some(
            ExplorerTokenType::parse(raw)
                .ok_or_else(|| format!("unsupported token_type: {raw}"))?,
        ),
        None => None,
    };
    let limit = params
        .get("limit")
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .unwrap_or(8);

    Ok(ExplorerQuery {
        filter,
        granularity,
        metric,
        group_by,
        filters: ExplorerFilters {
            session_id: query_string(params, "session_id")
                .or_else(|| query_string(params, "session")),
            tool_name: query_string(params, "tool_name").or_else(|| query_string(params, "tool")),
            tool_kind: query_string(params, "tool_kind"),
            is_tool: params.get("is_tool").map(|raw| parse_bool_query(Some(raw))),
            token_type,
        },
        limit,
        include_other: !params.contains_key("include_other")
            || parse_bool_query(params.get("include_other")),
    })
}

fn query_string(params: &HashMap<String, String>, key: &str) -> Option<String> {
    params
        .get(key)
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty() && !raw.eq_ignore_ascii_case("all"))
}

fn query_date(params: &HashMap<String, String>, key: &str) -> Option<NaiveDate> {
    params
        .get(key)
        .and_then(|raw| NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok())
}

/// Parses an HTTP dashboard timezone while preserving the legacy fallback.
///
/// Unknown names remain `Local` rather than making previously accepted query
/// strings fail. Fixed offsets are checked before IANA names so their existing
/// parsing behavior remains unchanged.
fn query_timezone(value: Option<&String>) -> crate::query::ReportTimezone {
    let Some(raw) = value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return crate::query::ReportTimezone::Local;
    };
    if raw.eq_ignore_ascii_case("utc") || raw == "Z" {
        return crate::query::ReportTimezone::Utc;
    }
    if raw.eq_ignore_ascii_case("local") {
        return crate::query::ReportTimezone::Local;
    }
    if let Some(offset) = parse_fixed_offset(raw) {
        return crate::query::ReportTimezone::Fixed(offset);
    }
    raw.parse::<Tz>()
        .map(crate::query::ReportTimezone::Iana)
        .unwrap_or(crate::query::ReportTimezone::Local)
}

fn parse_fixed_offset(raw: &str) -> Option<FixedOffset> {
    let normalized = raw
        .strip_prefix("UTC")
        .or_else(|| raw.strip_prefix("utc"))
        .unwrap_or(raw);
    let sign = normalized.chars().next()?;
    if !matches!(sign, '+' | '-') {
        return None;
    }
    let rest = &normalized[sign.len_utf8()..];
    let (hours, minutes) = if let Some((hours, minutes)) = rest.split_once(':') {
        (hours.parse::<i32>().ok()?, minutes.parse::<i32>().ok()?)
    } else if rest.len() == 4 {
        (
            rest[..2].parse::<i32>().ok()?,
            rest[2..].parse::<i32>().ok()?,
        )
    } else {
        (rest.parse::<i32>().ok()?, 0)
    };
    if hours > 23 || minutes > 59 {
        return None;
    }
    let seconds = hours * 3600 + minutes * 60;
    if sign == '-' {
        FixedOffset::west_opt(seconds)
    } else {
        FixedOffset::east_opt(seconds)
    }
}

async fn api_json_async<T, Fut>(endpoint: &'static str, result: Fut) -> Response
where
    T: Serialize,
    Fut: Future<Output = LlmusageResult<T>>,
{
    api_json(endpoint, result.await)
}

fn api_json<T>(endpoint: &'static str, result: LlmusageResult<T>) -> Response
where
    T: Serialize,
{
    match result {
        Ok(value) => {
            let started = Instant::now();
            match serde_json::to_vec(&value) {
                Ok(body) => {
                    debug!(
                        event_code = "web.mod.13",
                        endpoint,
                        serialization_ms = started.elapsed().as_millis(),
                        payload_bytes = body.len(),
                        "Web API response serialized"
                    );
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json")],
                        body,
                    )
                        .into_response()
                }
                Err(err) => {
                    error!(event_code = "web.mod.14", endpoint, error = %err, "Web API response serialization failed");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
        Err(err) => {
            error!(event_code = "web.mod.15", endpoint, error = %err, "Web API handler failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "error": {
                        "code": "internal_error",
                        "message": "读取本地数据失败",
                        "endpoint": endpoint,
                    }
                })),
            )
                .into_response()
        }
    }
}

fn parse_bool_query(value: Option<&String>) -> bool {
    value
        .map(|raw| raw.trim().to_ascii_lowercase())
        .is_some_and(|raw| matches!(raw.as_str(), "1" | "true" | "yes" | "on"))
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        fs,
        io::{Read, Write},
        net::{IpAddr, Ipv4Addr, SocketAddr},
        path::Path as FsPath,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };

    use anyhow::Context;
    use axum::{
        body::to_bytes,
        http::{HeaderMap, HeaderValue, StatusCode, header},
    };
    use chrono::{Duration as ChronoDuration, FixedOffset, SecondsFormat, Utc};
    use serde_json::json;
    use tempfile::TempDir;

    use crate::{
        AppPaths, LlmusageError,
        app::AppContext,
        models::SourceKind,
        parsers::SyncEvent,
        query::{diagnostics_stat_calls, reset_diagnostics_stat_counter},
        store::Store,
        sync::{JobRegistry, JobStatus, SyncExecutor, SyncOptions, SyncRunOptions, SyncSummary},
        testing::{Fixture, SeedEvent},
    };
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::{
        DashboardCache, LOOPBACK_ONLY_READ_ROUTE_INVENTORY, PUBLIC_READ_ROUTE_INVENTORY,
        WEB_API_TIMEOUT, WEB_BEHAVIOR_API_TIMEOUT, WEB_READ_BUSY_TIMEOUT, WebState, WriteExposure,
        api_json, api_sessions, asset_manifest, bind_server, live_index_html, load_behavior_api,
        load_diagnostics_cached, load_via_dashboard, load_via_dashboard_with_timeout,
        public_dashboard_filter_from_params, query_timezone, serve, serve_on, server_task_result,
        snapshot_index_html,
    };

    #[test]
    fn range_preset_uses_the_reports_local_date() {
        let now = "2026-11-01T00:30:00Z".parse().unwrap();
        for (timezone, start, end) in [
            (chrono_tz::America::New_York, "2026-10-30", "2026-10-31"),
            (chrono_tz::Asia::Tokyo, "2026-10-31", "2026-11-01"),
        ] {
            let mut filter = crate::query::QueryFilter {
                timezone: crate::query::ReportTimezone::Iana(timezone),
                ..Default::default()
            };
            filter.apply_statistics_range("1d", now, false);
            assert_eq!(filter.since, Some(start.parse().unwrap()));
            assert_eq!(filter.until, Some(end.parse().unwrap()));
        }
    }

    #[tokio::test]
    async fn interactive_history_and_successful_sync_survive_empty_range_and_later_failure()
    -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_event(SeedEvent {
            event_key: "zero-history",
            source: "pi",
            event_at: "2026-03-08T05:00:00.329Z",
            total_tokens: 0,
            ..Default::default()
        })?;
        let conn = fixture.store().open_connection()?;
        conn.execute_batch(
            "UPDATE usage_event SET host_id='remote-only' WHERE source='pi';
            INSERT INTO run_log(command,status,started_at,finished_at) VALUES
            ('sync --rebuild','success','2026-03-01T05:00:00Z','2026-03-01T05:00:01Z'),
            ('sync','failed','2026-03-02T05:00:00Z','2026-03-02T05:01:00Z');",
        )?;
        let state = WebState::new(fixture.store().clone());
        let payload = super::load_dashboard_snapshot_resilient(
            state.clone(),
            crate::query::QueryFilter {
                since: Some("2026-11-01".parse()?),
                ..Default::default()
            },
            super::DashboardScope::Interactive,
            "day".into(),
        )
        .await?;
        assert_eq!(payload["sources"], json!([]));
        assert_eq!(payload["resolved_range"]["since"], "2026-11-01");
        let source = payload["source_summary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["source"] == "pi")
            .unwrap();
        assert_eq!(source["last_event_at"], "2026-03-08T05:00:00.329Z");
        assert_eq!(payload["overview"]["last_sync_at"], "2026-03-01T05:00:01Z");
        let full_home = crate::query::Dashboard::open(fixture.store())?
            .home_overview(&crate::query::QueryFilter::default())?;
        assert_eq!(full_home.last_updated, "2026-03-01T05:00:01Z");
        assert!(full_home.bootstrap.is_warm);
        fixture.seed_event(SeedEvent {
            event_key: "new-import",
            source: "pi",
            event_at: "2026-11-02T06:00:00Z",
            ..Default::default()
        })?;
        let next_range = super::load_dashboard_snapshot_resilient(
            state,
            crate::query::QueryFilter::default(),
            super::DashboardScope::Interactive,
            "all".into(),
        )
        .await?;
        assert_eq!(next_range["source_summary"], payload["source_summary"]);
        Ok(())
    }

    fn make_store() -> anyhow::Result<(TempDir, Store)> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join(".llmusage"))?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        Ok((temp, store))
    }

    #[tokio::test]
    async fn recent_sessions_http_rejects_stale_and_foreign_cursors() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let writer = store.open_connection()?;
        writer.execute_batch("INSERT INTO usage_event(event_key,source,model,event_at,hour_start,
            input_tokens,cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,session_id,created_at) VALUES
            ('b','codex','A','2026-10-01T00:00:00Z','',0,0,0,0,0,1,'b',''),
            ('a','codex','A','2026-10-01T00:00:00+00:00','',0,0,0,0,0,1,'a',''),
            ('c','codex','A','2026-10-01T00:00:00.000000001Z','',0,0,0,0,0,1,'c','');")?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let path = "/api/statistics/recent-sessions?page_size=1&model=A";
        let (status, raw) = route_text(server.addr(), "GET", path).await?;
        assert_eq!(status, StatusCode::OK);
        let page: serde_json::Value = serde_json::from_str(&raw)?;
        assert_eq!(page["rows"][0]["session_id"], "codex:c");
        let cursor = page["next_cursor"]
            .as_str()
            .context("missing next cursor")?;
        let next = format!("{path}&cursor={cursor}");
        let (_, page) = route_json(server.addr(), "GET", &next, None).await?;
        assert_eq!(page["rows"][0]["session_id"], "codex:a");
        let validate = format!("{next}&validate_cursor=true");
        let (status, body) = route_text(server.addr(), "GET", &validate).await?;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "null"));
        for invalid in [
            format!("{path}&validate_cursor=true"),
            format!("{path}&validate_cursor=true&cursor=bad"),
            format!("{next}&validate_cursor=typo"),
        ] {
            let (status, _) = route_text(server.addr(), "GET", &invalid).await?;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        let (status, _) = route_text(
            server.addr(),
            "GET",
            &validate.replace("model=A", "model=B"),
        )
        .await?;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) =
            route_text(server.addr(), "GET", &next.replace("model=A", "model=B")).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        writer.execute_batch(
            "BEGIN;
             UPDATE usage_event SET session_label='Temporary' WHERE event_key='b';
             ROLLBACK;
             UPDATE usage_event SET session_label=session_label, total_tokens=total_tokens WHERE event_key='b';",
        )?;
        let (status, page) = route_json(server.addr(), "GET", &next, None).await?;
        assert_eq!(
            status,
            StatusCode::OK,
            "unchanged event values keep the cursor"
        );
        assert_eq!(page["rows"][0]["session_id"], "codex:a");
        let (status, body) = route_text(server.addr(), "GET", &validate).await?;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "null"));
        writer.execute(
            "UPDATE usage_event SET session_label='Renamed' WHERE event_key='b'",
            [],
        )?;
        let (status, payload) = route_json(server.addr(), "GET", &next, None).await?;
        assert_eq!(
            (status, payload["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("stale_cursor"))
        );
        let (status, payload) = route_json(server.addr(), "GET", &validate, None).await?;
        assert_eq!(
            (status, payload["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("stale_cursor"))
        );
        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn duration_response_preserves_priced_and_machine_projections() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        store.open_connection()?.execute_batch(
            "INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,
             input_tokens,cache_creation_tokens,cache_read_tokens,output_tokens,
             reasoning_output_tokens,total_tokens,created_at,pricing_status,cost_with_cache_usd)
             VALUES ('a','codex','m','same','2026-11-01T05:00:00Z','',0,0,0,2,1,2,'','source_reported',0.25),
                    ('b','codex','m','same','2026-11-01T05:25:00Z','',0,0,0,2,1,2,'','unpriced',5)",
        )?;
        for pricing in [true, false] {
            let response = api_sessions(super::StatisticsRequest {
                state: WebState::new(store.clone()),
                params: HashMap::from([
                    ("sort".into(), "duration".into()),
                    ("limit".into(), "10".into()),
                    ("include_pricing".into(), pricing.to_string()),
                ]),
            })
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 4096).await?;
            let payload: serde_json::Value = serde_json::from_slice(&body)?;
            let row = &payload["rows"][0];
            assert_eq!(row["session_id"], "codex:same");
            assert_eq!(row["active_minutes"], 25);
            assert_eq!(row["total_tokens"], 4);
            if pricing {
                assert_eq!(row["output_tokens"], 4);
                assert_eq!(row["cost_usd"], 0.25);
                assert_eq!(row["priced_records"], 1);
            } else {
                assert_eq!(row["output_tokens"], 6);
                assert_eq!(row["cost_usd"], 5.25);
                assert!(row.get("priced_records").is_none());
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn sessions_response_exposes_server_query_timing() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let response = api_sessions(super::StatisticsRequest {
            state: WebState::new(store),
            params: HashMap::new(),
        })
        .await;

        assert_eq!(response.status(), StatusCode::OK);
        let timing = response
            .headers()
            .get("server-timing")
            .and_then(|value| value.to_str().ok())
            .context("/api/sessions must expose Server-Timing")?;
        let query_ms = timing
            .strip_prefix("sessions-query;dur=")
            .context("unexpected Server-Timing metric")?
            .parse::<f64>()?;
        assert!(query_ms.is_finite() && query_ms >= 0.0);
        Ok(())
    }

    #[test]
    fn query_timezone_accepts_iana_and_preserves_legacy_fallbacks() {
        use crate::query::ReportTimezone;

        assert_eq!(
            query_timezone(Some(&"Asia/Shanghai".to_string())),
            ReportTimezone::Iana(chrono_tz::Asia::Shanghai)
        );
        assert_eq!(
            query_timezone(Some(&"America/New_York".to_string())),
            ReportTimezone::Iana(chrono_tz::America::New_York)
        );
        assert_eq!(
            query_timezone(Some(&"UTC+8".to_string())),
            ReportTimezone::Fixed(FixedOffset::east_opt(8 * 3_600).unwrap())
        );
        assert_eq!(
            query_timezone(Some(&"utc".to_string())),
            ReportTimezone::Utc
        );
        assert_eq!(query_timezone(Some(&"Z".to_string())), ReportTimezone::Utc);
        assert_eq!(
            query_timezone(Some(&"local".to_string())),
            ReportTimezone::Local
        );
        assert_eq!(
            query_timezone(Some(&"Not/AZone".to_string())),
            ReportTimezone::Local
        );
        assert_eq!(query_timezone(None), ReportTimezone::Local);
    }

    struct ImmediateExecutor;

    impl SyncExecutor for ImmediateExecutor {
        fn run_once<'a>(
            &'a self,
            _app: &'a AppContext,
            _store: &'a Store,
            _lock_wait_ms: u64,
            _options: &'a SyncRunOptions,
            _sender: Option<&'a mut mpsc::Sender<SyncEvent>>,
            _cancel: &'a CancellationToken,
        ) -> crate::sync::executor::BoxFuture<'a, anyhow::Result<SyncSummary>> {
            Box::pin(async {
                Ok(SyncSummary {
                    sources: Vec::new(),
                    total_seen: 0,
                    total_inserted: 0,
                    stored_events: 0,
                })
            })
        }
    }

    fn test_job_registry() -> JobRegistry {
        JobRegistry::new(Arc::new(ImmediateExecutor))
    }

    #[tokio::test]
    async fn public_listener_binds_all_ipv4_interfaces_and_serves_root() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve_on(store, Some(0), IpAddr::V4(Ipv4Addr::UNSPECIFIED)).await?;
        assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::UNSPECIFIED));

        let loopback = SocketAddr::from(([127, 0, 0, 1], addr.port()));
        let (status, _body) = route_text(loopback, "GET", "/").await?;
        assert_eq!(status, StatusCode::OK);
        Ok(())
    }

    #[tokio::test]
    async fn explicit_occupied_port_returns_structured_bind_error() -> anyhow::Result<()> {
        let occupied = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = occupied.local_addr()?;
        let (_temp, store) = make_store()?;

        let err = bind_server(
            store,
            Some(addr.port()),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await
        .err()
        .expect("occupied port must fail");
        let message = format!("{err:#}");
        assert!(message.contains("Unable to bind"));
        assert!(message.contains(&addr.to_string()));
        Ok(())
    }

    #[tokio::test]
    async fn owned_server_remains_available_until_bounded_shutdown() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();
        let (status, _body) = route_text(addr, "GET", "/").await?;
        assert_eq!(status, StatusCode::OK);
        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn loopback_and_public_html_assets_set_isolation_headers() -> anyhow::Result<()> {
        for (exposure, bind_ip) in [
            (WriteExposure::LocalOnly, IpAddr::V4(Ipv4Addr::LOCALHOST)),
            (
                WriteExposure::PublicReadOnly,
                IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            ),
        ] {
            let (_temp, store) = make_store()?;
            let server = bind_server(store, Some(0), bind_ip, exposure).await?;
            let addr = SocketAddr::from(([127, 0, 0, 1], server.addr().port()));
            for path in ["/", "/assets/app.js"] {
                let (status, head, _) = route_bytes(addr, path, &[]).await?;
                assert_eq!(status, StatusCode::OK, "{exposure:?} {path}");
                assert_eq!(
                    response_header(&head, "x-content-type-options"),
                    Some("nosniff"),
                    "{exposure:?} {path} headers:\n{head}"
                );
                assert_eq!(
                    response_header(&head, "x-frame-options"),
                    Some("DENY"),
                    "{exposure:?} {path} headers:\n{head}"
                );
            }
            server.shutdown().await?;
        }
        Ok(())
    }

    // ── SEC-001/003/004 regression ────────────────────────────────────────────

    /// PublicReadOnly 模式下 mutation 路由完全不挂载；
    /// 使用真实 TCP socket，验证 Host-header 绕过无效。
    #[tokio::test]
    async fn public_write_routes_rejected_in_public_read_only_mode() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::PublicReadOnly,
        )
        .await?;
        let addr = server.addr();

        // Use route_text for status-only checks: axum's default 404 has an empty body.
        let check_mutation_absent = |method: &'static str,
                                     path: &'static str|
         -> tokio::task::JoinHandle<anyhow::Result<()>> {
            tokio::spawn(async move {
                let (status, _body) = route_text(addr, method, path).await?;
                assert!(
                    status == StatusCode::NOT_FOUND || status == StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path} must be 404/405 in PublicReadOnly mode, got {status}"
                );
                Ok(())
            })
        };

        // All three mutation routes must be absent — including with a spoofed Host header.
        check_mutation_absent("POST", "/api/jobs").await??;
        check_mutation_absent("POST", "/api/jobs/x/cancel").await??;
        check_mutation_absent("POST", "/api/diagnostics/forget").await??;

        // Read routes must still work
        let (health_status, _) = route_json(addr, "GET", "/api/health", None).await?;
        assert_eq!(
            health_status,
            StatusCode::OK,
            "GET /api/health must still work in PublicReadOnly mode"
        );

        server.shutdown().await?;
        Ok(())
    }

    #[test]
    fn public_read_route_inventory_is_an_explicit_minimal_allowlist() {
        assert_eq!(
            PUBLIC_READ_ROUTE_INVENTORY,
            &["/", "/assets/{*path}", "/api/dashboard", "/api/health"]
        );
        assert!(
            LOOPBACK_ONLY_READ_ROUTE_INVENTORY
                .iter()
                .all(|route| !PUBLIC_READ_ROUTE_INVENTORY.contains(route))
        );
    }

    #[test]
    fn public_dashboard_filter_ignores_project_selectors() {
        for project_key in ["project", "project_hash"] {
            let params = std::collections::HashMap::from([
                (project_key.to_string(), "private-project".to_string()),
                ("source".to_string(), "codex".to_string()),
                ("model".to_string(), "gpt-5".to_string()),
            ]);

            let filter = public_dashboard_filter_from_params(&params);

            assert_eq!(filter.project_hash, None);
            assert_eq!(filter.source, Some(SourceKind::Codex));
            assert_eq!(filter.model.as_deref(), Some("gpt-5"));
        }
    }

    #[test]
    fn public_dashboard_filter_ignores_host_selectors() {
        for host_key in ["host", "host_id"] {
            let params = std::collections::HashMap::from([
                (host_key.to_string(), "devbox".to_string()),
                ("source".to_string(), "codex".to_string()),
            ]);

            let filter = public_dashboard_filter_from_params(&params);

            assert_eq!(filter.host_id, None);
            assert_eq!(filter.source, Some(SourceKind::Codex));
        }
    }

    #[tokio::test]
    async fn public_sensitive_read_routes_are_absent_over_real_tcp() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            WriteExposure::PublicReadOnly,
        )
        .await?;
        let addr = SocketAddr::from(([127, 0, 0, 1], server.addr().port()));

        for route in LOOPBACK_ONLY_READ_ROUTE_INVENTORY {
            let path = route.replace("{id}", "public-probe");
            let (status, _body) = route_text(addr, "GET", &path).await?;
            assert!(
                status == StatusCode::NOT_FOUND || status == StatusCode::METHOD_NOT_ALLOWED,
                "GET {path} must be absent from the public router, got {status}"
            );
        }
        let (status, html) = route_text(addr, "GET", "/").await?;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(r#"<body data-mode="public""#));
        let (status, _body) = route_text(addr, "GET", "/api/home_overview?compact=true").await?;
        assert_eq!(status, StatusCode::NOT_FOUND);

        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn public_dashboard_projection_excludes_local_details() -> anyhow::Result<()> {
        let (temp, store) = make_store()?;
        use crate::runtime::policy::{PolicyChange, SharedPolicy, SourceLocation};
        SharedPolicy::load(&store.paths)?.save(&[PolicyChange::Location(
            SourceKind::Codex,
            Some(SourceLocation::Folders(vec![
                temp.path().join("private-policy-location"),
            ])),
        )])?;
        let windows_path = FsPath::new(r"C:\Users\secret\usage.jsonl");
        let unix_path = FsPath::new("/home/secret/usage.jsonl");
        store.integration_state().record_integration_state(
            SourceKind::Codex,
            "probe",
            "error",
            Some(windows_path),
            Some(unix_path),
            Some(&json!({"raw_json": {"path": "/private/raw.jsonl"}})),
        )?;
        let run_id = store.run_log().record_run_start("sync")?;
        store.run_log().finish_run(
            run_id,
            "failed",
            None,
            Some("SELECT * FROM usage_event; /srv/private/usage.db"),
        )?;

        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            WriteExposure::PublicReadOnly,
        )
        .await?;
        let addr = SocketAddr::from(([127, 0, 0, 1], server.addr().port()));
        let (status, payload) = route_json(addr, "GET", "/api/dashboard?scope=core", None).await?;
        assert_eq!(status, StatusCode::OK, "public dashboard failed: {payload}");
        assert_eq!(payload["access"]["mode"], "public_read_only");
        assert_eq!(payload["projects"], json!([]));
        assert!(payload.get("hosts").is_none());
        assert_eq!(payload["diagnostics"], json!({"available": false}));
        assert_eq!(payload["health"], json!({"available": false}));

        let forbidden_keys = [
            "source_summary",
            "local_evidence",
            "archive_root",
            "config_path",
            "backup_path",
            "details_json",
            "cursor_key",
            "integrations",
            "recent_failures",
            "job_id",
            "current_job",
            "last_event",
            "error_key",
            "worker_lock",
            "project_hash",
            "project_label",
            "project_ref",
            "project_path",
            "raw_json",
            "error",
            "summary",
        ];
        assert_json_keys_absent(&payload, &forbidden_keys);

        let serialized = serde_json::to_string(&payload)?;
        let temp_path = temp.path().to_string_lossy().into_owned();
        for forbidden in [
            "private-policy-location",
            "sync-policy.json",
            temp_path.as_str(),
            r"C:\Users\secret\usage.jsonl",
            "/home/secret/usage.jsonl",
            "/private/raw.jsonl",
            "SELECT * FROM usage_event",
            "/srv/private/usage.db",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "public payload leaked forbidden value {forbidden:?}: {serialized}"
            );
        }

        let (health_status, health) = route_json(addr, "GET", "/api/health", None).await?;
        assert_eq!(health_status, StatusCode::OK);
        assert_eq!(
            health,
            json!({"status": "ok", "exposure": "public_read_only"})
        );

        server.shutdown().await?;
        Ok(())
    }

    fn assert_json_keys_absent(value: &serde_json::Value, forbidden_keys: &[&str]) {
        match value {
            serde_json::Value::Object(fields) => {
                for (key, child) in fields {
                    assert!(
                        !forbidden_keys.contains(&key.as_str()),
                        "public payload contains forbidden key {key:?}: {value}"
                    );
                    assert_json_keys_absent(child, forbidden_keys);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    assert_json_keys_absent(child, forbidden_keys);
                }
            }
            _ => {}
        }
    }

    #[tokio::test]
    async fn loopback_sensitive_read_routes_remain_available() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();
        let (status, html) = route_text(addr, "GET", "/").await?;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(r#"<body data-mode="live""#));

        for path in [
            "/api/logs",
            "/api/diagnostics",
            "/api/projects",
            "/api/sessions",
            "/api/hour_of_week?timezone=UTC",
        ] {
            let (status, payload) = route_json(addr, "GET", path, None).await?;
            assert_eq!(status, StatusCode::OK, "GET {path} regressed: {payload}");
        }
        let (status, payload) = route_json(addr, "GET", "/api/jobs/missing-job", None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(payload["error"]["code"], "job_not_found");

        server.shutdown().await?;
        Ok(())
    }

    /// LocalOnly 模式下从 loopback 发起的写请求必须正常工作（不回归）。
    #[tokio::test]
    async fn local_write_routes_accessible_from_loopback() -> anyhow::Result<()> {
        let (temp, store) = make_store()?;
        let home = temp.path().join("home");
        let codex_home = temp.path().join("codex-home");
        std::fs::create_dir_all(&home)?;
        std::fs::create_dir_all(codex_home.join("sessions"))?;
        let _env = EnvGuard::set([
            ("HOME", home.to_string_lossy().to_string()),
            ("USERPROFILE", home.to_string_lossy().to_string()),
            ("CODEX_HOME", codex_home.to_string_lossy().to_string()),
        ]);

        // Use bind_server + explicit shutdown so no background tasks outlive this test.
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        let body = serde_json::to_string(&SyncOptions {
            source: Some("codex".to_string()),
            ..Default::default()
        })?;
        // Loopback POST /api/jobs must succeed
        let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
        assert_eq!(
            status,
            StatusCode::OK,
            "POST /api/jobs from loopback must succeed in LocalOnly mode: {payload}"
        );
        assert!(payload["job_id"].is_string());

        server.shutdown().await?;
        Ok(())
    }

    /// SEC-001 unit: reject_non_local_write rejects non-loopback peers and
    /// passes loopback peers without consulting any headers.
    #[test]
    fn reject_non_local_write_checks_peer_ip_not_headers() {
        use super::reject_non_local_write;

        // Loopback IPv4 → allowed
        assert!(
            reject_non_local_write(SocketAddr::from(([127, 0, 0, 1], 9000))).is_none(),
            "127.0.0.1 must be allowed"
        );
        // Loopback IPv6 → allowed
        assert!(
            reject_non_local_write(SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 9000))).is_none(),
            "::1 must be allowed"
        );
        // External IPv4 → rejected even with a spoofed "Host: localhost" (no headers checked)
        assert!(
            reject_non_local_write(SocketAddr::from(([192, 168, 1, 1], 9000))).is_some(),
            "192.168.1.1 must be rejected"
        );
        // Public internet IP → rejected
        assert!(
            reject_non_local_write(SocketAddr::from(([8, 8, 8, 8], 9000))).is_some(),
            "8.8.8.8 must be rejected"
        );
    }

    fn header_map(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                axum::http::HeaderName::from_bytes(name.as_bytes()).expect("header name"),
                HeaderValue::from_str(value).expect("header value"),
            );
        }
        headers
    }

    fn write_guard_rejected(
        peer: SocketAddr,
        headers: &[(&str, &str)],
        listener_port: u16,
    ) -> bool {
        super::reject_untrusted_write(peer, &header_map(headers), listener_port).is_some()
    }

    /// SEC-001 unit: loopback writes also require Origin/Host allowlist match.
    #[test]
    fn reject_untrusted_write_checks_origin_and_host() {
        let peer = SocketAddr::from(([127, 0, 0, 1], 9000));
        let remote = SocketAddr::from(([192, 168, 1, 1], 9000));
        let port = 37421;

        assert!(
            !write_guard_rejected(peer, &[("Origin", "http://127.0.0.1:37421")], port),
            "same-origin 127.0.0.1 must be allowed"
        );
        assert!(
            !write_guard_rejected(peer, &[("Origin", "http://localhost:37421")], port),
            "same-origin localhost must be allowed"
        );
        assert!(
            !write_guard_rejected(peer, &[("Origin", "http://[::1]:37421")], port),
            "same-origin [::1] must be allowed"
        );
        assert!(
            !write_guard_rejected(peer, &[("Host", "127.0.0.1:37421")], port),
            "loopback Host without Origin must be allowed"
        );
        assert!(
            !write_guard_rejected(peer, &[("Host", "localhost:37421")], port),
            "localhost Host without Origin must be allowed"
        );

        assert!(
            write_guard_rejected(peer, &[("Origin", "https://evil.example")], port),
            "cross-site Origin must be rejected"
        );
        assert!(
            write_guard_rejected(
                peer,
                &[
                    ("Origin", "https://evil.example"),
                    ("Host", "127.0.0.1:37421")
                ],
                port
            ),
            "evil Origin must win over a loopback Host"
        );
        assert!(
            write_guard_rejected(peer, &[("Host", "evil.example")], port),
            "non-loopback Host without Origin must be rejected"
        );
        assert!(
            write_guard_rejected(peer, &[("Host", "127.0.0.1:80")], port),
            "loopback Host with the wrong port must be rejected"
        );
        assert!(
            write_guard_rejected(peer, &[], port),
            "missing Origin and Host must be rejected"
        );
        assert!(
            write_guard_rejected(remote, &[("Origin", "http://127.0.0.1:37421")], port),
            "non-loopback peer must be rejected even with a matching Origin"
        );
        assert!(
            write_guard_rejected(peer, &[("Origin", "http://127.0.0.1:37421")], 0),
            "unset listener port must fail closed"
        );
    }

    #[test]
    fn http_job_start_request_drops_rebuild() {
        let request: super::JobStartRequest =
            serde_json::from_str(r#"{"rebuild":true,"source":"codex"}"#)
                .expect("HTTP job body still deserializes when rebuild is present");
        let options = SyncOptions::from(request);
        assert!(!options.rebuild, "HTTP jobs must not accept rebuild");
        assert_eq!(options.source.as_deref(), Some("codex"));
    }

    #[tokio::test]
    async fn server_task_errors_and_panics_are_observable() {
        let failed = tokio::spawn(async { Err(std::io::Error::other("listener failed")) });
        let err = server_task_result(failed.await).expect_err("task error must propagate");
        assert!(format!("{err:#}").contains("listener failed"));

        let panicked: tokio::task::JoinHandle<std::io::Result<()>> =
            tokio::spawn(async { panic!("server panic") });
        let err = server_task_result(panicked.await).expect_err("panic must propagate");
        assert!(format!("{err:#}").contains("panicked"));
    }

    #[tokio::test]
    async fn shutdown_timeout_aborts_non_cooperative_server_task() {
        let task = tokio::spawn(std::future::pending::<std::io::Result<()>>());
        let server = super::BoundWebServer::from_test_task(task);
        let err = server
            .shutdown_with_timeout(Duration::from_millis(10))
            .await
            .expect_err("non-cooperative task must hit the bounded deadline");
        assert!(format!("{err:#}").contains("did not stop within"));
    }

    async fn route_json(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> anyhow::Result<(StatusCode, serde_json::Value)> {
        route_json_with_headers(addr, method, path, body, &[]).await
    }

    async fn route_json_with_headers(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<String>,
        headers: &[(&str, &str)],
    ) -> anyhow::Result<(StatusCode, serde_json::Value)> {
        let method = method.to_string();
        let path = path.to_string();
        let has_host = headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("host"));
        let host_header = if has_host {
            String::new()
        } else {
            format!("Host: {addr}\r\n")
        };
        let headers = headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect::<String>();
        let raw = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            let body = body.unwrap_or_default();
            let request = format!(
                "{method} {path} HTTP/1.1\r\n\
                 {host_header}\
                 {headers}\
                 Content-Type: application/json\r\n\
                 Accept: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n\
                 {body}",
                body.len()
            );
            stream.write_all(request.as_bytes())?;
            let mut raw = String::new();
            stream.read_to_string(&mut raw)?;
            Ok::<_, anyhow::Error>(raw)
        })
        .await??;

        let (head, body) = raw
            .split_once("\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("invalid HTTP response: {raw:?}"))?;
        let status_code = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|raw| raw.parse::<u16>().ok())
            .ok_or_else(|| anyhow::anyhow!("invalid status line: {head:?}"))?;
        let body = decode_http_body(head, body)?;
        let payload = serde_json::from_str(&body)
            .map_err(|err| anyhow::anyhow!("invalid JSON response body {body:?}: {err}"))?;
        Ok((StatusCode::from_u16(status_code)?, payload))
    }

    async fn route_text(
        addr: SocketAddr,
        method: &str,
        path: &str,
    ) -> anyhow::Result<(StatusCode, String)> {
        let method = method.to_string();
        let path = path.to_string();
        let raw = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            let request = format!(
                "{method} {path} HTTP/1.1\r\n\
                 Host: {addr}\r\n\
                 Accept: */*\r\n\
                 Content-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
            stream.write_all(request.as_bytes())?;
            let mut raw = String::new();
            stream.read_to_string(&mut raw)?;
            Ok::<_, anyhow::Error>(raw)
        })
        .await??;

        let (head, body) = raw
            .split_once("\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("invalid HTTP response: {raw:?}"))?;
        let status_code = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|raw| raw.parse::<u16>().ok())
            .ok_or_else(|| anyhow::anyhow!("invalid status line: {head:?}"))?;
        Ok((
            StatusCode::from_u16(status_code)?,
            decode_http_body(head, body)?,
        ))
    }

    fn decode_http_body(head: &str, body: &str) -> anyhow::Result<String> {
        if !head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            return Ok(body.to_string());
        }
        let mut rest = body;
        let mut decoded = String::new();
        while let Some((size_hex, after_size)) = rest.split_once("\r\n") {
            let size = usize::from_str_radix(size_hex.trim(), 16)?;
            if size == 0 {
                break;
            }
            if after_size.len() < size + 2 {
                return Err(anyhow::anyhow!("truncated chunked response"));
            }
            decoded.push_str(&after_size[..size]);
            rest = &after_size[size + 2..];
        }
        Ok(decoded)
    }

    async fn route_bytes(
        addr: SocketAddr,
        path: &str,
        headers: &[(&str, &str)],
    ) -> anyhow::Result<(StatusCode, String, Vec<u8>)> {
        let path = path.to_string();
        let headers = headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect::<String>();
        let raw = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            let request = format!(
                "GET {path} HTTP/1.1\r\n\
                 Host: {addr}\r\n\
                 {headers}\
                 Connection: close\r\n\r\n"
            );
            stream.write_all(request.as_bytes())?;
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw)?;
            Ok::<_, anyhow::Error>(raw)
        })
        .await??;

        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("invalid HTTP response"))?;
        let head = String::from_utf8(raw[..split].to_vec())?;
        let status_code = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|raw| raw.parse::<u16>().ok())
            .ok_or_else(|| anyhow::anyhow!("invalid status line: {head:?}"))?;
        let body = decode_http_body_bytes(&head, &raw[split + 4..])?;
        Ok((StatusCode::from_u16(status_code)?, head, body))
    }

    fn decode_http_body_bytes(head: &str, body: &[u8]) -> anyhow::Result<Vec<u8>> {
        if !head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            return Ok(body.to_vec());
        }
        let mut rest = body;
        let mut decoded = Vec::new();
        while let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") {
            let size = usize::from_str_radix(std::str::from_utf8(&rest[..line_end])?.trim(), 16)?;
            rest = &rest[line_end + 2..];
            if size == 0 {
                break;
            }
            if rest.len() < size + 2 {
                return Err(anyhow::anyhow!("truncated chunked response"));
            }
            decoded.extend_from_slice(&rest[..size]);
            rest = &rest[size + 2..];
        }
        Ok(decoded)
    }

    fn response_header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    #[test]
    fn live_shell_uses_module_entry() {
        let html = live_index_html();
        let supported_sources = crate::registry::registered_source_descriptors()
            .iter()
            .map(|descriptor| descriptor.stable_id)
            .collect::<Vec<_>>()
            .join(", ");
        assert!(html.contains("data-mode=\"live\""));
        assert!(html.contains("data-app-version=\""));
        assert!(html.contains(&format!("data-supported-sources=\"{supported_sources}\"")));
        assert!(html.contains("type=\"module\""));
        assert!(html.contains("assets/app.js"));
        assert!(html.contains("window.__LLMUSAGE_BOOTSTRAP__"));
        assert!(html.contains("CLAIM_TIMEOUT_MS = 3000"));
        assert!(html.contains("READY_TIMEOUT_MS = 1000"));
        assert!(html.contains("PROBE_TIMEOUT_MS = 1500"));
        assert!(html.contains("window.fetch('/', { cache: 'no-store'"));
        assert!(html.contains("assets/base.css"));
        assert!(html.contains("assets/layout.css"));
        assert!(html.contains("assets/components.css"));
        assert!(html.contains("assets/charts.css"));
        assert!(html.contains("rel=\"icon\""));
        assert!(html.contains("assets/favicon.svg"));
        assert!(html.contains("aria-label=\"llmusage\""));
        assert!(!html.contains("<div class=\"brand-mark\">l</div>"));
        assert!(html.contains("本地用量<span class=\"accent\">概览</span>"));
        assert!(html.contains("id=\"overview\""));
        assert!(html.contains("id=\"trends\""));
        assert!(html.contains("id=\"models\""));
        assert!(html.contains("id=\"sources\""));
        assert!(html.contains("id=\"hosts\""));
        assert!(html.contains("id=\"projects\""));
        assert!(html.contains("id=\"behavior\""));
        assert!(html.contains("id=\"activity-table\""));
        assert!(html.contains("id=\"tools-table\""));
        assert!(html.contains("id=\"optimize-summary\""));
        assert!(html.contains("id=\"optimize-findings\""));
        assert!(html.contains("id=\"compare-panel\""));
        assert!(html.contains("id=\"cost\""));
        assert!(html.contains("id=\"status\""));
        assert!(html.contains("id=\"insights-card\""));
        assert!(html.contains("id=\"filter-rail\""));
        assert!(html.contains("data-filter=\"source\""));
        assert!(html.contains("data-filter=\"model\""));
        assert!(html.contains("data-range-preset=\"1d\""));
        assert!(html.contains("data-range-preset=\"7d\""));
        assert!(html.contains("data-range-preset=\"30d\""));
        for field in ["filter-since", "filter-until"] {
            let id = format!("id=\"{field}\"");
            let input = html
                .split("<input ")
                .skip(1)
                .filter_map(|part| part.split_once('>'))
                .map(|(tag, _)| tag)
                .find(|tag| tag.split_ascii_whitespace().any(|attr| attr == id))
                .expect("date filter input");
            for attr in [
                "data-date-input",
                "type=\"text\"",
                "aria-haspopup=\"dialog\"",
            ] {
                assert!(
                    input.split_ascii_whitespace().any(|value| value == attr),
                    "{field} {attr}"
                );
            }
        }
        assert!(!html.contains("type=\"date\""));
        assert!(html.contains("id=\"auto-refresh\""));
        assert!(html.contains("data-refresh-interval=\"30000\""));
        assert!(html.contains("data-refresh-interval=\"60000\""));
    }

    #[test]
    fn runtime_sections_and_statistics_links_retain_their_destinations() {
        fn asset(path: &str) -> &'static str {
            asset_manifest()
                .iter()
                .find(|asset| asset.path == path)
                .unwrap_or_else(|| panic!("missing dashboard asset: {path}"))
                .body
        }

        for html in [live_index_html(), snapshot_index_html()] {
            let cost = html
                .find("<section id=\"cost\" class=\"block\"")
                .expect("cost section");
            let status = html
                .find("<section id=\"status\" class=\"block\"")
                .expect("independent status section");
            let records = html
                .find("<section id=\"records\"")
                .expect("records section");
            let logs = html.find("<section id=\"logs\"").expect("logs section");
            let (logs_tag, logs_body) = html[logs..].split_once('>').expect("logs opening tag");
            assert!(cost < status, "cost section must precede status");
            assert!(
                status < records && records < logs,
                "status, records chart, logs"
            );
            assert!(logs_tag.contains("class=\"block\""));
            assert!(logs_tag.contains("data-page=\"records\""));
            assert!(
                logs_tag.contains("tabindex=\"-1\""),
                "focusable drill destination"
            );
            assert!(
                html[cost..status].contains("</section>"),
                "status must not be nested inside the cost section"
            );
            assert!(
                !html.contains("cost-status-grid"),
                "cost and status must not share one grid row"
            );
            assert_eq!(
                html.matches("id=\"status\"").count(),
                1,
                "status anchor must be unique"
            );

            let status_block = &html[status..records];
            assert!(status_block.contains("data-i18n=\"shell.status.title\""));
            assert!(status_block.contains("data-i18n=\"shell.status.sub\""));
            assert!(status_block.contains("status-diagnostics-stack"));
            assert!(status_block.contains("id=\"insights-card\""));
            assert!(status_block.contains("id=\"failures-card\""));
            assert!(!html[cost..status].contains("id=\"insights-card\""));
            assert!(html[records..logs].contains("id=\"record-chart\""));
            assert!(
                logs_body
                    .split_once("</section>")
                    .expect("logs section end")
                    .0
                    .contains("id=\"logs-viewer\"")
            );

            for page in [
                "overview", "records", "sessions", "explorer", "behavior", "status",
            ] {
                assert!(html.contains(&format!("href=\"#{page}\" data-target=\"{page}\"")));
            }
        }

        let copy_js = asset("copy.js");
        assert!(copy_js.contains("'shell.status.title': '运行状态'"));
        assert!(copy_js.contains("'shell.status.title': 'Runtime status'"));
        assert!(copy_js.matches("'shell.status.sub':").count() == 2);

        let fetch_js = asset("data/fetch.js");
        assert!(fetch_js.contains("export const LOGS_PAGE_SIZE = 20;"));
        assert!(fetch_js.contains("params.set('page_size', String(LOGS_PAGE_SIZE));"));
        assert!(!fetch_js.contains("'page_size', '50'"));

        let viewer_js = asset("render/logs-viewer.js");
        assert!(viewer_js.contains("isLogsRowActivationKey"));
        assert!(viewer_js.contains("aria-expanded"));
        assert!(viewer_js.contains("aria-controls"));
        assert!(viewer_js.contains("logsGenerationIsCurrent"));
        assert!(viewer_js.contains("next_cursor"));

        let components_css = asset("components.css");
        assert!(components_css.contains(".logs-table-wrap { max-height: min(640px, 70vh);"));
        assert!(components_css.contains(".logs-table thead th { position: sticky;"));
        assert!(components_css.contains(".status-diagnostics-stack"));
        assert!(
            components_css.contains("grid-template-columns: repeat(2, minmax(0, 1fr));"),
            "status diagnostics must keep two balanced columns"
        );
    }

    #[test]
    fn source_badge_catalog_tracks_the_registry_in_live_and_snapshot_shells() {
        fn parse_catalog(html: &str) -> Vec<serde_json::Value> {
            const OPEN: &str = "<script type=\"application/json\" id=\"source-badge-catalog\">";
            let start = html.find(OPEN).expect("source badge catalog") + OPEN.len();
            let end = html[start..]
                .find("</script>")
                .map(|offset| start + offset)
                .expect("source badge catalog close");
            serde_json::from_str(&html[start..end]).expect("valid source badge catalog JSON")
        }

        let descriptors = crate::registry::registered_source_descriptors();
        for html in [live_index_html(), snapshot_index_html()] {
            let catalog = parse_catalog(&html);
            assert_eq!(catalog.len(), descriptors.len());
            for (entry, descriptor) in catalog.iter().zip(descriptors) {
                assert_eq!(entry["id"], descriptor.stable_id);
                assert_eq!(entry["display_name"], descriptor.display_name);
                assert_eq!(
                    entry["logo_url"],
                    format!("assets/agent-logos/{}.svg", descriptor.stable_id)
                );
            }
            assert!(html.contains("data-supported-sources="));
        }

        assert_eq!(
            super::shell::source_logo_url("future_source"),
            "assets/agent-logos/fallback.svg"
        );
        assert_eq!(
            super::shell::source_logo_url("../unsafe"),
            "assets/agent-logos/fallback.svg"
        );
        let escaped = super::shell::escape_json_for_html_script(
            r#"[{"display_name":"</script><script>alert(1)</script>"}]"#,
        );
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(escaped.contains("\\u003c/script\\u003e"));
    }

    #[test]
    fn agent_badges_and_sidebar_headings_keep_the_visual_and_accessibility_contract() {
        let asset = |path| {
            asset_manifest()
                .iter()
                .find(|asset| asset.path == path)
                .unwrap_or_else(|| panic!("missing dashboard asset: {path}"))
                .body
        };
        let hero_js = asset("render/hero.js");
        let source_catalog_js = asset("data/source-catalog.js");
        let components_css = asset("components.css");
        let layout_css = asset("layout.css");
        let copy_js = asset("copy.js");

        assert!(hero_js.contains("class=\"agent-badge-list\" role=\"list\""));
        assert!(hero_js.contains("class=\"agent-badge\" data-source="));
        assert!(hero_js.contains("alt=\"\" aria-hidden=\"true\""));
        assert!(source_catalog_js.contains("FALLBACK_AGENT_LOGO_URL"));
        assert!(!hero_js.contains("role=\"button\""));
        assert!(!hero_js.contains("tabindex="));
        assert!(!hero_js.contains("onclick="));

        assert!(components_css.contains(".nav-label::before"));
        assert!(components_css.contains(".nav-label::after"));
        assert!(components_css.contains(".agent-badge-list"));
        assert!(components_css.contains(".agent-badge[data-source='antigravity']"));
        assert!(components_css.contains(".agent-badge[data-source='antigravity_ide']"));
        assert!(components_css.contains("[data-source='pi'], [data-source='omp']"));
        assert!(components_css.contains("overflow-wrap: anywhere"));
        assert!(layout_css.contains(".hero-meta-sources"));
        assert!(layout_css.contains(".nav-label,"));
        assert!(layout_css.contains("display: none"));

        assert!(copy_js.contains("本机已检测到"));
        assert!(copy_js.contains("Detected locally"));
    }

    #[test]
    fn dashboard_shell_uses_runtime_metadata_and_real_toggle_controls() {
        let html = live_index_html();
        assert!(html.contains(&format!("v{} · local", env!("CARGO_PKG_VERSION"))));
        assert!(html.contains(&format!(
            "llmusage v{} · local build",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(html.contains("data-toggle-panel=\"models\""));
        assert!(html.contains("data-toggle-panel=\"projects\""));
        assert!(html.contains("data-toggle-panel=\"costs\""));
        assert!(html.contains("aria-expanded=\"false\""));
        assert!(!html.contains(&["v0.", "4.2"].concat()));
        assert!(!html.contains(&["2026", ".05", ".06"].concat()));
    }

    #[test]
    fn snapshot_shell_uses_snapshot_mode_marker() {
        let html = snapshot_index_html();
        assert!(html.contains("data-mode=\"snapshot\""));
        assert!(html.contains("离线文件"));
        assert!(html.contains("type=\"module\""));
        assert!(html.contains("assets/app.js"));
        assert!(html.contains("mode === 'snapshot'"));
        assert!(html.contains("renderFailure('snapshot'"));
    }

    #[test]
    fn dashboard_shell_and_assets_wire_sync_command_center() {
        let html = live_index_html();
        assert!(html.contains("id=\"sync-command-center\""));
        assert!(html.contains("data-i18n=\"shell.syncCenter.eyebrow\""));

        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("renderDashboardLoadInstrument, renderSyncCommandCenter"));
        assert!(app_js.contains("from './render/sync-command-center.js';"));
        assert!(app_js.contains("renderSyncCommandCenter(context, state)"));
        assert!(app_js.contains("refreshSyncCommandCenter(state)"));

        let renderer = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/sync-command-center.js")
            .expect("sync command center renderer asset")
            .body;
        assert!(renderer.contains("export function renderSyncCommandCenter"));
        assert!(renderer.contains("activeJobSnapshot?.last_event"));
        assert!(renderer.contains("document.getElementById('btn-sync')?.click()"));
        assert!(renderer.contains("sync-command-center-segmented-bar"));
        assert!(renderer.contains("sync-command-center-details"));
        assert!(renderer.contains("sync-command-center-detail-grid"));
        assert!(renderer.contains("copy.detailsHint"));
        assert!(renderer.contains("sourceSegmentedBar(center)"));
        assert!(renderer.contains("sync-command-center-secondary"));
        assert!(renderer.contains("sync-command-center-status"));
        assert!(renderer.contains("last_run"));
        assert!(renderer.contains("current_job"));
        assert!(renderer.contains("activeJobSnapshot?.status !== 'running'"));
        assert!(renderer.contains("return { kind, source, summary, stats }"));
        assert!(renderer.contains("copy.sourceShareAria"));
        assert!(renderer.contains("statusLabels"));
        assert!(renderer.contains("parseIssueCountSpans(source, copy)"));
        assert!(renderer.contains("malformed_lines"));
        assert!(renderer.contains("accounting_anomaly_lines"));
        for forbidden in [
            "snapshot.error",
            "current.error",
            "last_run.error",
            "source.last_error",
        ] {
            assert!(
                !renderer.contains(forbidden),
                "sync command center renderer must not expose raw error marker: {forbidden}"
            );
        }
        assert!(renderer.contains("error_key"));

        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;
        assert!(copy_js.contains("syncCenter.headline.ready"));
        assert!(copy_js.contains("insertedDelta"));
        assert!(copy_js.contains("rebuild_risk"));
        assert!(copy_js.contains("available"));
        assert!(copy_js.contains("sourceShareAria"));
        assert!(copy_js.contains("detailsHint"));
        assert!(copy_js.contains("statusLabels"));
        assert!(copy_js.contains("syncCenter.reason.sourceError"));
        assert!(copy_js.contains("parseIssues"));
        assert!(copy_js.contains("accounting"));
    }

    #[test]
    fn sync_command_center_does_not_parse_human_summary_strings() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        let renderer = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/sync-command-center.js")
            .expect("sync command center renderer asset")
            .body;
        let combined = format!("{app_js}\n{renderer}");

        for forbidden in [
            "summary.match",
            "summary.split",
            "split('inserted_delta')",
            "split(\"inserted_delta\")",
            "inserted_delta=",
            "stored_events=",
        ] {
            assert!(
                !combined.contains(forbidden),
                "forbidden summary parsing marker: {forbidden}"
            );
        }
        assert!(renderer.contains("total_inserted"));
        assert!(renderer.contains("stored_events"));
        assert!(!renderer.contains("snapshot.summary"));
        assert!(!renderer.contains("last_run.summary"));
        for forbidden in [
            "snapshot.error",
            "current.error",
            "last_run.error",
            "source.last_error",
        ] {
            assert!(
                !renderer.contains(forbidden),
                "forbidden raw error marker: {forbidden}"
            );
        }
    }

    #[test]
    fn dashboard_assets_style_sync_command_center_responsively() {
        let components_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "components.css")
            .expect("components.css asset")
            .body;
        let layout_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "layout.css")
            .expect("layout.css asset")
            .body;
        let components_css_lf = components_css.replace("\r\n", "\n");

        assert!(components_css.contains(".sync-command-center"));
        assert!(components_css.contains(".sync-command-center-details summary"));
        assert!(components_css.contains(".sync-command-center-detail-grid"));
        assert!(components_css.contains(".sync-command-center-segments"));
        assert!(components_css.contains(".sync-command-center-source[data-tone='warn']"));
        assert!(components_css.contains(".sync-command-center-action .btn"));
        assert!(components_css.contains(".sync-command-center-metric .mini-label"));
        assert!(
            components_css_lf
                .contains(".explorer-controls,\n  .explorer-summary,\n  .explorer-results-grid")
        );
        assert!(components_css.contains("--sync-tone: var(--danger);"));
        assert!(components_css.contains("color-mix(in oklab, var(--danger) 20%, transparent)"));
        assert!(layout_css.contains(".sync-command-center-detail-grid"));
        assert!(layout_css.contains("@media (max-width: 720px)"));
        assert!(!components_css.contains("border-left-color: var(--sync-tone"));
    }

    #[test]
    fn asset_manifest_contains_required_files() {
        let paths = asset_manifest()
            .iter()
            .map(|asset| asset.path)
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            vec![
                "statistics.css",
                "render/statistics.js",
                "base.css",
                "layout.css",
                "components.css",
                "charts.css",
                "records.css",
                "app.js",
                "load-state.js",
                "copy.js",
                "i18n.js",
                "theme.js",
                "runtime.js",
                "data.js",
                "data/fetch.js",
                "data/format.js",
                "data/derive.js",
                "data/render-key.js",
                "data/source-catalog.js",
                "render/hero.js",
                "render/overview.js",
                "render/summary-cards.js",
                "render/calendar-heatmap.js",
                "render/trends-daily.js",
                "render/recent-sessions.js",
                "render/session-analysis.js",
                "render/top-sessions.js",
                "render/logs-viewer.js",
                "render/records.js",
                "render/hour-of-week.js",
                "csv-export.js",
                "render/sync-command-center.js",
                "render/trends.js",
                "render/models.js",
                "render/sources.js",
                "render/hosts.js",
                "render/projects.js",
                "render/behavior.js",
                "render/explorer.js",
                "render/costs.js",
                "render/insights.js",
                "agent-logos/codex.svg",
                "agent-logos/claude.svg",
                "agent-logos/opencode.svg",
                "agent-logos/antigravity.svg",
                "agent-logos/antigravity_ide.svg",
                "agent-logos/antigravity_app.svg",
                "agent-logos/kimi_code.svg",
                "agent-logos/pi.svg",
                "agent-logos/omp.svg",
                "agent-logos/cindy.svg",
                "agent-logos/grok.svg",
                "agent-logos/zcode.svg",
                "agent-logos/deepseek_harness.svg",
                "agent-logos/fallback.svg",
                "favicon.svg",
            ]
        );
        assert!(paths.iter().all(|path| !path.contains("fingerprint")));
    }

    #[test]
    fn agent_logo_assets_are_static_safe_and_attributed() {
        use sha2::{Digest, Sha256};

        fn contains_event_handler(svg: &str) -> bool {
            let bytes = svg.as_bytes();
            let mut index = 0;
            while index + 3 < bytes.len() {
                if bytes[index].is_ascii_whitespace()
                    && bytes[index + 1].eq_ignore_ascii_case(&b'o')
                    && bytes[index + 2].eq_ignore_ascii_case(&b'n')
                {
                    let mut cursor = index + 3;
                    while cursor < bytes.len()
                        && (bytes[cursor].is_ascii_alphanumeric()
                            || matches!(bytes[cursor], b'_' | b'-'))
                    {
                        cursor += 1;
                    }
                    let has_event_name = cursor > index + 3;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if has_event_name && bytes.get(cursor) == Some(&b'=') {
                        return true;
                    }
                }
                index += 1;
            }
            false
        }

        let expected_hashes = [
            (
                "agent-logos/codex.svg",
                "45be1f0757eb18889eefb1e7db79668ef46a275dc4e0e78e8df5ebd7f6cdeadc",
            ),
            (
                "agent-logos/claude.svg",
                "b150888bc7257af83e3b85d3c2be4294f88986026f8168f6c12fc1fde6697350",
            ),
            (
                "agent-logos/opencode.svg",
                "14fba64b47167d4b47d25712a8471e850dff72f3a63621e6049d208a019d8ed1",
            ),
            (
                "agent-logos/antigravity.svg",
                "602ee69befdd1aa33902d5471a26d6b41c6da6ce7bd68994057cee23e3a35c19",
            ),
            (
                "agent-logos/antigravity_app.svg",
                "602ee69befdd1aa33902d5471a26d6b41c6da6ce7bd68994057cee23e3a35c19",
            ),
            (
                "agent-logos/antigravity_ide.svg",
                "602ee69befdd1aa33902d5471a26d6b41c6da6ce7bd68994057cee23e3a35c19",
            ),
            (
                "agent-logos/kimi_code.svg",
                "60685e25b2db869030290485a35eed8ca77e535d2c6b7731374df49edbfa98c8",
            ),
            (
                "agent-logos/pi.svg",
                "2d43cb4f6a239ac70416214ac05842be34175339f761001fab3e8d01459bec69",
            ),
            (
                "agent-logos/omp.svg",
                "727019727006f26fe3d1f187d3fe9830f26213733a51721096a2044ab059cf61",
            ),
            (
                "agent-logos/cindy.svg",
                "e487722ce637d2f99580ee66830c2ab262df8a24a8816142ff06774979367191",
            ),
            (
                "agent-logos/grok.svg",
                "a127a7cd42b0450f7d3827a331b0730aab49fd99c3fe920d172475b9ffc83992",
            ),
            (
                "agent-logos/zcode.svg",
                "07a45e8e35b0b631ed2c68cd1cb041f9721b1ceeb0bd0e34f1459b0304a741c7",
            ),
            (
                "agent-logos/deepseek_harness.svg",
                "035b68e57ac4490f6880e25f4e7f534d7b50b249308ccea77af34cc5d9e840c3",
            ),
            (
                "agent-logos/fallback.svg",
                "d71f886b7082a2872e27857afa14a9afdf0a57beb16344c001248211ae9030a9",
            ),
        ];
        let attribution = include_str!("assets/agent-logos/ATTRIBUTION.md");
        let mut total_bytes = 0;

        for (path, expected_hash) in expected_hashes {
            let asset = asset_manifest()
                .iter()
                .find(|asset| asset.path == path)
                .unwrap_or_else(|| panic!("missing {path}"));
            assert_eq!(asset.content_type, "image/svg+xml", "{path}");
            assert!(asset.body.contains("viewBox="), "{path}");
            assert!(asset.body.len() <= 20 * 1024, "{path}");
            total_bytes += asset.body.len();

            let lower = asset.body.to_ascii_lowercase();
            assert!(!contains_event_handler(asset.body), "{path}: event handler");
            for forbidden in [
                "<script",
                "<foreignobject",
                "href=\"http",
                "href='http",
                "href=\"//",
                "href='//",
                "href=\"data:",
                "href='data:",
                "<animate",
                "<set",
            ] {
                assert!(!lower.contains(forbidden), "{path}: {forbidden}");
            }

            let actual_hash = Sha256::digest(asset.body.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            assert_eq!(actual_hash, expected_hash, "{path}");
            let file_name = path.rsplit('/').next().expect("logo filename");
            assert!(attribution.contains(file_name), "{file_name}");
            assert!(attribution.contains(expected_hash), "{file_name}");
        }
        assert!(total_bytes <= 160 * 1024);
    }

    #[test]
    fn dashboard_assets_use_compact_token_formatter() {
        let asset = |path: &str| {
            asset_manifest()
                .iter()
                .find(|asset| asset.path == path)
                .unwrap_or_else(|| panic!("{path} asset"))
                .body
        };

        let format_js = asset("data/format.js");
        assert!(format_js.contains("const COMPACT_UNITS"));
        assert!(format_js.contains("suffix: 'K'"));
        assert!(format_js.contains("suffix: 'M'"));
        assert!(format_js.contains("suffix: 'B'"));
        assert!(format_js.contains("export function formatTokenAmount(value)"));
        assert!(format_js.contains("export function formatClock(value, timeZone)"));
        assert!(format_js.contains("export function formatDateTime(value, timeZone)"));
        assert!(format_js.contains("Number(scaled.toFixed(maximumFractionDigits)) >= 1000"));

        let data_js = asset("data.js");
        assert!(data_js.contains("formatTokenAmount,"));
        assert!(data_js.contains("formatClock,"));
        assert!(data_js.contains("formatDateTime,"));

        let models_js = asset("render/models.js");
        assert!(models_js.contains("formatTokenAmount(total_tokens)"));
        assert!(
            models_js.contains(r#"title="${escapeHtml(`${formatNumber(total_tokens)} Token`)}""#)
        );

        let sources_js = asset("render/sources.js");
        assert!(sources_js.contains("const compactTokens = formatTokenAmount(total_tokens);"));
        assert!(sources_js.contains("const exactTokens = `${formatNumber(total_tokens)} Token`;"));

        let hosts_js = asset("render/hosts.js");
        assert!(hosts_js.contains("const compactTokens = formatTokenAmount(total_tokens);"));
        assert!(hosts_js.contains("const exactTokens = `${formatNumber(total_tokens)} Token`;"));

        let trends_js = asset("render/trends.js");
        assert!(trends_js.contains("const valueLabel = formatTokenAmount(value);"));
        // Bar labels stay compact; the corresponding detail cells expose exact counts.
        assert!(trends_js.contains(r#">${escapeHtml(formatNumber(row.total_tokens || 0))}</td>"#));
        assert!(trends_js.contains("return formatClock(raw, timeZone);"));
        assert!(
            !trends_js.contains("raw.slice(11, 16)"),
            "24h axis labels must follow the selected report timezone"
        );
    }

    #[test]
    fn render_assets_use_updated_terms() {
        let selected_bodies = asset_manifest()
            .iter()
            .filter(|asset| matches!(asset.path, "copy.js" | "render/hero.js"))
            .map(|asset| asset.body)
            .collect::<Vec<_>>()
            .join("\n");

        for old_term in [
            "账本摘要",
            "累计账本",
            "来源热度",
            "趋势聚焦",
            "模型偏好",
            "来源节奏",
            "项目热区",
            "运行脉冲",
            "明细账本",
        ] {
            assert!(
                !selected_bodies.contains(old_term),
                "found outdated term: {old_term}"
            );
        }
    }

    #[test]
    fn error_renderer_uses_text_content() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("renderHero(context, state)"));
        assert!(app_js.contains("renderTrends(context, timeZone)"));
        assert!(app_js.contains("setupNavigation(state)"));
    }

    #[test]
    fn dashboard_assets_remove_demo_metrics_and_stale_metadata() {
        let selected_bodies = asset_manifest()
            .iter()
            .filter(|asset| {
                matches!(
                    asset.path,
                    "app.js" | "copy.js" | "data/derive.js" | "render/hero.js"
                )
            })
            .map(|asset| asset.body)
            .collect::<Vec<_>>()
            .join("\n");

        for stale in [
            ["+$3", ".4K"].concat(),
            ["$", "4", ",", "400"].concat(),
            format!("${}", "182.40"),
            ["~$", "28K"].concat(),
            ["v0.", "4.2"].concat(),
            ["2026", ".05", ".06"].concat(),
            ["source", "Suffix"].concat(),
            ["codex", " / ", "claude"].concat(),
            ["projects", "-anchor"].concat(),
        ] {
            assert!(
                !selected_bodies.contains(&stale),
                "found stale dashboard literal: {stale}"
            );
        }

        assert!(selected_bodies.contains("cache_savings_usd"));
        assert!(selected_bodies.contains("supportedSourceIds"));
    }

    #[test]
    fn hero_health_disclosure_tracks_the_mobile_breakpoint() {
        let hero_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/hero.js")
            .expect("hero.js asset")
            .body;
        assert!(hero_js.contains("STATUS_PANEL_MOBILE_QUERY = '(max-width: 720px)'"));
        assert!(hero_js.contains("details.open = !statusPanelMediaQuery.matches"));
        assert!(hero_js.contains("addEventListener('change', syncStatusPanelDisclosure)"));
    }

    #[test]
    fn hero_data_status_uses_sync_command_center_and_keeps_endpoint_compact() {
        let html = live_index_html();
        let snapshot_html = snapshot_index_html();
        let hero_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/hero.js")
            .expect("hero.js asset")
            .body;
        let render_key_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/render-key.js")
            .expect("render key asset")
            .body;
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;

        assert!(hero_js.contains("const center = context.syncCommandCenter"));
        assert!(hero_js.contains("context.overview.last_sync_at"));
        assert!(hero_js.contains("latestEvent(evidence || context.panels.sources)"));
        assert!(hero_js.contains("getShellCopy('shell.endpoint.localFile')"));
        assert!(
            render_key_js.contains("'sources', 'source_summary', 'sync_command_center', 'access'")
        );
        assert!(!app_js.contains("snapshot.summary || snapshot.job_id"));
        assert!(!app_js.contains("endpointSync.textContent = error?.message"));
        assert!(html.contains("data-i18n=\"shell.endpoint.localService\""));
        assert!(html.contains("data-i18n=\"shell.endpoint.online\""));
        assert!(html.contains("class=\"endpoint-meta\" aria-live=\"polite\""));
        assert!(snapshot_html.contains("data-i18n=\"shell.endpoint.snapshot\""));
        assert!(snapshot_html.contains("data-i18n=\"shell.endpoint.available\""));
    }

    #[test]
    fn overview_wide_layout_avoids_orphan_blank_columns() {
        let html = live_index_html();
        let layout_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "layout.css")
            .expect("layout.css asset")
            .body;
        let components_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "components.css")
            .expect("components.css asset")
            .body;
        let charts_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "charts.css")
            .expect("charts.css asset")
            .body;
        let hero_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/hero.js")
            .expect("hero.js asset")
            .body;
        let calendar_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/calendar-heatmap.js")
            .expect("calendar heatmap asset")
            .body;

        // Hero fills the main column instead of capping at 640px + 360px.
        assert!(layout_css.contains("grid-template-columns: minmax(0, 1fr) minmax(280px, 360px)"));
        assert!(!layout_css.contains("grid-template-columns: minmax(0, 640px) 360px"));

        // Session ranking and weekly activity share a grid. The day calendar
        // belongs to Records, so navigating never reveals a second page's chart.
        let sessions = html
            .split_once("id=\"sessions\" class=\"block\"")
            .and_then(|(_, rest)| rest.split_once("</section>"))
            .expect("sessions section")
            .0;
        assert!(sessions.contains("id=\"top-sessions\""));
        assert!(sessions.contains("id=\"hour-of-week\""));
        assert!(!sessions.contains("id=\"calendar-heatmap\""));
        let records = html
            .split_once("id=\"records\" class=\"block\"")
            .and_then(|(_, rest)| rest.split_once("</section>"))
            .expect("records section")
            .0;
        assert!(records.contains("id=\"calendar-heatmap\""));

        // Sync and usage timestamps share a compact label/value column layout.
        assert!(components_css.contains(".status-times > div"));
        assert_eq!(hero_js.matches("<div><dt>").count(), 2);

        // Each plot keeps its local scrolling width on narrow screens.
        assert!(charts_css.contains(".hour-week-svg"));
        assert!(charts_css.contains("min-width: 489px"));
        assert!(charts_css.contains("width: 100%"));
        assert!(charts_css.contains(".calendar-heatmap-svg.is-long-range"));
        assert!(charts_css.contains("min-width: 640px"));
        assert!(charts_css.contains(".heatmap-day-strip"));
        assert!(calendar_js.contains("weekCount >= 40 ? ' is-long-range' : ''"));
        assert!(calendar_js.contains("STRIP_MAX_DAYS"));
        assert!(calendar_js.contains("isSingleDayRange"));
    }

    #[test]
    fn dashboard_copy_uses_consistent_user_facing_terms() {
        let html = live_index_html();
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;

        for expected in [
            "'用量最高来源'",
            "'缓存读取占比'",
            "'每日活跃度'",
            "'每周活跃时段'",
            "'会话消耗排行'",
            "'shell.filters.modelPlaceholder': '全部模型'",
        ] {
            assert!(
                copy_js.contains(expected),
                "missing dashboard term: {expected}"
            );
        }

        for obsolete in [
            "'最高平台'",
            "'个平台'",
            "'缓存效率'",
            "'活动日历'",
            "'星期与小时'",
            "'高用量会话'",
            "'热门会话'",
            "'all models'",
        ] {
            assert!(
                !copy_js.contains(obsolete),
                "obsolete dashboard term remains: {obsolete}"
            );
        }

        for expected in [">用量分析</span>", ">运行</div>", ">看板</span>"] {
            assert!(
                html.contains(expected),
                "shell fallback is stale: {expected}"
            );
        }
        for obsolete in [">切片分析</span>", ">运营</div>", ">dashboard</span>"] {
            assert!(
                !html.contains(obsolete),
                "obsolete shell fallback remains: {obsolete}"
            );
        }
    }

    #[test]
    fn app_entry_wires_real_panel_toggles_and_project_navigation() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("setupPanelToggles(state)"));
        assert!(app_js.contains("state.expanded[panel] = !state.expanded[panel]"));
        assert!(app_js.contains("syncPanelToggleControls(context, dashboardState)"));
        assert!(live_index_html().contains("id=\"projects\""));
        assert!(app_js.contains("window.addEventListener('hashchange'"));
        assert!(
            app_js
                .contains("document.getElementById(window.location.hash.slice(1))?.scrollIntoView")
        );
        assert!(!app_js.contains(&["projects", "-anchor"].concat()));
    }

    #[test]
    fn fetch_layer_reads_structured_error_payloads() {
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        assert!(fetch_js.contains("payload?.error?.detail"));
        assert!(fetch_js.contains("response.clone().json()"));
    }

    #[test]
    fn dashboard_data_layers_pass_through_sync_command_center() {
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        let derive_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/derive.js")
            .expect("derive.js asset")
            .body;

        assert!(fetch_js.contains("sync_command_center: snapshot?.sync_command_center"));
        assert!(fetch_js.contains("sync_command_center: null"));
        assert!(derive_js.contains("sync_command_center"));
        assert!(derive_js.contains("function normalizeSyncCommandCenter"));
        assert!(
            derive_js
                .contains("syncCommandCenter: normalizeSyncCommandCenter(sync_command_center)")
        );
        assert!(!derive_js.contains("last_error"));
    }

    #[test]
    fn app_entry_loads_dashboard_sections_instead_of_missing_window_global() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("loadDashboardSnapshot(state)"));
        assert!(app_js.contains("loadDashboardProgressive(state)"));
        assert!(app_js.contains("syncUrlFromState(state)"));
        assert!(app_js.contains("state.filters = currentFilterInputs(state)"));
        assert!(app_js.contains("setupRangePresetControls(state)"));
        assert!(app_js.contains("setupDateInputs(state)"));
        assert!(app_js.contains("date-picker-popover"));
        assert!(!app_js.contains("window.LLMUSAGE_DATA"));
    }

    #[test]
    fn fetch_layer_prefers_dashboard_snapshot_with_legacy_fallback_helpers() {
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        assert!(fetch_js.contains("export async function loadDashboardSnapshot"));
        assert!(
            fetch_js
                .contains("loadLiveJson(`/api/dashboard${buildDashboardQuery(state, options)}`")
        );
        assert!(fetch_js.contains("export async function loadSection"));
        assert!(fetch_js.contains("state?.rangePreset"));
        assert!(fetch_js.contains("params.set('range', state.rangePreset)"));
        assert!(fetch_js.contains("回退到旧分段 API"));
        assert!(fetch_js.contains("options.legacyFallback === false"));
        assert!(fetch_js.contains("snapshot.json"));
    }

    #[test]
    fn dashboard_assets_coalesce_cache_and_fast_refresh_ranges() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        let derive_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/derive.js")
            .expect("derive.js asset")
            .body;
        let behavior_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/behavior.js")
            .expect("render/behavior.js asset")
            .body;
        let explorer_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/explorer.js")
            .expect("render/explorer.js asset")
            .body;

        assert!(fetch_js.contains("const LIVE_CACHE_TTL_MS = 10000"));
        assert!(fetch_js.contains("const LIVE_CACHE_MAX_ENTRIES = 32"));
        assert!(fetch_js.contains("const liveInflight = new Map()"));
        assert!(fetch_js.contains("function normalizedRequestKey"));
        assert!(fetch_js.contains("export function clearLiveRequestCache"));
        assert!(fetch_js.contains("liveCacheEpoch += 1"));
        assert!(fetch_js.contains("export async function loadDashboardInteractiveSnapshot"));
        assert!(fetch_js.contains("scope: 'interactive'"));
        assert!(fetch_js.contains("entry.controller.abort()"));
        let data_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data.js")
            .expect("data.js asset")
            .body;
        assert!(data_js.contains("loadDashboardInteractiveSnapshot"));
        assert!(data_js.contains("loadDashboardSecondarySections"));
        assert!(app_js.contains("async function reloadDashboardFastRange"));
        assert!(app_js.contains("loadDashboardInteractiveSnapshot(state, {"));
        assert!(app_js.contains("legacyFallback: false"));
        assert!(app_js.contains("const SECONDARY_LOAD_CONCURRENCY = 2"));
        assert!(app_js.contains("runLoadersWithConcurrency(loaders"));
        assert!(app_js.contains("renderDashboard(state.rawData)"));
        assert!(app_js.contains("sameStableFilters(previousFilters"));
        assert!(app_js.contains("clearLiveRequestCache()"));
        assert!(app_js.contains("!hasUsableExplorer(snapshot) || !isDefaultExplorerState(state)"));
        assert!(derive_js.contains("secondary_refreshing: Boolean(_meta?.secondary_refreshing)"));
        assert!(behavior_js.contains("shell.refresh.secondaryStale"));
        assert!(explorer_js.contains("shell.refresh.secondaryStale"));
    }

    #[test]
    fn live_shell_includes_theme_and_locale_toggles() {
        let html = live_index_html();
        assert!(html.contains("id=\"toggle-theme\""));
        assert!(html.contains("id=\"toggle-locale\""));
        assert!(html.contains("class=\"sidebar-toggles\""));
    }

    #[test]
    fn live_shell_declares_default_theme_and_locale() {
        let html = live_index_html();
        assert!(html.contains("data-theme=\"light\""));
        assert!(html.contains("data-locale=\"zh\""));
        assert!(html.contains("data-i18n-title=\"shell.window.title\""));
    }

    #[test]
    fn live_shell_uses_data_i18n_for_chrome() {
        let html = live_index_html();
        for key in [
            "data-i18n=\"shell.nav.item.usage\"",
            "data-i18n=\"shell.nav.item.records\"",
            "data-i18n=\"shell.nav.item.behavior\"",
            "data-i18n=\"shell.nav.item.explorer\"",
            "data-i18n=\"shell.nav.item.sessions\"",
            "data-i18n=\"shell.behavior.optimize.title\"",
            "data-i18n=\"shell.behavior.compare.title\"",
            "data-i18n=\"shell.explorer.title\"",
            "data-i18n=\"shell.explorer.metric\"",
            "data-i18n=\"shell.explorer.groupBy\"",
            "data-i18n=\"shell.explorer.apply\"",
            "data-i18n=\"shell.btn.export\"",
            "data-i18n=\"shell.btn.sync\"",
            "data-i18n=\"shell.filters.range\"",
            "data-i18n=\"shell.filters.range.1d\"",
            "data-i18n=\"shell.filters.range.7d\"",
            "data-i18n=\"shell.filters.range.30d\"",
            "data-i18n=\"shell.filters.apply\"",
            "data-i18n=\"shell.filters.reset\"",
            "data-i18n=\"shell.endpoint.lastSync\"",
            "data-i18n=\"shell.crumb.local\"",
            "data-i18n=\"shell.tag.local\"",
            "data-i18n-html=\"shell.hero.title.html\"",
        ] {
            assert!(html.contains(key), "missing i18n key in shell HTML: {key}");
        }
        assert!(
            !html.contains("data-i18n=\"shell.brand.sub\""),
            "brand version is runtime metadata and must not be overwritten by static i18n"
        );
        assert!(
            !html.contains("data-i18n=\"shell.footer.build\""),
            "footer version is runtime metadata and must not be overwritten by static i18n"
        );
    }

    #[test]
    fn snapshot_shell_uses_snapshot_chip_key() {
        let html = snapshot_index_html();
        assert!(html.contains("data-i18n=\"shell.tag.snapshot\""));
        assert!(html.contains("离线文件"));
    }

    #[test]
    fn live_shell_inlines_theme_locale_bootstrap() {
        let html = live_index_html();
        assert!(html.contains("llmusage:theme"));
        assert!(html.contains("llmusage:locale"));
    }

    #[test]
    fn copy_module_exposes_locale_api() {
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;
        assert!(copy_js.contains("export let UI_COPY"));
        assert!(copy_js.contains("export function setLocale"));
        assert!(copy_js.contains("export function getLocale"));
        assert!(copy_js.contains("UI_COPY_EN"));
    }

    #[test]
    fn theme_module_exposes_setter() {
        let theme_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "theme.js")
            .expect("theme.js asset")
            .body;
        assert!(theme_js.contains("export function setTheme"));
        assert!(theme_js.contains("export function toggleTheme"));
        assert!(theme_js.contains("llmusage:theme"));
    }

    #[test]
    fn i18n_module_walks_data_attributes() {
        let i18n_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "i18n.js")
            .expect("i18n.js asset")
            .body;
        assert!(i18n_js.contains("[data-i18n]"));
        assert!(i18n_js.contains("[data-i18n-html]"));
        assert!(i18n_js.contains("[data-i18n-attr]"));
    }

    #[test]
    fn app_entry_wires_theme_locale_setup() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("setupThemeToggle"));
        assert!(app_js.contains("setupLocaleToggle"));
        assert!(app_js.contains("setupSyncJob(state)"));
        assert!(app_js.contains("setupAutoRefresh(state)"));
        assert!(app_js.contains("setupExplorerControls(state)"));
        assert!(app_js.contains("renderExplorer(context, dashboardState)"));
        assert!(app_js.contains("renderInsights(context)"));
        assert!(app_js.contains("initTheme()"));
        assert!(app_js.contains("applyDomI18n(document)"));
        assert!(app_js.contains("onLocaleChange"));
    }

    #[test]
    fn app_entry_wires_auto_refresh_controls() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;

        assert!(app_js.contains("AUTO_REFRESH_STORAGE_KEY"));
        assert!(app_js.contains("window.setInterval"));
        assert!(app_js.contains("data-refresh-interval"));
        assert!(app_js.contains("document.hidden"));
        assert!(app_js.contains("state.activeJobSnapshot?.status === 'running'"));
        assert!(app_js.contains("shell.refresh.snapshotDisabled"));
        assert!(copy_js.contains("shell.refresh.label"));
        assert!(copy_js.contains("shell.refresh.failed"));

        let data_change_reload = app_js
            .split("async function reloadDashboardAfterDataChange")
            .nth(1)
            .and_then(|tail| tail.split("async function refreshDashboardInPlace").next())
            .expect("reloadDashboardAfterDataChange function body");
        assert!(data_change_reload.contains("return reloadDashboardFastRange(state,"));
        assert!(data_change_reload.contains("...options"));
        assert!(data_change_reload.contains("preserveRecordPage: true"));
        assert!(
            !data_change_reload.contains("return reloadDashboard(state)"),
            "live auto-refresh and sync completion must not fall back to full scope"
        );
    }

    #[test]
    fn app_entry_wires_sync_job_lifecycle() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert!(app_js.contains("postJson('/api/jobs', {})"));
        assert!(!app_js.contains("syncOptionsFromState"));
        assert!(app_js.contains("/api/jobs/${encodeURIComponent(state.activeJobId)}/cancel"));
        assert!(app_js.contains("pollJobUntilTerminal(state, state.activeJobId)"));
        let completed = app_js
            .split_once("if (terminal?.status === 'completed') {")
            .and_then(|(_, tail)| tail.split_once('}'))
            .map(|(body, _)| body)
            .expect("completed sync branch");
        let (_, after_invalidation) = completed
            .split_once("clearLiveRequestCache()")
            .expect("sync completion must invalidate cached responses");
        assert!(after_invalidation.contains("await reloadDashboardAfterDataChange(state)"));
        assert!(app_js.contains("shell.sync.snapshotDisabled"));
    }

    #[test]
    fn app_entry_binds_core_controls_before_dashboard_data_load() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        let before_load = app_js
            .split("  try {\n    // 1.2 live")
            .next()
            .expect("main load marker");
        for marker in [
            "setupNavigation(state)",
            "setupFilterControls(state)",
            "setupExplorerControls(state)",
            "setupPanelToggles(state)",
            "setupSyncJob(state)",
            "setupThemeToggle()",
            "setupLocaleToggle(state)",
            "setupDashboardRetry(state)",
            "window.__LLMUSAGE_BOOTSTRAP__?.ready?.()",
        ] {
            assert!(
                before_load.contains(marker),
                "{marker} must be bound before dashboard data can fail"
            );
        }
    }

    #[test]
    fn fetch_layer_degrades_behavior_sections_without_blocking_core() {
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        assert!(fetch_js.contains("loadOptionalSection(state, 'activity'"));
        assert!(fetch_js.contains("loadOptionalSection(state, 'tools'"));
        assert!(fetch_js.contains("loadOptionalSection(state, 'optimize'"));
        assert!(fetch_js.contains("loadOptionalExplorer(state)"));
        assert!(fetch_js.contains("loadOptionalSection(state, 'compare'"));
        assert!(fetch_js.contains("level: 'degraded'"));
    }

    #[test]
    fn dashboard_assets_wire_explorer_workbench_without_frontend_pivoting() {
        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        let derive_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/derive.js")
            .expect("derive.js asset")
            .body;
        let explorer_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/explorer.js")
            .expect("render/explorer.js asset")
            .body;
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;
        let components_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "components.css")
            .expect("components.css asset")
            .body;

        assert!(app_js.contains("DEFAULT_EXPLORER"));
        assert!(app_js.contains("currentExplorerInputs()"));
        assert!(app_js.contains("await loadExplorer(state)"));
        assert!(app_js.contains("shell.explorer.snapshotDisabled"));
        assert!(fetch_js.contains("export function buildExplorerQuery"));
        assert!(fetch_js.contains("export async function loadExplorer"));
        assert!(fetch_js.contains("snapshot?.explorer"));
        assert!(
            fetch_js.contains("loadLiveJson(`/api/explorer${buildExplorerQuery(state)}`, options)")
        );
        assert!(fetch_js.contains("return await loadExplorer(state, options);"));
        assert!(!fetch_js.contains("loadOptionalSection(state, 'explorer'"));
        assert!(derive_js.contains("const explorerPayload = normalizeExplorer(explorer);"));
        assert!(derive_js.contains("explorer: explorerPayload"));
        assert!(explorer_js.contains("renderExplorer"));
        assert!(explorer_js.contains("context?.panels?.explorer"));
        assert!(
            !explorer_js.contains("fetch("),
            "Explorer renderer must render backend payloads, not fetch or pivot raw data"
        );
        assert!(copy_js.contains("shell.explorer.includeNonTool"));
        assert!(components_css.contains(".explorer-controls"));
        assert!(components_css.contains(".explorer-results-grid"));
    }

    #[test]
    fn dashboard_assets_bound_explorer_time_series_height() {
        let html = live_index_html();
        let explorer_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/explorer.js")
            .expect("render/explorer.js asset")
            .body;
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;
        let components_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "components.css")
            .expect("components.css asset")
            .body;
        let layout_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "layout.css")
            .expect("layout.css asset")
            .body;
        let charts_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "charts.css")
            .expect("charts.css asset")
            .body;

        assert!(html.contains("id=\"explorer-series-chart\""));
        assert!(html.contains("id=\"explorer-series-details\""));
        assert!(!html.contains("id=\"explorer-series\""));
        assert!(explorer_js.contains("const MAX_CHART_SERIES = 5"));
        assert!(explorer_js.contains("const SERIES_TABLE_LIMIT = 80"));
        assert!(explorer_js.contains(".slice(0, MAX_CHART_SERIES)"));
        assert!(explorer_js.contains("series.slice(-SERIES_TABLE_LIMIT)"));
        assert!(explorer_js.contains("function miniChartGeometry(values)"));
        assert!(explorer_js.contains("function renderSeriesDetails(series, explorer, open)"));
        assert!(explorer_js.contains("detailsHost.querySelector('details')?.open"));
        assert_eq!(
            copy_js
                .matches("'shell.explorer.seriesIndependentScale'")
                .count(),
            2
        );
        assert!(copy_js.contains("'shell.explorer.seriesTruncated'"));
        assert_eq!(
            copy_js.matches("'shell.explorer.seriesScopeAll'").count(),
            2
        );
        assert!(components_css.contains(".explorer-series-chart-card"));
        assert!(components_css.contains("max-height: min(420px, 50vh)"));
        assert!(components_css.contains("position: sticky"));
        assert!(layout_css.contains("scroll-margin-top: 80px"));
        assert!(charts_css.contains(".explorer-series-line"));
        assert!(charts_css.contains(".explorer-series-peak-dot"));
    }

    #[test]
    fn dashboard_assets_surface_diagnostics_insights_without_fake_claims() {
        let fetch_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/fetch.js")
            .expect("fetch.js asset")
            .body;
        let derive_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/derive.js")
            .expect("derive.js asset")
            .body;
        let insights_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/insights.js")
            .expect("insights.js asset")
            .body;
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;

        assert!(fetch_js.contains("diagnostics: snapshot?.diagnostics"));
        assert!(fetch_js.contains("loadSection(state, 'diagnostics', '/api/diagnostics')"));
        assert!(derive_js.contains("function buildInsights"));
        assert!(derive_js.contains("cache_efficiency"));
        assert!(derive_js.contains("pricing_status"));
        assert!(derive_js.contains("lossy_rebuild_risk"));
        assert!(derive_js.contains("id: 'lossy_rebuild'"));
        assert!(insights_js.contains("insight-note"));
        assert!(insights_js.contains("fillTemplate"));
        assert!(copy_js.contains("普通同步不会删除已导入历史"));
        assert!(copy_js.contains("not final diagnoses"));
        assert!(copy_js.contains("不是最终诊断"));
    }

    #[test]
    fn trend_context_keeps_chart_chronological_and_table_recent_first() {
        let derive_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/derive.js")
            .expect("derive.js asset")
            .body;
        let derive_js = derive_js.replace("\r\n", "\n");
        assert!(derive_js.contains("const chronologicalRows = normalizeTrendRows(trends);"));
        assert!(derive_js.contains("const recentRowsDesc = [...chronologicalRows].reverse();"));
        assert!(
            derive_js.contains(
                "const spotlightRows = recentRowsDesc\n    .slice(0, PANEL_LIMITS.trendSpotlight)\n    .reverse();"
            ),
            "spotlight chart rows must take the latest N records, then restore chronological order"
        );
        assert!(
            derive_js
                .contains("const tableRows = recentRowsDesc.slice(0, PANEL_LIMITS.trendTable);")
        );
        assert!(derive_js.contains("chronologicalRows,"));
        assert!(derive_js.contains("recentRowsDesc,"));
    }

    #[test]
    fn trend_renderer_uses_derived_spotlight_rows_without_reslicing_ledger() {
        let trends_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/trends.js")
            .expect("render/trends.js asset")
            .body;
        assert!(trends_js.contains("const spotlightRows = context.trend.spotlightRows || [];"));
        assert!(
            !trends_js.contains("trendLedgerRows.slice"),
            "render layer must not derive chart rows from ledger rows"
        );
        assert!(
            !trends_js.contains("ledgerRows.slice"),
            "render layer must not reslice latest-first ledger rows for the chart"
        );
        assert!(trends_js.contains("trend-empty-title"));
    }

    #[test]
    fn trend_source_table_uses_panel_limit_and_other_row() {
        let trends_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "render/trends.js")
            .expect("render/trends.js asset")
            .body;
        let copy_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "copy.js")
            .expect("copy.js asset")
            .body;
        assert!(
            !trends_js.contains(".slice(0, 2)"),
            "trends source table must not hard-slice to two rows"
        );
        assert!(trends_js.contains("PANEL_LIMITS.sources"));
        assert!(trends_js.contains("rest > 0 && sources.length > visible.length"));
        assert!(trends_js.contains("otherSources"));
        assert!(copy_js.contains("otherSources: '其他'"));
        assert!(copy_js.contains("otherSources: 'Other'"));
    }

    #[test]
    fn trend_chart_assets_expose_peak_and_empty_styles() {
        let charts_css = asset_manifest()
            .iter()
            .find(|asset| asset.path == "charts.css")
            .expect("charts.css asset")
            .body;
        assert!(charts_css.contains(".trend-bar.is-peak"));
        assert!(charts_css.contains(".trend-peak-label"));
        assert!(charts_css.contains(".trend-empty-title"));
        assert!(charts_css.contains("min-width: 0"));
    }

    #[test]
    fn api_error_payload_is_structured_json() {
        let response =
            api_json::<serde_json::Value>("/api/test", Err(LlmusageError::NotInitialized));
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let body = runtime.block_on(async {
            to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body bytes")
        });
        let payload: serde_json::Value = serde_json::from_slice(&body).expect("json payload");
        assert_eq!(payload["error"]["code"], "internal_error");
        assert_eq!(payload["error"]["endpoint"], "/api/test");
        // SEC-003: internal error details must NOT be exposed in the response.
        assert!(
            payload["error"]["detail"].is_null(),
            "error detail must be absent from API responses (SEC-003)"
        );
    }

    #[tokio::test]
    async fn dashboard_queries_hold_semaphore_around_blocking_work() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let state = WebState::with_jobs_and_query_limit(store, test_job_registry(), 1);
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));

        let query = |state: WebState| {
            let active = Arc::clone(&active);
            let max_active = Arc::clone(&max_active);
            load_via_dashboard_with_timeout(
                state,
                "test-semaphore",
                Duration::from_secs(2),
                move |_dashboard| {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    let mut observed = max_active.load(Ordering::SeqCst);
                    while current > observed {
                        match max_active.compare_exchange(
                            observed,
                            current,
                            Ordering::SeqCst,
                            Ordering::SeqCst,
                        ) {
                            Ok(_) => break,
                            Err(actual) => observed = actual,
                        }
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    active.fetch_sub(1, Ordering::SeqCst);
                    Ok::<(), LlmusageError>(())
                },
            )
        };

        let (first, second) = tokio::join!(query(state.clone()), query(state));
        first?;
        second?;
        assert_eq!(
            max_active.load(Ordering::SeqCst),
            1,
            "dashboard blocking queries should be serialized by the test semaphore"
        );
        Ok(())
    }

    #[tokio::test]
    async fn dashboard_timeout_interrupts_sqlite_and_releases_permit() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let state = WebState::with_jobs_and_query_limit(store, test_job_registry(), 1);
        let started = Instant::now();
        let error = load_via_dashboard_with_timeout(
            state.clone(),
            "test-cancel",
            Duration::from_millis(20),
            |dashboard| dashboard.test_slow_query(),
        )
        .await
        .expect_err("the recursive SQLite query should exceed the test timeout");
        assert!(error.to_string().contains("dashboard query exceeded"));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "SQLite interruption should stop the blocking query promptly"
        );

        load_via_dashboard_with_timeout(
            state,
            "test-after-cancel",
            Duration::from_secs(1),
            |dashboard| dashboard.overview(&Default::default()).map(|_| ()),
        )
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn dashboard_hard_timeout_supervises_non_cooperative_work() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let state = WebState::with_jobs_and_query_limit(store, test_job_registry(), 1);
        let active = Arc::new(AtomicUsize::new(0));
        let blocking_active = Arc::clone(&active);
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let started = Instant::now();
        let query_state = state.clone();
        let request = tokio::spawn(async move {
            load_via_dashboard_with_timeout(
                query_state,
                "test-non-cooperative-timeout",
                Duration::from_millis(100),
                move |_dashboard| {
                    blocking_active.fetch_add(1, Ordering::SeqCst);
                    let _ = started_tx.send(());
                    let _ = release_rx.recv_timeout(Duration::from_secs(2));
                    blocking_active.fetch_sub(1, Ordering::SeqCst);
                    Ok::<(), LlmusageError>(())
                },
            )
            .await
        });
        tokio::task::spawn_blocking(move || started_rx.recv_timeout(Duration::from_secs(1)))
            .await??;
        let error = request
            .await?
            .expect_err("the non-cooperative closure must exceed the hard timeout");

        assert!(error.to_string().contains("dashboard query exceeded"));
        assert!(
            started.elapsed() <= Duration::from_millis(200),
            "the request must return within timeout + 100ms"
        );
        assert_eq!(active.load(Ordering::SeqCst), 1);
        assert_eq!(state.dashboard_query_semaphore.available_permits(), 0);
        let during = state.dashboard_query_supervisor.snapshot();
        assert_eq!(during.dashboard_query_inflight, 1);
        assert_eq!(during.timed_out_tasks, 1);
        assert_eq!(during.orphaned_tasks, 1);
        assert_eq!(during.orphan_duration_ms, None);

        tokio::time::sleep(Duration::from_millis(120)).await;
        release_tx.send(())?;
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let snapshot = state.dashboard_query_supervisor.snapshot();
                if snapshot.dashboard_query_inflight == 0 && snapshot.orphaned_tasks == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;

        let settled = state.dashboard_query_supervisor.snapshot();
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(state.dashboard_query_semaphore.available_permits(), 1);
        assert_eq!(settled.dashboard_query_inflight, 0);
        assert_eq!(settled.timed_out_tasks, 1);
        assert_eq!(settled.orphaned_tasks, 0);
        assert!(
            settled
                .orphan_duration_ms
                .is_some_and(|elapsed| elapsed >= 100)
        );
        Ok(())
    }

    #[tokio::test]
    async fn behavior_query_completes_past_legacy_one_second_deadline() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let state = WebState::with_jobs_and_query_limit(store, test_job_registry(), 1);
        assert_eq!(WEB_API_TIMEOUT, Duration::from_secs(5));
        assert_eq!(WEB_BEHAVIOR_API_TIMEOUT, Duration::from_secs(3));

        let started = Instant::now();
        let level = load_behavior_api(
            state,
            "behavior-deadline-regression",
            |dashboard| {
                std::thread::sleep(Duration::from_millis(1_100));
                dashboard
                    .activity_breakdown(&Default::default())
                    .map(|payload| payload.support.level)
            },
            |reason| reason,
        )
        .await?;

        assert_eq!(
            level, "no_data",
            "the legacy failure was `invalid config: dashboard query exceeded 1000 ms timeout`"
        );
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert!(
            started.elapsed() < WEB_BEHAVIOR_API_TIMEOUT,
            "focused fixture should complete before the Behavior deadline"
        );
        Ok(())
    }

    #[test]
    fn web_read_connections_use_short_busy_timeout_while_store_default_stays_30s()
    -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let default_conn = store.open_connection()?;
        let default_ms: i64 =
            default_conn.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
        assert_eq!(
            default_ms, 30_000,
            "sync writer / default connections keep the 30s busy timeout"
        );
        let web_conn = store.open_connection_with_busy_timeout(WEB_READ_BUSY_TIMEOUT)?;
        let web_ms: i64 = web_conn.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
        assert_eq!(web_ms, 1_500, "web read connections fail lock waits fast");
        Ok(())
    }

    #[tokio::test]
    async fn locked_database_surfaces_busy_error_within_request_budget() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        // Hold an exclusive lock so every other connection hits SQLITE_BUSY.
        let blocker = store.open_connection()?;
        blocker.execute_batch("PRAGMA locking_mode = EXCLUSIVE")?;
        blocker.execute_batch("BEGIN EXCLUSIVE")?;
        blocker.execute(
            "INSERT INTO meta(key, value) VALUES ('lock-test', '1') ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )?;

        let state = WebState::with_jobs_and_query_limit(store.clone(), test_job_registry(), 4);
        let started = Instant::now();
        let result = load_via_dashboard(state, "overview", |dashboard| {
            dashboard.overview(&Default::default()).map(|_| ())
        })
        .await;
        let elapsed = started.elapsed();
        blocker.execute_batch("ROLLBACK; PRAGMA locking_mode = NORMAL")?;

        let error = result.expect_err("a fully locked database must fail the web read");
        assert!(
            error.to_string().contains("locked"),
            "expected a lock-related error, got: {error}"
        );
        assert!(
            elapsed >= Duration::from_millis(1_200) && elapsed < Duration::from_secs(4),
            "web read should fail near the 1.5s busy timeout instead of the 5s request timeout, got {elapsed:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_cache_hits_within_ttl_and_recomputes_after_expiry() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(200, 1, 2)?;
        let state = WebState::with_diagnostics_cache_ttl(
            fixture.store().clone(),
            test_job_registry(),
            4,
            Duration::from_millis(60),
        );

        reset_diagnostics_stat_counter();
        let first = load_diagnostics_cached(&state).await?;
        assert_eq!(first.by_source.len(), 3);
        assert_eq!(
            diagnostics_stat_calls(),
            201,
            "cold load stats every source_file row once"
        );

        let second = load_diagnostics_cached(&state).await?;
        assert_eq!(
            diagnostics_stat_calls(),
            201,
            "TTL hit must serve a clone without any stat call"
        );
        assert_eq!(
            serde_json::to_value(&first)?,
            serde_json::to_value(&second)?
        );

        tokio::time::sleep(Duration::from_millis(90)).await;
        load_diagnostics_cached(&state).await?;
        assert_eq!(
            diagnostics_stat_calls(),
            402,
            "expired entry must recompute exactly one cold pass"
        );
        Ok(())
    }

    #[test]
    fn diagnostics_cache_invalidation_fences_in_flight_store() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(2, 0, 0)?;
        let payload = crate::query::Dashboard::open(fixture.store())?.diagnostics()?;
        let cache = DashboardCache::new(Duration::from_secs(60));

        let stale_generation = cache.generation();
        cache.invalidate();
        assert!(
            !cache.store_if_generation(payload.clone(), stale_generation),
            "a cold read started before invalidation must not repopulate the cache"
        );
        assert!(cache.get_fresh().is_none());

        let current_generation = cache.generation();
        assert!(cache.store_if_generation(payload, current_generation));
        assert!(cache.get_fresh().is_some());
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_cache_detects_external_file_deletion_after_ttl() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(2, 0, 0)?;
        let state = WebState::with_diagnostics_cache_ttl(
            fixture.store().clone(),
            test_job_registry(),
            4,
            Duration::from_millis(60),
        );

        let first = load_diagnostics_cached(&state).await?;
        assert!(
            first
                .by_source
                .iter()
                .all(|source| source.missing_file_count == 0)
        );

        std::fs::remove_file(fixture.paths().root_dir.join("stress-files/file-0.jsonl"))?;

        let cached = load_diagnostics_cached(&state).await?;
        assert!(
            cached
                .by_source
                .iter()
                .all(|source| source.missing_file_count == 0),
            "inside the TTL window the cached payload is still served"
        );

        tokio::time::sleep(Duration::from_millis(90)).await;
        let recomputed = load_diagnostics_cached(&state).await?;
        let codex = recomputed
            .by_source
            .iter()
            .find(|source| source.source == "codex")
            .expect("codex diagnostics row");
        assert_eq!(
            codex.missing_file_count, 1,
            "after TTL expiry the externally deleted file is judged missing"
        );
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_cache_invalidates_when_sync_job_finishes() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(50, 0, 1)?;
        let jobs = test_job_registry();
        let state = WebState::with_diagnostics_cache_ttl(
            fixture.store().clone(),
            jobs.clone(),
            4,
            // Long TTL: only the sync terminal hook may clear this entry.
            Duration::from_secs(3_600),
        );

        reset_diagnostics_stat_counter();
        load_diagnostics_cached(&state).await?;
        load_diagnostics_cached(&state).await?;
        assert_eq!(diagnostics_stat_calls(), 50, "second load is a TTL hit");
        super::load_cached(
            &state,
            &state.source_cache,
            "source-summary",
            super::source_summary::load,
        )
        .await?;
        assert!(state.source_cache.get_fresh().is_some());

        let (job_id, _rx) = state.jobs.start(
            &state.store,
            SyncOptions {
                // Parser-less source: the job touches no real parser scan
                // roots and reaches a terminal state immediately.
                source: Some("antigravity".to_string()),
                ..Default::default()
            },
        );
        let wait_started = Instant::now();
        loop {
            let terminal = state
                .jobs
                .snapshot(&job_id)
                .map(|snapshot| {
                    matches!(
                        snapshot.status,
                        JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                    )
                })
                .unwrap_or(false);
            if terminal {
                break;
            }
            anyhow::ensure!(
                wait_started.elapsed() < Duration::from_secs(30),
                "sync job did not reach a terminal state in time"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // The hook fires synchronously right after the terminal state is set;
        // a short settle keeps this assertion race-free.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(state.source_cache.get_fresh().is_none());

        load_diagnostics_cached(&state).await?;
        assert_eq!(
            diagnostics_stat_calls(),
            100,
            "sync job terminal state must invalidate the cached diagnostics"
        );
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_cache_single_flight_computes_once_under_concurrency() -> anyhow::Result<()>
    {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(2_000, 0, 1)?;
        let state = WebState::with_diagnostics_cache_ttl(
            fixture.store().clone(),
            test_job_registry(),
            4,
            Duration::from_secs(60),
        );

        reset_diagnostics_stat_counter();
        // `join!` polls every waiter to the single-flight mutex before the
        // first cold pass can finish, so all eight share one computation.
        let results = tokio::join!(
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
            load_diagnostics_cached(&state),
        );
        let payloads = [
            results.0?, results.1?, results.2?, results.3?, results.4?, results.5?, results.6?,
            results.7?,
        ];
        let first = serde_json::to_value(&payloads[0])?;
        for payload in &payloads {
            assert_eq!(&serde_json::to_value(payload)?, &first);
        }
        assert_eq!(
            diagnostics_stat_calls(),
            2_000,
            "8 concurrent cold loads must share exactly one stat pass"
        );
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_cache_is_shared_between_diagnostics_api_and_dashboard()
    -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_stress_dashboard(500, 0, 2)?;
        let addr = serve(fixture.store().clone(), Some(0)).await?;

        reset_diagnostics_stat_counter();
        let (core_status, _core) =
            route_json(addr, "GET", "/api/dashboard?scope=core", None).await?;
        assert_eq!(core_status, StatusCode::OK);
        let stats_after_core = diagnostics_stat_calls();
        assert_eq!(stats_after_core, 500, "core dashboard warms the cache");

        let (status, payload) = route_json(addr, "GET", "/api/diagnostics", None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["by_source"].as_array().unwrap().len(), 3);
        assert_eq!(payload["dashboard_query_inflight"], 0);
        assert_eq!(payload["timed_out_tasks"], 0);
        assert_eq!(payload["orphaned_tasks"], 0);
        assert!(payload["orphan_duration_ms"].is_null());
        assert_eq!(
            diagnostics_stat_calls(),
            stats_after_core,
            "/api/diagnostics must reuse the dashboard-warmed cache"
        );
        Ok(())
    }

    /// SEC-001: a cross-site Origin must not mutate through a loopback peer.
    /// Pre-change code ignored Origin and returned 2xx for `{}`; this test
    /// must fail against that behavior.
    #[tokio::test]
    async fn write_apis_reject_cross_origin_on_loopback() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        let (status, payload) = route_json_with_headers(
            addr,
            "POST",
            "/api/jobs",
            Some("{}".into()),
            &[("Origin", "https://evil.example")],
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "cross-site Origin must not reach POST /api/jobs, got {status} {payload}"
        );
        assert_eq!(payload["error"]["code"], "cross_origin_write_rejected");

        server.shutdown().await?;
        Ok(())
    }

    /// SEC-001: missing Origin plus a non-loopback Host is not a local write.
    #[tokio::test]
    async fn write_apis_reject_non_loopback_host_without_origin() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        let (status, payload) = route_json_with_headers(
            addr,
            "POST",
            "/api/jobs",
            Some("{}".into()),
            &[("Host", "evil.example")],
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "non-loopback Host without Origin must not reach POST /api/jobs, got {status} {payload}"
        );
        assert_eq!(payload["error"]["code"], "untrusted_host_write_rejected");

        server.shutdown().await?;
        Ok(())
    }

    /// SEC-001: same-origin dashboard POST and curl-style loopback Host still work.
    #[tokio::test]
    async fn write_apis_accept_same_origin_loopback_post() -> anyhow::Result<()> {
        let (temp, store) = make_store()?;
        let home = temp.path().join("home");
        let codex_home = temp.path().join("codex-home");
        std::fs::create_dir_all(&home)?;
        std::fs::create_dir_all(codex_home.join("sessions"))?;
        let _env = EnvGuard::set([
            ("HOME", home.to_string_lossy().to_string()),
            ("USERPROFILE", home.to_string_lossy().to_string()),
            ("CODEX_HOME", codex_home.to_string_lossy().to_string()),
        ]);
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();
        let body = serde_json::to_string(&SyncOptions {
            source: Some("codex".to_string()),
            ..Default::default()
        })?;
        let origin = format!("http://127.0.0.1:{}", addr.port());

        let (status, payload) = route_json_with_headers(
            addr,
            "POST",
            "/api/jobs",
            Some(body),
            &[("Origin", origin.as_str())],
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::OK,
            "same-origin loopback POST /api/jobs must succeed: {payload}"
        );
        assert!(payload["job_id"].is_string());

        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_returns_core_snapshot_when_behavior_sections_are_degraded()
    -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                event_count, updated_at
            )
            VALUES ('codex', 'gpt-5', '2026-05-01T00:00:00Z', 'project-a', 'Project A', NULL,
                    10, 0, 0, 0, 0, 10, 0.1, 0.1, 'static', 'static-v1',
                    1, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_turn(
                turn_key, source, session_id, source_path_hash, project_hash,
                primary_model, started_at, category, has_edits, retries,
                one_shot, call_count, input_tokens, cache_read_tokens,
                cache_creation_tokens, output_tokens, reasoning_output_tokens,
                total_tokens, created_at
            ) VALUES ('broken-turn', 'codex', 'session-a', 'path-a',
                'project-a', 'gpt-5', '2026-05-01T00:00:00Z', 'coding',
                1, 0, 1, 1, 10, 0, 0, 0, 0, 10, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute("DROP TABLE usage_turn", [])?;
        conn.execute(
            "UPDATE meta SET value = '999' WHERE key = 'schema_version'",
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(addr, "GET", "/api/dashboard", None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 10);
        assert_eq!(payload["activity"]["support"]["level"], "degraded");
        assert!(
            payload["activity"]["breakdown"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(payload["models"].as_array().unwrap().len() == 1);
        Ok(())
    }

    #[tokio::test]
    async fn api_logs_rejects_malformed_cursor() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;
        let (status, payload) =
            route_json(addr, "GET", "/api/logs?cursor=not-base64-json", None).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "invalid_cursor");
        Ok(())
    }

    #[tokio::test]
    async fn api_home_overview_compact_preserves_full_projection() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_event(SeedEvent {
            event_key: "codex:http-compact:1",
            event_at: "2026-04-01T23:30:00Z",
            hour_start: Some("2026-04-01T23:00:00Z"),
            project_hash: "project-a",
            session_id: Some("session-a"),
            input_tokens: 10,
            total_tokens: 10,
            cost_with_cache_usd: 0.1,
            ..Default::default()
        })?;
        fixture.seed_event(SeedEvent {
            event_key: "codex:http-compact:2",
            event_at: "2026-04-02T00:30:00Z",
            hour_start: Some("2026-04-02T00:00:00Z"),
            project_hash: "project-a",
            session_id: Some("session-a"),
            input_tokens: 20,
            total_tokens: 20,
            cost_with_cache_usd: 0.2,
            ..Default::default()
        })?;
        fixture.seed_event(SeedEvent {
            event_key: "claude:http-compact:excluded",
            source: "claude",
            model: "claude-sonnet-4",
            event_at: "2026-04-02T01:00:00Z",
            hour_start: Some("2026-04-02T01:00:00Z"),
            project_hash: "project-b",
            total_tokens: 100,
            cost_with_cache_usd: 1.0,
            ..Default::default()
        })?;
        let addr = serve(fixture.store().clone(), Some(0)).await?;
        let filter = "source=codex&model=gpt-5&project_hash=project-a&since=2026-04-02&until=2026-04-02&timezone=Asia%2FShanghai";

        let (full_status, full) =
            route_json(addr, "GET", &format!("/api/home_overview?{filter}"), None).await?;
        let (compact_status, compact) = route_json(
            addr,
            "GET",
            &format!("/api/home_overview?compact=true&{filter}"),
            None,
        )
        .await?;

        assert_eq!(full_status, StatusCode::OK);
        assert_eq!(compact_status, StatusCode::OK);
        let mut compact_summary = compact["summary"].clone();
        let mut full_summary = full["summary"].clone();
        for field in ["total_cost_usd", "cache_efficiency"] {
            let compact_value = compact_summary[field]
                .as_f64()
                .expect("compact floating summary field");
            let full_value = full_summary[field]
                .as_f64()
                .expect("full floating summary field");
            assert!(
                (compact_value - full_value).abs() <= 1e-9,
                "compact/full {field} delta exceeded 1e-9: compact={compact_value} full={full_value}"
            );
            compact_summary
                .as_object_mut()
                .expect("compact summary object")
                .remove(field);
            full_summary
                .as_object_mut()
                .expect("full summary object")
                .remove(field);
        }
        assert_eq!(compact_summary, full_summary);
        assert_eq!(compact["by_platform"], full["by_platform"]);
        assert_eq!(compact["summary"]["total_requests"], 2);
        assert_eq!(compact["summary"]["total_sessions"], 1);
        assert_eq!(compact["summary"]["total_tokens"], 30);
        assert_eq!(compact.as_object().expect("compact object").len(), 2);
        for field in ["series", "bootstrap", "archive", "last_updated"] {
            assert!(full.get(field).is_some(), "full response must keep {field}");
            assert!(
                compact.get(field).is_none(),
                "compact response omits {field}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn api_trends_daily_exposes_daily_cost_series() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                event_count, updated_at
            )
            VALUES ('codex', 'gpt-5', '2026-05-01T00:00:00Z', '', NULL, NULL,
                    10, 2, 0, 5, 1, 18, 0.25, 0.30, 'static', 'static-v1',
                    1, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) =
            route_json(addr, "GET", "/api/trends_daily?timezone=UTC", None).await?;
        assert_eq!(status, StatusCode::OK);
        let first = payload
            .as_array()
            .and_then(|rows| rows.first())
            .expect("trend row");
        assert_eq!(first["date"], "2026-05-01");
        assert_eq!(first["input_tokens"], 10);
        assert_eq!(first["cache_read_tokens"], 2);
        assert_eq!(first["cache_creation_tokens"], 0);
        assert_eq!(first["output_tokens"], 5);
        assert_eq!(first["total_tokens"], 18);
        assert_eq!(first["event_count"], 1);
        assert_eq!(first["cost_with_cache_usd"], 0.25);
        Ok(())
    }

    #[tokio::test]
    async fn api_trends_daily_groups_by_iana_timezone_with_dst_rules() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        for hour_start in [
            "2026-01-15T04:30:00Z",
            "2026-04-04T16:00:00Z",
            "2026-07-15T04:30:00Z",
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                    event_count, updated_at
                )
                VALUES ('codex', 'gpt-5', ?1, '', NULL, NULL,
                        10, 0, 0, 0, 0, 10, 0.1, 0.1, 'static', 'static-v1', 1, ?1)
                "#,
                [hour_start],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (shanghai_status, shanghai) = route_json(
            addr,
            "GET",
            "/api/trends_daily?timezone=Asia%2FShanghai",
            None,
        )
        .await?;
        assert_eq!(shanghai_status, StatusCode::OK);
        let shanghai_dates = shanghai
            .as_array()
            .expect("Shanghai trend rows")
            .iter()
            .map(|row| row["date"].as_str().expect("date"))
            .collect::<Vec<_>>();
        assert_eq!(shanghai_dates, ["2026-01-15", "2026-04-05", "2026-07-15"]);

        let (new_york_status, new_york) = route_json(
            addr,
            "GET",
            "/api/trends_daily?timezone=America%2FNew_York",
            None,
        )
        .await?;
        assert_eq!(new_york_status, StatusCode::OK);
        let new_york_dates = new_york
            .as_array()
            .expect("New York trend rows")
            .iter()
            .map(|row| row["date"].as_str().expect("date"))
            .collect::<Vec<_>>();
        assert_eq!(new_york_dates, ["2026-01-14", "2026-04-04", "2026-07-15"]);
        Ok(())
    }

    #[tokio::test]
    async fn api_trends_day_returns_labels_ascending_from_unordered_buckets() -> anyhow::Result<()>
    {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        let base = Utc::now() - ChronoDuration::hours(3);
        let expected_labels = [0, 1, 2].map(|offset| {
            (base + ChronoDuration::hours(offset)).to_rfc3339_opts(SecondsFormat::Secs, true)
        });
        for (hour_start, total_tokens) in [
            (&expected_labels[2], 30),
            (&expected_labels[0], 10),
            (&expected_labels[1], 20),
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    event_count, updated_at
                )
                VALUES ('codex', 'gpt-5', ?1, '', NULL, NULL,
                        ?2, 0, 0, 0, 0, ?2, 1, ?1)
                "#,
                rusqlite::params![hour_start, total_tokens],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(addr, "GET", "/api/trends?window=day", None).await?;
        assert_eq!(status, StatusCode::OK);
        let rows = payload.as_array().expect("trend array");
        let actual_labels = rows
            .iter()
            .map(|row| row["label"].as_str().expect("label").to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            actual_labels,
            vec![
                expected_labels[0].clone(),
                expected_labels[1].clone(),
                expected_labels[2].clone()
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn dashboard_apis_share_filter_query_parameters() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        for (source, model, hour_start, tokens, cost, project_hash) in [
            (
                "codex",
                "gpt-5",
                "2026-05-01T00:00:00Z",
                10,
                0.10,
                "project-a",
            ),
            (
                "claude",
                "sonnet",
                "2026-05-01T00:00:00Z",
                20,
                0.20,
                "project-b",
            ),
            (
                "codex",
                "gpt-5",
                "2026-05-03T00:00:00Z",
                30,
                0.30,
                "project-a",
            ),
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                    event_count, updated_at
                )
                VALUES (?1, ?2, ?3, ?6, ?6, NULL,
                        ?4, 0, 0, 0, 0, ?4,
                        ?5, ?5, 'static', 'static-v1',
                        1, ?3)
                "#,
                rusqlite::params![source, model, hour_start, tokens, cost, project_hash],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let filter = "source=codex&model=gpt-5&since=2026-05-02&until=2026-05-03&timezone=UTC";

        let (status, overview) =
            route_json(addr, "GET", &format!("/api/overview?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(overview["total"]["total_tokens"], 30);
        assert_eq!(overview["total_events"], 1);
        assert_eq!(overview["total_cost_usd"], 0.30);

        let (status, models) =
            route_json(addr, "GET", &format!("/api/models?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        let models = models.as_array().expect("models array");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["model"], "gpt-5");
        assert_eq!(models[0]["total_tokens"], 30);

        let (status, projects) =
            route_json(addr, "GET", &format!("/api/projects?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        let projects = projects.as_array().expect("projects array");
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0]["project_hash"], "project-a");

        let (status, costs) =
            route_json(addr, "GET", &format!("/api/costs?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        let costs = costs.as_array().expect("costs array");
        assert_eq!(costs.len(), 1);
        assert_eq!(costs[0]["source"], "codex");
        assert_eq!(costs[0]["estimated_cost_usd"], 0.30);
        Ok(())
    }

    #[tokio::test]
    async fn behavior_apis_return_activity_tools_and_snapshot_fields() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            )
            VALUES ('codex:behavior:web:multi-tool', 'codex', 'gpt-5',
                    '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z',
                    100, 0, 0, 50, 0, 150,
                    'project-a', 'Project A', NULL, 'path-a',
                    'session-a', NULL, 'path-a', '2026-05-01T00:00:00Z',
                    1.0, 1.0, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            )
            VALUES ('codex:behavior:web:non-tool', 'codex', 'gpt-5',
                    '2026-05-02T01:00:00Z', '2026-05-02T01:00:00Z',
                    80, 0, 0, 20, 0, 100,
                    'project-a', 'Project A', NULL, 'path-a',
                    'session-a', NULL, 'path-a', '2026-05-02T01:00:00Z',
                    0.25, 0.25, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                event_count, updated_at
            )
            VALUES ('codex', 'gpt-5', '2026-05-01T00:00:00Z', 'project-a', 'Project A', NULL,
                    180, 0, 0, 70, 0, 250, 1.25, 1.25, 'static', 'static-v1',
                    2, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_turn(
                turn_key, source, session_id, source_path_hash, project_hash,
                primary_model, started_at, category, has_edits, retries,
                one_shot, call_count, input_tokens, cache_read_tokens,
                cache_creation_tokens, output_tokens, reasoning_output_tokens,
                total_tokens, created_at
            ) VALUES ('turn:codex:behavior:web:multi-tool', 'codex', 'session-a', 'path-a',
                'project-a', 'gpt-5', '2026-05-01T00:00:00Z', 'coding',
                1, 0, 1, 1, 100, 0, 0, 50, 0, 150, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_turn(
                turn_key, source, session_id, source_path_hash, project_hash,
                primary_model, started_at, category, has_edits, retries,
                one_shot, call_count, input_tokens, cache_read_tokens,
                cache_creation_tokens, output_tokens, reasoning_output_tokens,
                total_tokens, created_at
            ) VALUES ('turn:codex:behavior:web:non-tool', 'codex', 'session-a', 'path-a',
                'project-a', 'gpt-5', '2026-05-01T01:00:00Z', 'coding',
                0, 0, 0, 1, 80, 0, 0, 20, 0, 100, '2026-05-01T01:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_tool_call(
                tool_call_key, turn_key, event_key, source, session_id,
                source_path_hash, project_hash, model, occurred_at, tool_name,
                tool_kind, mcp_server, mcp_tool, input_fingerprint, safe_preview, created_at
            ) VALUES ('tool:codex:behavior:web:edit', 'turn:codex:behavior:web:multi-tool',
                'codex:behavior:web:multi-tool', 'codex', 'session-a', 'path-a',
                'project-a', 'gpt-5', '2026-05-01T00:00:00Z', 'Edit', 'edit',
                NULL, NULL, 'fp-edit', 'Edit src/web/mod.rs', '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_tool_call(
                tool_call_key, turn_key, event_key, source, session_id,
                source_path_hash, project_hash, model, occurred_at, tool_name,
                tool_kind, mcp_server, mcp_tool, input_fingerprint, safe_preview, created_at
            ) VALUES ('tool:codex:behavior:web:read', 'turn:codex:behavior:web:multi-tool',
                'codex:behavior:web:multi-tool', 'codex', 'session-a', 'path-a',
                'project-a', 'gpt-5', '2026-05-01T00:00:00Z', 'Read', 'read',
                NULL, NULL, 'fp-read', 'Read src/web/mod.rs', '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let filter = "source=codex&model=gpt-5&timezone=UTC";

        let (status, activity) =
            route_json(addr, "GET", &format!("/api/activity?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(activity["support"]["supported"], true);
        assert_eq!(activity["breakdown"][0]["category"], "coding");
        assert_eq!(activity["breakdown"][0]["one_shot_rate"], 1.0);

        let (status, tools) =
            route_json(addr, "GET", &format!("/api/tools?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(tools["support"]["supported"], true);
        let tool_rows = tools["breakdown"].as_array().expect("tool rows");
        assert_eq!(tool_rows.len(), 3);
        let total_cost: f64 = tool_rows
            .iter()
            .map(|row| row["estimated_cost_usd"].as_f64().unwrap_or_default())
            .sum();
        assert!((total_cost - 1.25).abs() < f64::EPSILON);
        let edit = tool_rows
            .iter()
            .find(|row| row["tool_name"] == "Edit")
            .expect("edit row");
        assert_eq!(edit["tool_kind"], "edit");
        assert_eq!(edit["call_share"], 0.5);
        assert_eq!(edit["estimated_cost_usd"], 0.5);
        let non_tool = tool_rows
            .iter()
            .find(|row| row["tool_name"] == "(non-tool)")
            .expect("non-tool row");
        assert_eq!(non_tool["tool_kind"], "(non-tool)");
        assert_eq!(non_tool["calls"], 0);
        assert_eq!(non_tool["turn_count"], 1);
        assert_eq!(non_tool["estimated_cost_usd"], 0.25);

        let (status, dashboard) =
            route_json(addr, "GET", &format!("/api/dashboard?{filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(dashboard["activity"]["breakdown"][0]["category"], "coding");
        assert_eq!(
            dashboard["activity"]["breakdown"][0]["estimated_cost_usd"],
            1.25
        );
        assert_eq!(dashboard["tools"]["breakdown"].as_array().unwrap().len(), 3);

        let day_two_filter =
            "source=codex&model=gpt-5&since=2026-05-02&until=2026-05-02&timezone=UTC";
        let (status, tools_day_two) =
            route_json(addr, "GET", &format!("/api/tools?{day_two_filter}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        let day_two_rows = tools_day_two["breakdown"].as_array().expect("day two rows");
        assert_eq!(day_two_rows.len(), 1);
        assert_eq!(day_two_rows[0]["tool_name"], "(non-tool)");
        assert_eq!(day_two_rows[0]["estimated_cost_usd"], 0.25);
        Ok(())
    }

    #[tokio::test]
    async fn explorer_api_returns_grouped_rows_and_series() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            )
            VALUES ('codex:explorer:web:a', 'codex', 'gpt-5',
                    '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z',
                    120, 0, 0, 60, 0, 180,
                    'project-a', 'Project A', NULL, 'path-a',
                    'session-a', 'Session A', 'path-a', '2026-05-01T00:00:00Z',
                    1.0, 1.0, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            )
            VALUES ('codex:explorer:web:b', 'codex', 'gpt-5',
                    '2026-05-02T00:00:00Z', '2026-05-02T00:00:00Z',
                    90, 0, 0, 30, 0, 120,
                    'project-a', 'Project A', NULL, 'path-b',
                    'session-b', 'Session B', 'path-b', '2026-05-02T00:00:00Z',
                    0.6, 0.6, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        for (tool_call_key, event_key, session_id, occurred_at, tool_name, tool_kind) in [
            (
                "tool:explorer:web:read:a",
                "codex:explorer:web:a",
                "session-a",
                "2026-05-01T00:00:00Z",
                "Read",
                "read",
            ),
            (
                "tool:explorer:web:edit:a",
                "codex:explorer:web:a",
                "session-a",
                "2026-05-01T00:00:00Z",
                "Edit",
                "edit",
            ),
            (
                "tool:explorer:web:read:b",
                "codex:explorer:web:b",
                "session-b",
                "2026-05-02T00:00:00Z",
                "Read",
                "read",
            ),
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_tool_call(
                    tool_call_key, turn_key, event_key, source, session_id,
                    source_path_hash, project_hash, model, occurred_at, tool_name,
                    tool_kind, mcp_server, mcp_tool, input_fingerprint, safe_preview, created_at
                ) VALUES (?1, ?2, ?3, 'codex', ?4, ?4, 'project-a', 'gpt-5',
                    ?5, ?6, ?7, NULL, NULL, ?1, ?6, ?5)
                "#,
                rusqlite::params![
                    tool_call_key,
                    format!("turn:{event_key}"),
                    event_key,
                    session_id,
                    occurred_at,
                    tool_name,
                    tool_kind
                ],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/explorer?source=codex&metric=attributed_cost_usd&group_by=session&granularity=day&tool_name=Read&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["support"]["level"], "normalized");
        assert_eq!(payload["metric"], "attributed_cost_usd");
        assert_eq!(payload["group_by"], "session");
        assert_eq!(payload["totals"]["value"], 1.1);
        let rows = payload["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["key"], "session-b");
        assert_eq!(rows[0]["value"], 0.6);
        assert_eq!(rows[1]["key"], "session-a");
        assert_eq!(rows[1]["value"], 0.5);
        assert_eq!(payload["series"].as_array().expect("series").len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn explorer_api_rejects_invalid_metric_values() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(addr, "GET", "/api/explorer?metric=bogus", None).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "invalid_query");
        assert!(
            payload["error"]["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("unsupported metric"))
        );
        Ok(())
    }

    #[tokio::test]
    async fn explorer_api_rejects_invalid_granularity_group_by_and_token_type() -> anyhow::Result<()>
    {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;
        for (query, needle) in [
            ("granularity=bogus", "unsupported granularity"),
            ("group_by=bogus", "unsupported group_by"),
            ("token_type=bogus", "unsupported token_type"),
        ] {
            let (status, payload) =
                route_json(addr, "GET", &format!("/api/explorer?{query}"), None).await?;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(payload["error"]["code"], "invalid_query");
            assert!(
                payload["error"]["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains(needle)),
                "{query} detail={payload:?}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn diagnostics_forget_rejects_missing_and_unknown_source() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        let (status, payload) = route_json(
            addr,
            "POST",
            "/api/diagnostics/forget",
            Some(r#"{"file_path":"/tmp/usage.jsonl"}"#.to_string()),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "missing_source");

        let (status, payload) = route_json(
            addr,
            "POST",
            "/api/diagnostics/forget",
            Some(r#"{"file_path":"/tmp/usage.jsonl","source":"not-a-source"}"#.to_string()),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "unknown_source");

        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn static_assets_respond_while_behavior_api_is_scanning_large_table() -> anyhow::Result<()>
    {
        let (_temp, store) = make_store()?;
        {
            let conn = store.open_connection()?;
            let tx = conn.unchecked_transaction()?;
            for idx in 0..5_000 {
                tx.execute(
                    r#"
                    INSERT INTO usage_turn(
                        turn_key, source, session_id, source_path_hash, project_hash,
                        primary_model, started_at, category, has_edits, retries,
                        one_shot, call_count, input_tokens, cache_read_tokens,
                        cache_creation_tokens, output_tokens, reasoning_output_tokens,
                        total_tokens, created_at
                    ) VALUES (?1, 'codex', 'session-large', 'path-large',
                        'project-large', 'gpt-5', '2026-05-01T00:00:00Z', 'coding',
                        1, 0, 1, 1, 10, 0, 0, 5, 0, 15, '2026-05-01T00:00:00Z')
                    "#,
                    [format!("turn:large:{idx}")],
                )?;
            }
            tx.commit()?;
        }
        let addr = serve(store, Some(0)).await?;

        let api_addr = addr;
        let activity = tokio::spawn(async move {
            route_json(api_addr, "GET", "/api/activity?source=codex", None).await
        });
        let started = Instant::now();
        let (asset_status, asset_body) = route_text(addr, "GET", "/assets/app.js").await?;
        assert_eq!(asset_status, StatusCode::OK);
        assert!(asset_body.contains("llmusage dashboard"));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "asset response should not wait behind behavior query"
        );
        let (activity_status, payload) = activity.await??;
        assert_eq!(activity_status, StatusCode::OK);
        assert!(payload["support"]["supported"].as_bool().unwrap_or(false));
        Ok(())
    }

    #[tokio::test]
    async fn optimize_and_compare_apis_return_explicit_behavior_payloads() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        for (index, model, event_key, turn_key, tool_kind, tool_name, preview) in [
            (
                0,
                "gpt-5",
                "codex:behavior:compare:a",
                "turn:codex:behavior:compare:a",
                "edit",
                "Edit",
                "Edit src/lib.rs",
            ),
            (
                1,
                "sonnet",
                "codex:behavior:compare:b",
                "turn:codex:behavior:compare:b",
                "read",
                "Read",
                "Read node_modules/pkg/index.js",
            ),
            (
                2,
                "sonnet",
                "codex:behavior:compare:c",
                "turn:codex:behavior:compare:c",
                "read",
                "Read",
                "Read node_modules/pkg/index.js",
            ),
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_event(
                    event_key, source, model, event_at, hour_start,
                    input_tokens, cache_creation_tokens, cache_read_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    project_hash, project_label, project_ref, path_hash,
                    session_id, session_label, source_path_hash, created_at,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
                )
                VALUES (?1, 'codex', ?2,
                        '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z',
                        100, 0, 10, 50, 0, 160,
                        'project-a', 'Project A', NULL, 'path-a',
                        'session-a', NULL, 'path-a', '2026-05-01T00:00:00Z',
                        0.2, 0.2, 'static', 'static-v1', NULL)
                "#,
                rusqlite::params![event_key, model],
            )?;
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, provider_label, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                    event_count, updated_at
                )
                VALUES ('codex', '', ?1, '2026-05-01T00:00:00Z', 'project-a', 'Project A', NULL,
                        100, 10, 0, 50, 0, 160, 0.2, 0.2, 'static', 'static-v1',
                        1, '2026-05-01T00:00:00Z')
                ON CONFLICT(host_id, source, provider_label, model, hour_start, project_hash) DO UPDATE SET
                    input_tokens = input_tokens + excluded.input_tokens,
                    cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
                    output_tokens = output_tokens + excluded.output_tokens,
                    total_tokens = total_tokens + excluded.total_tokens,
                    cost_with_cache_usd = cost_with_cache_usd + excluded.cost_with_cache_usd,
                    cost_without_cache_usd = cost_without_cache_usd + excluded.cost_without_cache_usd,
                    event_count = event_count + excluded.event_count,
                    updated_at = excluded.updated_at
                "#,
                [model],
            )?;
            conn.execute(
                r#"
                INSERT INTO usage_turn(
                    turn_key, source, session_id, source_path_hash, project_hash,
                    primary_model, started_at, category, has_edits, retries,
                    one_shot, call_count, input_tokens, cache_read_tokens,
                    cache_creation_tokens, output_tokens, reasoning_output_tokens,
                    total_tokens, created_at
                ) VALUES (?1, 'codex', 'session-a', 'path-a',
                    'project-a', ?2, '2026-05-01T00:00:00Z', 'coding',
                    ?3, ?4, ?5, 1, 100, 10, 0, 50, 0, 160, '2026-05-01T00:00:00Z')
                "#,
                rusqlite::params![
                    turn_key,
                    model,
                    i64::from(index == 0),
                    i64::from(index == 1),
                    i64::from(index == 0)
                ],
            )?;
            conn.execute(
                r#"
                INSERT INTO usage_tool_call(
                    tool_call_key, turn_key, event_key, source, session_id,
                    source_path_hash, project_hash, model, occurred_at, tool_name,
                    tool_kind, mcp_server, mcp_tool, input_fingerprint, safe_preview, created_at
                ) VALUES (?1, ?2, ?3, 'codex', 'session-a', 'path-a',
                    'project-a', ?4, '2026-05-01T00:00:00Z', ?5, ?6,
                    NULL, NULL, 'fp-shared', ?7, '2026-05-01T00:00:00Z')
                "#,
                rusqlite::params![
                    format!("tool:behavior:compare:{index}"),
                    turn_key,
                    event_key,
                    model,
                    tool_name,
                    tool_kind,
                    preview
                ],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;

        let (status, optimize) =
            route_json(addr, "GET", "/api/optimize?source=codex&timezone=UTC", None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(optimize["support"]["supported"], true);
        assert!(
            optimize["findings"]
                .as_array()
                .expect("findings")
                .iter()
                .any(|finding| finding["id"] == "duplicate_reads" || finding["id"] == "junk_reads")
        );

        let (status, candidates) = route_json(
            addr,
            "GET",
            "/api/compare/models?source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(candidates.as_array().expect("candidates").len(), 2);

        let (status, compare) = route_json(
            addr,
            "GET",
            "/api/compare?source=codex&model_a=gpt-5&model_b=sonnet&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(compare["support"]["level"], "low_sample");
        assert!(
            compare["metrics"]
                .as_array()
                .expect("metrics")
                .iter()
                .any(|metric| metric["id"] == "one_shot_rate")
        );
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_returns_single_snapshot_with_filter() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        for (source, model, project_hash, project_label, tokens, cost) in [
            ("codex", "gpt-5", "project-a", "Project A", 10, 0.10),
            ("claude", "sonnet", "project-b", "Project B", 20, 0.20),
        ] {
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                    event_count, updated_at
                )
                VALUES (?1, ?2, ?3, ?4, ?5, NULL,
                        ?6, 0, 0, 0, 0, ?7,
                        ?8, ?9, 'static', 'static-v1',
                        1, ?3)
                "#,
                rusqlite::params![
                    source,
                    model,
                    "2026-05-01T00:00:00Z",
                    project_hash,
                    project_label,
                    tokens,
                    tokens,
                    cost,
                    cost
                ],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 10);
        assert_eq!(payload["models"][0]["model"], "gpt-5");
        assert_eq!(payload["sources"][0]["source"], "codex");
        assert_eq!(payload["projects"][0]["project_hash"], "project-a");
        assert_eq!(payload["costs"][0]["source"], "codex");
        assert!(payload["health"].is_object());
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_core_scope_omits_secondary_sections() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                event_count, updated_at
            )
            VALUES ('codex', 'gpt-5', '2026-05-01T00:00:00Z', 'project-a', 'Project A', NULL,
                    10, 0, 0, 0, 0, 10, 0.1, 0.1, 'static', 'static-v1',
                    1, '2026-05-01T00:00:00Z')
            "#,
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?scope=core&source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 10);
        assert!(payload["models"].as_array().expect("models").len() == 1);
        assert!(payload["health"].is_object());
        assert!(payload["activity"].is_null());
        assert!(payload["tools"].is_null());
        assert!(payload["optimize"].is_null());
        assert!(payload["explorer"].is_null());
        assert!(payload["compare"].is_null());
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_interactive_scope_is_lean_and_selected_window_only() -> anyhow::Result<()>
    {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        // This checks payload shape/scope; keep the bucket inside the window,
        // away from the live Local-date versus requested-UTC cutoff.
        let now = crate::util::bucket_start(Utc::now() - ChronoDuration::days(1));
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                event_count, updated_at
            )
            VALUES ('codex', 'gpt-5', ?1, 'project-a', 'Project A', NULL,
                    10, 0, 0, 0, 0, 10, 0.1, 0.1, 'static', 'static-v1',
                    1, ?1)
            "#,
            [&now],
        )?;
        let mut insert_cursor = conn.prepare(
            "INSERT INTO source_cursor(source, cursor_key, updated_at) VALUES ('codex', ?1, ?2)",
        )?;
        for index in 0..500 {
            insert_cursor.execute(rusqlite::params![format!("cursor-{index}"), &now])?;
        }
        drop(insert_cursor);
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?scope=interactive&range=7d&window=week&source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 10);
        assert_eq!(payload["health"]["cursor_count"], 500);
        assert!(payload["health"]["cursors"].is_null());
        assert!(payload["trends"].as_array().is_some());
        assert!(payload["day_trends"].is_null());
        assert!(payload["week_trends"].is_null());
        assert!(payload["activity"].is_null());
        assert!(payload["explorer"].is_null());
        assert!(
            serde_json::to_vec(&payload)?.len() <= 128 * 1024,
            "interactive payload must stay within the accepted 128 KiB boundary"
        );
        Ok(())
    }

    #[tokio::test]
    async fn long_statistics_windows_use_bounded_calendar_periods() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (key, at, tokens) in [
            ("a", "1750-02-23T12:00:00Z", 1),
            ("b", "1751-03-12T12:00:00Z", 2),
            ("c", "2050-04-03T12:00:00Z", 4),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: key,
                event_at: at,
                total_tokens: tokens,
                ..Default::default()
            })?;
        }
        let addr = serve(fixture.store().clone(), Some(0)).await?;
        for selection in ["range=all", "since=1750-01-01&until=2050-12-31"] {
            let (_, page) = route_json(addr,"GET",&format!("/api/dashboard?scope=interactive&{selection}&as_of=2050-12-31T00:00:00Z&timezone=UTC"),None).await?;
            assert_eq!(
                page["trends"],
                json!([
                    {"label":"1749–1751","total_tokens":3}, {"label":"2049–2051","total_tokens":4}
                ])
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn report_timezone_midnight_splits_half_hour_and_explicit_dates_include_the_last_day()
    -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (key, at, bucket, tokens) in [
            (
                "seven-start",
                "2026-03-02T18:15:00Z",
                "2026-03-02T18:00:00Z",
                1,
            ),
            (
                "previous",
                "2026-03-08T18:14:59Z",
                "2026-03-08T18:00:00Z",
                2,
            ),
            (
                "midnight",
                "2026-03-08T18:15:00+00:00",
                "2026-03-08T18:00:00Z",
                4,
            ),
            (
                "last",
                "2026-03-09T18:14:59.999Z",
                "2026-03-09T18:00:00Z",
                8,
            ),
            (
                "tomorrow",
                "2026-03-09T18:15:00Z",
                "2026-03-09T18:00:00Z",
                16,
            ),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: key,
                event_at: at,
                hour_start: Some(bucket),
                input_tokens: tokens,
                total_tokens: tokens,
                ..Default::default()
            })?;
        }
        let addr = serve(fixture.store().clone(), Some(0)).await?;
        let params = "as_of=2026-03-08T18:15:00Z&timezone=Asia/Kathmandu";
        for (selection, expected, keys) in [
            ("range=today", 12, vec!["last", "midnight"]),
            (
                "range=7d",
                15,
                vec!["last", "midnight", "previous", "seven-start"],
            ),
            ("range=rolling24h", 2, vec!["previous"]),
            (
                "since=2026-03-08&until=2026-03-09",
                14,
                vec!["last", "midnight", "previous"],
            ),
        ] {
            let (_, page) = route_json(
                addr,
                "GET",
                &format!("/api/dashboard?scope=interactive&{selection}&{params}"),
                None,
            )
            .await?;
            assert_eq!(page["overview"]["total"]["total_tokens"], expected);
            let (_, logs) = route_json(
                addr,
                "GET",
                &format!("/api/logs?{selection}&{params}"),
                None,
            )
            .await?;
            assert_eq!(
                logs["records"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["event_key"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                keys
            );
            if selection == "range=today" {
                assert_eq!(page["trends"][0]["label"], "2026-03-09T00:00:00+05:45");
                assert_eq!(page["trends"][1]["label"], "2026-03-09T23:00:00+05:45");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn rolling_statistics_match_exact_event_keys_across_fall_back_and_partial_buckets()
    -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (key, at, bucket, tokens) in [
            (
                "before",
                "2026-11-01T05:17:23.124999Z",
                "2026-11-01T05:00:00Z",
                1,
            ),
            (
                "start",
                "2026-11-01T05:17:23.125+00:00",
                "2026-11-01T05:00:00Z",
                2,
            ),
            ("first", "2026-11-01T05:45:00Z", "2026-11-01T05:30:00Z", 4),
            ("second", "2026-11-01T06:15:00Z", "2026-11-01T06:00:00Z", 8),
            (
                "whole-second",
                "2026-11-02T05:17:23Z",
                "2026-11-02T05:00:00Z",
                16,
            ),
            (
                "end",
                "2026-11-02T05:17:23.125Z",
                "2026-11-02T05:00:00Z",
                32,
            ),
            (
                "after",
                "2026-11-02T05:17:23.125001Z",
                "2026-11-02T05:00:00Z",
                64,
            ),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: key,
                event_at: at,
                hour_start: Some(bucket),
                total_tokens: tokens,
                input_tokens: tokens,
                session_id: Some("one"),
                ..Default::default()
            })?;
        }
        let local = serve(fixture.store().clone(), Some(0)).await?;
        let clock = "as_of=2026-11-02T05:17:23.125Z&timezone=America/New_York";
        let rolling = format!("range=rolling24h&{clock}");
        for (range, expect) in [
            ("rolling24h", 30),
            ("today", 112),
            ("1d", 127),
            ("day", 127),
            ("24h", 127),
        ] {
            let (status, page) = route_json(
                local,
                "GET",
                &format!("/api/dashboard?scope=interactive&range={range}&window=day&{clock}"),
                None,
            )
            .await?;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(page["overview"]["total"]["total_tokens"], expect);
            let bins = page["trends"].as_array().unwrap();
            assert_eq!(
                bins.iter()
                    .map(|row| row["total_tokens"].as_i64().unwrap())
                    .sum::<i64>(),
                expect
            );
            if range == "rolling24h" {
                let (_, usage) = route_json(
                    local,
                    "GET",
                    &format!("/api/dashboard?scope=usage&{rolling}&window=day"),
                    None,
                )
                .await?;
                assert_eq!(usage["resolved_range"], page["resolved_range"]);
                assert_eq!(
                    usage["resolved_range"]["rolling"],
                    json!(["2026-11-01T05:17:23.125Z", "2026-11-02T05:17:23.125Z"])
                );
                assert_eq!(usage["trends"], page["trends"]);
                assert_eq!(
                    bins.iter()
                        .map(|row| (&row["label"], &row["total_tokens"]))
                        .collect::<Vec<_>>(),
                    [
                        (&json!("2026-11-01T01:00:00-04:00"), &json!(6)),
                        (&json!("2026-11-01T01:00:00-05:00"), &json!(8)),
                        (&json!("2026-11-02T00:00:00-05:00"), &json!(16))
                    ]
                );
                assert_eq!(page["overview"]["last_24h"]["total_tokens"], 30);
                for section in ["models", "sources", "projects", "hosts", "costs"] {
                    assert_eq!(page[section][0]["total_tokens"], 30, "{section}");
                }
            }
        }
        let (_, logs) = route_json(
            local,
            "GET",
            &format!("/api/logs?{rolling}&since=2026-11-01&until=2026-11-01&include_total=true"),
            None,
        )
        .await?;
        assert_eq!(logs["total"], 3);
        assert_eq!(
            logs["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["event_key"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["second", "first", "start"]
        );
        let (_, sessions) =
            route_json(local, "GET", &format!("/api/sessions?{rolling}"), None).await?;
        assert_eq!(sessions["rows"][0]["total_tokens"], 30);
        let (_, home) = route_json(
            local,
            "GET",
            &format!("/api/home_overview?{rolling}&compact=true"),
            None,
        )
        .await?;
        assert_eq!(home["summary"]["total_tokens"], 30);
        for endpoint in ["heatmap", "hour_of_week", "trends_daily"] {
            let (_, rows) =
                route_json(local, "GET", &format!("/api/{endpoint}?{rolling}"), None).await?;
            assert_eq!(
                rows.as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["total_tokens"].as_i64().unwrap())
                    .sum::<i64>(),
                30,
                "{endpoint}"
            );
        }
        let (status, _) = route_json(local, "GET", "/api/dashboard?range=rolling24h", None).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let public = bind_server(
            fixture.store().clone(),
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::PublicReadOnly,
        )
        .await?;
        let (_, page) = route_json(
            public.addr(),
            "GET",
            &format!("/api/dashboard?{rolling}&window=day&project_hash=ignored"),
            None,
        )
        .await?;
        assert_eq!(page["overview"]["total"]["total_tokens"], 30);
        assert_eq!(page["models"][0]["total_tokens"], 30);
        assert_eq!(page["projects"], json!([]));
        public.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_applies_window_to_snapshot_sections() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        let stale =
            (Utc::now() - ChronoDuration::days(20)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let fresh =
            (Utc::now() - ChronoDuration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        for (hour_start, tokens, model) in [(&stale, 10, "old-model"), (&fresh, 40, "fresh-model")]
        {
            conn.execute(
                r#"
                INSERT INTO usage_bucket_30m(
                    source, model, hour_start, project_hash, project_label, project_ref,
                    input_tokens, cache_read_tokens, cache_creation_tokens,
                    output_tokens, reasoning_output_tokens, total_tokens,
                    cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                    event_count, updated_at
                )
                VALUES ('codex', ?3, ?1, ?3, ?3, NULL,
                        ?2, 0, 0, 0, 0, ?2,
                        ?2 * 0.01, ?2 * 0.01, 'static', 'static-v1',
                        1, ?1)
                "#,
                rusqlite::params![hour_start, tokens, model],
            )?;
        }
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?window=day&source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 40);
        assert_eq!(payload["models"].as_array().expect("models").len(), 1);
        assert_eq!(payload["models"][0]["model"], "fresh-model");
        assert_eq!(payload["costs"][0]["model"], "fresh-model");

        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?window=all&range=1d&source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["overview"]["total"]["total_tokens"], 40);
        assert_eq!(payload["models"].as_array().expect("models").len(), 1);
        assert_eq!(payload["models"][0]["model"], "fresh-model");
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_embeds_archive_diagnostics_for_insights() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO source_file(source, file_path, state, last_seen_at, last_state_change_at)
            VALUES ('codex', ?1, 'missing', NULL, '2026-05-01T00:00:00Z')
            "#,
            [r"D:\missing\codex.jsonl"],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            )
            VALUES ('codex:event:diagnostics', 'codex', 'gpt-5',
                    '2026-05-01T00:00:00Z', '2026-05-01T00:00:00Z',
                    10, 0, 0, 0, 0, 10,
                    'project-a', 'Project A', NULL, 'path-a',
                    NULL, NULL, NULL, '2026-05-01T00:00:00Z',
                    0.1, 0.1, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                event_count, updated_at
            ) VALUES (
                'codex', 'gpt-5', '2026-05-01T00:00:00Z',
                10, 0, 0, 0, 0, 10, 1, '2026-05-01T00:00:00Z'
            )
            "#,
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(addr, "GET", "/api/dashboard", None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["diagnostics"]["by_source"][0]["source"], "codex");
        assert_eq!(
            payload["diagnostics"]["by_source"][0]["missing_file_count"],
            1
        );
        assert_eq!(
            payload["diagnostics"]["by_source"][0]["protected_event_count"],
            1
        );
        assert_eq!(
            payload["diagnostics"]["by_source"][0]["lossy_rebuild_risk"],
            true
        );
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_embeds_sync_command_center_contract() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO source_sync_status(
                source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at
            ) VALUES
                ('codex', 2, 1, 2048, 7, 0, 5, 42, 10, 4, 0, '2026-05-29T00:01:00Z'),
                ('claude', 1, 0, 1024, 0, 0, 0, 11, 3, 1, 0, '2026-05-29T00:02:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO source_file(source, file_path, state, last_seen_at, last_state_change_at)
            VALUES ('codex', ?1, 'missing', NULL, '2026-05-29T00:00:00Z')
            "#,
            [r"D:\missing\codex.jsonl"],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            ) VALUES ('codex:event:sync-center', 'codex', 'gpt-5',
                '2026-05-29T00:00:00Z', '2026-05-29T00:00:00Z',
                10, 0, 0, 0, 0, 10,
                'project-a', 'Project A', NULL, 'path-a',
                NULL, NULL, NULL, '2026-05-29T00:00:00Z',
                0.1, 0.1, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_bucket_30m(
                source, model, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                event_count, updated_at
            ) VALUES (
                'codex', 'gpt-5', '2026-05-29T00:00:00Z',
                10, 0, 0, 0, 0, 10, 1, '2026-05-29T00:00:00Z'
            )
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO run_log(command, status, summary, error, started_at, finished_at, duration_ms)
            VALUES ('sync', 'success', 'human summary that must not be parsed', NULL,
                    '2026-05-29T00:00:00Z', '2026-05-29T00:03:00Z', 180000)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO run_log(command, status, summary, error, started_at, finished_at, duration_ms)
            VALUES ('sync', 'failed', 'failed human summary that must not be parsed', ?1,
                    '2026-05-29T00:04:00Z', '2026-05-29T00:05:00Z', 60000)
            "#,
            [r"failed while reading D:\Users\alice\.llmusage\secret.jsonl: raw token abc123"],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);

        let center = &payload["sync_command_center"];
        assert_eq!(center["mode"], "live");
        assert_eq!(center["tone"], "warn");
        assert_eq!(center["safety"]["ordinary_sync_safe"], true);
        assert_eq!(center["safety"]["lossy_rebuild_risk"], true);
        assert_eq!(center["safety"]["risk_sources"][0], "codex");
        assert_eq!(center["safety"]["risk_details"][0]["source"], "codex");
        assert_eq!(center["safety"]["risk_details"][0]["missing_file_count"], 1);
        assert_eq!(
            center["safety"]["risk_details"][0]["protected_event_count"],
            1
        );
        assert_eq!(center["headline_key"], "syncCenter.headline.failed");
        assert_eq!(center["reason_key"], "syncCenter.reason.lastRunFailed");
        assert_eq!(center["last_run"]["status"], "failed");
        assert_eq!(center["last_run"]["finished_at"], "2026-05-29T00:05:00Z");
        assert_eq!(
            center["last_run"]["error_key"],
            "syncCenter.reason.lastRunFailed"
        );
        assert!(center["last_run"].get("error").is_none());
        assert!(center["last_run"].get("summary").is_none());
        let last_run_text = serde_json::to_string(&center["last_run"])?;
        assert!(!last_run_text.contains("D:\\Users\\alice"));
        assert!(!last_run_text.contains("secret.jsonl"));
        assert!(!last_run_text.contains("abc123"));
        assert_eq!(center["metrics"]["inserted_delta"], 5);
        assert_eq!(center["metrics"]["stored_events"], 42);
        assert_eq!(center["sources"][0]["source"], "codex");
        assert_eq!(center["sources"][0]["events_inserted"], 5);
        assert_eq!(center["sources"][0]["malformed_lines"], 0);
        assert_eq!(center["sources"][0]["oversized_lines"], 0);
        assert_eq!(center["sources"][0]["skipped_lines"], 0);
        assert_eq!(center["sources"][0]["accounting_anomaly_lines"], 0);
        assert!(center["sources"][0].get("samples").is_none());
        assert!(center["sources"][0]["share"].as_f64().unwrap() > 0.0);
        assert!(center["sources"][0].get("last_error").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn api_dashboard_sync_command_center_filters_rebuild_risk_by_source() -> anyhow::Result<()>
    {
        let (_temp, store) = make_store()?;
        let conn = store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO source_sync_status(
                source, files_processed, changed_files, bytes_scanned,
                events_seen, events_replayed, events_inserted, stored_events,
                parse_ms, write_ms, lock_wait_ms, updated_at
            ) VALUES
                ('codex', 1, 1, 2048, 3, 0, 3, 30, 10, 4, 0, '2026-05-29T00:01:00Z'),
                ('claude', 1, 0, 1024, 1, 0, 1, 10, 3, 1, 0, '2026-05-29T00:02:00Z')
            "#,
            [],
        )?;
        conn.execute(
            r#"
            INSERT INTO source_file(source, file_path, state, last_seen_at, last_state_change_at)
            VALUES ('claude', ?1, 'missing', NULL, '2026-05-29T00:00:00Z')
            "#,
            [r"D:\missing\claude.jsonl"],
        )?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate
            ) VALUES
                ('codex:event:sync-center-filter', 'codex', 'gpt-5',
                    '2026-05-29T00:00:00Z', '2026-05-29T00:00:00Z',
                    10, 0, 0, 0, 0, 10,
                    'project-a', 'Project A', NULL, 'path-a',
                    NULL, NULL, NULL, '2026-05-29T00:00:00Z',
                    0.1, 0.1, 'static', 'static-v1', NULL),
                ('claude:event:sync-center-filter-risk', 'claude', 'claude-sonnet',
                    '2026-05-29T00:00:00Z', '2026-05-29T00:00:00Z',
                    20, 0, 0, 0, 0, 20,
                    'project-b', 'Project B', NULL, 'path-b',
                    NULL, NULL, NULL, '2026-05-29T00:00:00Z',
                    0.2, 0.2, 'static', 'static-v1', NULL)
            "#,
            [],
        )?;
        drop(conn);

        let addr = serve(store, Some(0)).await?;
        let (status, payload) = route_json(
            addr,
            "GET",
            "/api/dashboard?source=codex&timezone=UTC",
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);

        let center = &payload["sync_command_center"];
        assert_eq!(center["safety"]["lossy_rebuild_risk"], false);
        assert!(
            center["safety"]["risk_sources"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let sources = center["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["source"], "codex");
        Ok(())
    }

    #[tokio::test]
    async fn ordinary_web_job_uses_shared_policy_while_explicit_api_source_is_one_shot()
    -> anyhow::Result<()> {
        let (temp, store) = make_store()?;
        let _env = EnvGuard::set([
            ("HOME", temp.path().to_string_lossy().into_owned()),
            ("USERPROFILE", temp.path().to_string_lossy().into_owned()),
            ("CODEX_HOME", temp.path().to_string_lossy().into_owned()),
            ("LLMUSAGE_PRICING_REFRESH", "off".into()),
        ]);
        let file = store.paths.root_dir.join("sync-policy.json");
        let off = include_str!("../../tests/fixtures/policy/all-disabled.json");
        fs::write(&file, off)?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();
        for (request, expected) in [("{}", 0), (r#"{"source":"codex"}"#, 1), ("{}", 0)] {
            let (status, start) =
                route_json(addr, "POST", "/api/jobs", Some(request.into())).await?;
            assert_eq!(status, StatusCode::OK);
            let url = format!("/api/jobs/{}", start["job_id"].as_str().unwrap());
            let last = tokio::time::timeout(std::time::Duration::from_secs(20), async {
                loop {
                    let (_, job) = route_json(addr, "GET", &url, None).await.unwrap();
                    if job["finished_at"].is_string() {
                        break job;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
            })
            .await?;
            assert_eq!(last["status"], "completed", "{last}");
            assert!(
                last["summary"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("sources={expected}")),
                "{last}"
            );
        }
        assert_eq!(fs::read_to_string(file)?, off);
        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn api_jobs_start_get_cancel_and_not_found() -> anyhow::Result<()> {
        let (temp, store) = make_store()?;
        let home = temp.path().join("home");
        let codex_home = temp.path().join("codex-home");
        fs::create_dir_all(&home)?;
        fs::create_dir_all(codex_home.join("sessions"))?;
        let _env = EnvGuard::set([
            ("HOME", home.to_string_lossy().to_string()),
            ("USERPROFILE", home.to_string_lossy().to_string()),
            ("CODEX_HOME", codex_home.to_string_lossy().to_string()),
        ]);
        let addr = serve(store, Some(0)).await?;

        let body = serde_json::to_string(&SyncOptions {
            source: Some("codex".to_string()),
            ..Default::default()
        })?;
        let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
        assert_eq!(status, StatusCode::OK);
        let job_id = payload["job_id"]
            .as_str()
            .expect("job_id string")
            .to_string();
        assert_eq!(payload["snapshot"]["job_id"], job_id);
        assert!(payload["snapshot"]["status"].is_string());

        let (status, snapshot) =
            route_json(addr, "GET", &format!("/api/jobs/{job_id}"), None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(snapshot["job_id"], job_id);

        let (status, cancelled) = route_json(
            addr,
            "POST",
            &format!("/api/jobs/{job_id}/cancel"),
            Some("{}".into()),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cancelled["ok"], true);
        assert_eq!(cancelled["snapshot"]["job_id"], job_id);

        let (status, missing_get) = route_json(addr, "GET", "/api/jobs/missing-job", None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing_get["error"]["code"], "job_not_found");

        let (status, missing_cancel) = route_json(
            addr,
            "POST",
            "/api/jobs/missing-job/cancel",
            Some("{}".into()),
        )
        .await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing_cancel["error"]["code"], "job_not_found");
        Ok(())
    }

    #[tokio::test]
    async fn asset_response_sets_etag_and_revalidates() -> anyhow::Result<()> {
        let asset = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset");

        let response = asset.as_response(&HeaderMap::new());
        assert_eq!(response.status(), StatusCode::OK);
        let etag = response
            .headers()
            .get(header::ETAG)
            .and_then(|value| value.to_str().ok())
            .expect("ETag header")
            .to_string();
        assert!(etag.starts_with('"') && etag.ends_with('"'));
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-cache")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some(asset.content_type)
        );
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        assert_eq!(body.as_ref(), asset.body.as_bytes());

        // ETag 在进程内稳定，且不同资源互不相同。
        let second = asset.as_response(&HeaderMap::new());
        assert_eq!(
            second
                .headers()
                .get(header::ETAG)
                .and_then(|value| value.to_str().ok()),
            Some(etag.as_str())
        );
        let other = asset_manifest()
            .iter()
            .find(|asset| asset.path == "components.css")
            .expect("components.css asset")
            .as_response(&HeaderMap::new());
        assert_ne!(
            other
                .headers()
                .get(header::ETAG)
                .and_then(|value| value.to_str().ok()),
            Some(etag.as_str())
        );

        // If-None-Match 命中（精确 / 弱校验 / 列表）返回 304 空 body。
        for candidate in [
            etag.clone(),
            format!("W/{etag}"),
            format!("\"0000000000000000\", {etag}"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&candidate)?);
            let response = asset.as_response(&headers);
            assert_eq!(response.status(), StatusCode::NOT_MODIFIED, "{candidate}");
            assert_eq!(
                response
                    .headers()
                    .get(header::ETAG)
                    .and_then(|value| value.to_str().ok()),
                Some(etag.as_str())
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-cache")
            );
            let body = to_bytes(response.into_body(), usize::MAX).await?;
            assert!(body.is_empty(), "{candidate}");
        }

        // 未命中时回退到 200 全量响应。
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("\"0000000000000000\""),
        );
        let response = asset.as_response(&headers);
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        assert_eq!(body.as_ref(), asset.body.as_bytes());
        Ok(())
    }

    #[tokio::test]
    async fn agent_logo_assets_are_served_with_svg_mime_and_etag() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;
        let paths = [
            "codex.svg",
            "claude.svg",
            "opencode.svg",
            "antigravity.svg",
            "antigravity_ide.svg",
            "antigravity_app.svg",
            "kimi_code.svg",
            "pi.svg",
            "omp.svg",
            "cindy.svg",
            "grok.svg",
            "zcode.svg",
            "deepseek_harness.svg",
            "fallback.svg",
        ];

        for file_name in paths {
            let route = format!("/assets/agent-logos/{file_name}");
            let (status, head, body) = route_bytes(addr, &route, &[]).await?;
            assert_eq!(status, StatusCode::OK, "{route}");
            assert_eq!(
                response_header(&head, "content-type"),
                Some("image/svg+xml")
            );
            assert_eq!(response_header(&head, "cache-control"), Some("no-cache"));
            let etag = response_header(&head, "etag").expect("logo ETag");
            assert!(!body.is_empty(), "{route}");

            let (status, head, body) =
                route_bytes(addr, &route, &[("If-None-Match", etag)]).await?;
            assert_eq!(status, StatusCode::NOT_MODIFIED, "{route}");
            assert_eq!(response_header(&head, "etag"), Some(etag));
            assert!(body.is_empty(), "{route}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn served_assets_support_etag_revalidation() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;

        let (status, head, body) = route_bytes(addr, "/assets/app.js", &[]).await?;
        assert_eq!(status, StatusCode::OK);
        let etag = response_header(&head, "etag")
            .expect("ETag header")
            .to_string();
        assert_eq!(response_header(&head, "cache-control"), Some("no-cache"));
        let expected = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;
        assert_eq!(body, expected.as_bytes());

        let (status, head, body) =
            route_bytes(addr, "/assets/app.js", &[("If-None-Match", &etag)]).await?;
        assert_eq!(status, StatusCode::NOT_MODIFIED);
        assert_eq!(response_header(&head, "etag"), Some(etag.as_str()));
        assert!(body.is_empty());

        let (status, _, body) = route_bytes(
            addr,
            "/assets/app.js",
            &[("If-None-Match", "\"0000000000000000\"")],
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, expected.as_bytes());
        Ok(())
    }

    #[tokio::test]
    async fn render_key_asset_is_registered_and_served_without_blocked_alias() -> anyhow::Result<()>
    {
        let expected = asset_manifest()
            .iter()
            .find(|asset| asset.path == "data/render-key.js")
            .expect("render-key.js asset")
            .body;
        assert!(
            asset_manifest()
                .iter()
                .all(|asset| !asset.path.contains("fingerprint"))
        );

        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;
        let (status, _, body) = route_bytes(addr, "/assets/data/render-key.js", &[]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, expected.as_bytes());

        let (status, _, _) = route_bytes(addr, "/assets/data/fingerprint.js", &[]).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        Ok(())
    }

    #[tokio::test]
    async fn served_assets_and_api_negotiate_compression() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;

        let app_js = asset_manifest()
            .iter()
            .find(|asset| asset.path == "app.js")
            .expect("app.js asset")
            .body;

        // 不带 Accept-Encoding：原文直出，无 Content-Encoding。
        let (status, head, identity) = route_bytes(addr, "/assets/app.js", &[]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), None);
        assert_eq!(identity, app_js.as_bytes());

        // gzip 协商：带 Content-Encoding，gzip magic，且体积更小。
        let (status, head, gzipped) =
            route_bytes(addr, "/assets/app.js", &[("Accept-Encoding", "gzip")]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), Some("gzip"));
        assert_eq!(&gzipped[..2], &[0x1f, 0x8b]);
        assert!(gzipped.len() < identity.len());

        // br 协商同理（brotli 无 magic，只校验协商与体积）。
        let (status, head, brotli) =
            route_bytes(addr, "/assets/app.js", &[("Accept-Encoding", "br")]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), Some("br"));
        assert!(brotli.len() < identity.len());

        // 客户端显式拒绝 gzip 时保持 identity。
        let (status, head, plain) =
            route_bytes(addr, "/assets/app.js", &[("Accept-Encoding", "gzip;q=0")]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), None);
        assert_eq!(plain, app_js.as_bytes());

        // JSON API 同样参与压缩协商，但不新增缓存头。
        let (status, head, _) =
            route_bytes(addr, "/api/dashboard", &[("Accept-Encoding", "gzip")]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), Some("gzip"));
        let (status, head, _) = route_bytes(addr, "/api/dashboard", &[]).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response_header(&head, "content-encoding"), None);
        assert_eq!(response_header(&head, "cache-control"), None);
        assert_eq!(response_header(&head, "etag"), None);
        Ok(())
    }

    #[tokio::test]
    async fn served_index_body_is_stable_across_requests() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let addr = serve(store, Some(0)).await?;

        let (first_status, first) = route_text(addr, "GET", "/").await?;
        let (second_status, second) = route_text(addr, "GET", "/").await?;
        assert_eq!(first_status, StatusCode::OK);
        assert_eq!(second_status, StatusCode::OK);
        assert_eq!(first, second);
        assert!(first.contains("data-mode=\"live\""));
        Ok(())
    }

    /// Times one full dashboard request with generous measurement timeouts.
    async fn timed_full_request(addr: SocketAddr) -> anyhow::Result<(StatusCode, Duration)> {
        let started = Instant::now();
        let raw = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(Duration::from_secs(60)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            stream.write_all(
                format!(
                    "GET /api/dashboard?scope=full HTTP/1.1\r\n\
                     Host: {addr}\r\n\
                     Accept: application/json\r\n\
                     Connection: close\r\n\r\n"
                )
                .as_bytes(),
            )?;
            let mut raw = String::new();
            stream.read_to_string(&mut raw)?;
            Ok::<_, anyhow::Error>(raw)
        })
        .await??;
        let elapsed = started.elapsed();
        let status_code = raw
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| anyhow::anyhow!("invalid response: {raw:?}"))?;
        Ok((StatusCode::from_u16(status_code)?, elapsed))
    }

    /// Measurement-only baseline for two concurrent full dashboard requests.
    /// Run explicitly: `cargo test --lib measure_stress_double_full_concurrency -- --ignored --nocapture --test-threads=1`
    #[tokio::test]
    #[ignore = "measurement test; run explicitly for baseline/after reports"]
    async fn measure_stress_double_full_concurrency() -> anyhow::Result<()> {
        let fixture = crate::testing::Fixture::new()?;
        fixture.seed_stress_dashboard(4_000, 1_000, 25)?;
        let addr = serve(fixture.store().clone(), Some(0)).await?;

        let (single_status, single_elapsed) = timed_full_request(addr).await?;
        eprintln!("single full status={single_status} elapsed={single_elapsed:?}");
        assert_eq!(single_status, StatusCode::OK);

        let pair_started = Instant::now();
        let (first, second) = tokio::join!(timed_full_request(addr), timed_full_request(addr));
        let pair_wall = pair_started.elapsed();
        let (first_status, first_elapsed) = first?;
        let (second_status, second_elapsed) = second?;
        eprintln!("concurrent full A status={first_status} elapsed={first_elapsed:?}");
        eprintln!("concurrent full B status={second_status} elapsed={second_elapsed:?}");
        eprintln!("concurrent pair wall={pair_wall:?}");
        Ok(())
    }

    struct EnvGuard {
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl EnvGuard {
        fn set(values: impl IntoIterator<Item = (&'static str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in values {
                saved.push((key, std::env::var_os(key)));
                unsafe { std::env::set_var(key, value) };
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..).rev() {
                unsafe {
                    if let Some(value) = value {
                        std::env::set_var(key, value);
                    } else {
                        std::env::remove_var(key);
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn api_jobs_start_rejects_unknown_source() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        let body = serde_json::to_string(&SyncOptions {
            source: Some("not_a_real_source".to_string()),
            ..Default::default()
        })?;
        let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "unknown_source");

        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn api_jobs_start_rejects_invalid_recent_days() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        // recent_days = 0 must be rejected
        let body = serde_json::to_string(&SyncOptions {
            recent_days: Some(0),
            ..Default::default()
        })?;
        let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "invalid_recent_days");

        // recent_days = 3651 must be rejected
        let body = serde_json::to_string(&SyncOptions {
            recent_days: Some(3651),
            ..Default::default()
        })?;
        let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(payload["error"]["code"], "invalid_recent_days");

        server.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn api_jobs_start_rejects_invalid_parallelism() -> anyhow::Result<()> {
        let (_temp, store) = make_store()?;
        let server = bind_server(
            store,
            Some(0),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            WriteExposure::LocalOnly,
        )
        .await?;
        let addr = server.addr();

        for parallelism in [0, crate::sync::MAX_SYNC_PARALLELISM + 1] {
            let body = serde_json::to_string(&SyncOptions {
                parallelism: Some(parallelism),
                ..Default::default()
            })?;
            let (status, payload) = route_json(addr, "POST", "/api/jobs", Some(body)).await?;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(payload["error"]["code"], "invalid_parallelism");
        }

        server.shutdown().await?;
        Ok(())
    }
}
