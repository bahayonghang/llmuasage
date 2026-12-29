use super::*;

#[cfg(test)]
use std::cell::{Cell, RefCell};

#[cfg(test)]
thread_local! {
    static SNAPSHOT_SECTION_BARRIER: RefCell<Option<Box<dyn FnMut() + 'static>>> =
        const { RefCell::new(None) };
    static SNAPSHOT_FAIL_NEXT: Cell<bool> = const { Cell::new(false) };
    static SNAPSHOT_INTERRUPT_NEXT: Cell<bool> = const { Cell::new(false) };
}

/// Full snapshot embedded into exported HTML bundles.
#[derive(Debug, Clone, Serialize)]
pub struct DashboardSnapshot {
    /// Headline overview metrics.
    pub overview: OverviewPayload,
    /// Structured top-of-page sync safety and latest-run summary.
    pub sync_command_center: SyncCommandCenterPayload,
    /// Last 24 hours trend series.
    pub day_trends: Vec<TrendPoint>,
    /// Last 7 days trend series.
    pub week_trends: Vec<TrendPoint>,
    /// Last 30 days trend series.
    pub month_trends: Vec<TrendPoint>,
    /// Lifetime/month-grouped trend series.
    pub all_trends: Vec<TrendPoint>,
    /// Per-model breakdown table.
    pub models: Vec<ModelBreakdown>,
    /// Per-source breakdown table.
    pub sources: Vec<SourceBreakdown>,
    /// Per-host breakdown table.
    pub hosts: Vec<HostBreakdown>,
    /// Per-project ranking table.
    pub projects: Vec<ProjectBreakdown>,
    /// Per-source/model cost estimate table.
    pub costs: Vec<CostLine>,
    /// Behavior activity categories. Empty with `support.supported=false` when
    /// the database has no normalized turn facts for the current filter.
    pub activity: ActivityPayload,
    /// Tool/action breakdowns. Empty with `support.supported=false` when the
    /// database has no normalized tool facts for the current filter.
    pub tools: ToolsPayload,
    /// Read-only behavior optimization findings. Empty/degraded when behavior
    /// facts are unavailable.
    pub optimize: OptimizePayload,
    /// Default model comparison payload. If fewer than two models are present
    /// it carries candidates plus an explicit warning.
    pub compare: ModelComparePayload,
    /// Default Usage analysis slice captured for live dashboard bootstrap and
    /// static HTML exports.
    pub explorer: ExplorerPayload,
    /// Integration/cursor/run health payload.
    pub health: HealthPayload,
    /// Archive/source-file diagnostics plus recent failed run records.
    pub diagnostics: DiagnosticsPayload,
    /// Compact home overview data used by the summary card row.
    pub home_overview: Option<HomeOverviewSnapshot>,
    /// Calendar activity for the most recent 366 days.
    pub heatmap: Option<Vec<HeatmapPoint>>,
    /// Per-day token breakdown used by the stacked daily chart.
    pub trends_daily: Option<Vec<DailyTrendPoint>>,
    /// Top sessions ranked by total tokens for offline analytics.
    pub top_sessions: Option<Vec<TopSessionRow>>,
    /// Local-time 7x24 activity grid for offline analytics.
    pub hour_of_week: Option<Vec<HourOfWeekCell>>,
}

/// Snapshot-only projection of [`HomeOverviewPayload`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeOverviewSnapshot {
    pub summary: HomeOverviewSummary,
    pub by_platform: BTreeMap<String, HomeOverviewPlatformStats>,
}

/// Dashboard snapshot core sections that must stay responsive even when
/// behavior analytics degrades.
#[derive(Debug, Clone, Serialize)]
pub struct DashboardCoreSnapshot {
    /// Top-level totals and recent status.
    pub overview: OverviewPayload,
    /// Structured top-of-page sync safety and latest-run summary.
    pub sync_command_center: SyncCommandCenterPayload,
    /// 24h-style trend rows.
    pub day_trends: Vec<TrendPoint>,
    /// 7d-style trend rows.
    pub week_trends: Vec<TrendPoint>,
    /// 30d-style trend rows.
    pub month_trends: Vec<TrendPoint>,
    /// All-time trend rows.
    pub all_trends: Vec<TrendPoint>,
    /// Per-model cost/token table.
    pub models: Vec<ModelBreakdown>,
    /// Per-source cost/token table.
    pub sources: Vec<SourceBreakdown>,
    /// Per-host cost/token table.
    pub hosts: Vec<HostBreakdown>,
    /// Per-project cost/token table.
    pub projects: Vec<ProjectBreakdown>,
    /// Per-source/model cost estimate table.
    pub costs: Vec<CostLine>,
    /// Integration/cursor/run health payload.
    pub health: HealthPayload,
    /// Archive/source-file diagnostics plus recent failed run records.
    pub diagnostics: DiagnosticsPayload,
}

/// Usage-only sections shared by the local statistics pages.
#[derive(Debug, Clone, Serialize)]
pub struct DashboardUsageSnapshot {
    pub overview: OverviewPayload,
    pub trends: Vec<TrendPoint>,
    pub models: Vec<ModelBreakdown>,
    pub sources: Vec<SourceBreakdown>,
    pub hosts: Vec<HostBreakdown>,
    pub projects: Vec<ProjectBreakdown>,
    pub costs: Vec<CostLine>,
}

/// Lean live-dashboard projection for one selected time range.
#[derive(Debug, Clone, Serialize)]
pub struct DashboardInteractiveSnapshot {
    pub overview: OverviewPayload,
    pub sync_command_center: SyncCommandCenterPayload,
    pub trends: Vec<TrendPoint>,
    pub models: Vec<ModelBreakdown>,
    pub sources: Vec<SourceBreakdown>,
    pub hosts: Vec<HostBreakdown>,
    pub projects: Vec<ProjectBreakdown>,
    pub costs: Vec<CostLine>,
    pub health: HealthSummaryPayload,
    pub diagnostics: DiagnosticsPayload,
}

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_RECORD_OPEN: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

/// A single dashboard connection paired with its original observer. Existing
/// selections, cursors and details must continue using their original revision.
pub struct RecordFirstRead<'a> {
    dashboard: Dashboard,
    observer: &'a crate::store::UsageRevisionObserver,
    pin: crate::store::DatabaseFence,
}

impl RecordFirstRead<'_> {
    /// Cancel the query on this connection only.
    pub fn interrupt_handle(&self) -> rusqlite::InterruptHandle {
        self.dashboard.interrupt_handle()
    }

    /// Exact totals, rows and their token from one committed SQLite snapshot.
    /// If a write raced the first read or the database changed, discard this
    /// attempt and obtain a new reader with the original deadline.
    pub fn read(
        self,
        filter: &QueryFilter,
        scope: &RecordScope,
        page_size: u32,
    ) -> Result<Option<(StatisticsSummary, LogsPage, String)>> {
        let reader = &self.dashboard;
        let result = reader.with_read_snapshot(|| {
            // BEGIN DEFERRED only pins a snapshot on its first read. Check
            // the exact revision across that operation, not the later scan.
            if crate::store::read_usage_revision(&reader.conn)? != self.pin.logical
                || self
                    .observer
                    .follow_fence(&reader.store, &self.pin)?
                    .is_none_or(|now| now.revision != self.pin.revision)
            {
                return Ok(None);
            }
            let summary = reader.record_summary(filter, scope)?;
            #[cfg(test)]
            reader.fire_snapshot_section_hooks()?;
            let logs = reader.record_logs(
                &LogsQuery {
                    filter: filter.clone(),
                    page_size,
                    ..LogsQuery::default()
                },
                scope,
            )?;
            Ok(Some((summary, logs, self.pin.revision.clone())))
        })?;
        if self
            .observer
            .follow_fence(&reader.store, &self.pin)?
            .is_none()
        {
            return Ok(None);
        }
        Ok(result)
    }
}

impl Dashboard {
    /// Loads the ccr-ui home overview payload from the same dashboard connection.
    pub fn home_overview(&self, filter: &QueryFilter) -> Result<HomeOverviewPayload> {
        home_overview::load(self, filter)
    }

    /// Loads the summary-card projection without the full overview's series,
    /// run-state, or diagnostics work.
    pub fn home_overview_compact(&self, filter: &QueryFilter) -> Result<HomeOverviewSnapshot> {
        home_overview::load_compact(self, filter)
    }

    /// Loads a `days`-day activity heatmap (F4.3) ending at the explicit
    /// [`QueryFilter::until`] date, or today in [`QueryFilter::timezone`]
    /// when the filter has no upper bound. Days without activity are
    /// zero-filled; values are clamped to a 1..=366 window.
    pub fn heatmap(&self, filter: &QueryFilter, days: u32) -> Result<Vec<HeatmapPoint>> {
        self.record_heatmap(filter, days, &RecordScope::default())
    }

    /// Loads the calendar for the same exact session and UTC bounds as its records.
    pub fn record_heatmap(
        &self,
        filter: &QueryFilter,
        days: u32,
        scope: &RecordScope,
    ) -> Result<Vec<HeatmapPoint>> {
        heatmap::load(self, filter, days, scope)
    }

    /// Loads the flexible Usage analysis aggregate for the requested slice.
    pub fn explorer(&self, query: &ExplorerQuery) -> Result<ExplorerPayload> {
        explorer::load(self, query)
    }

    /// Loads cursor-paginated usage log rows (F4.3 / D26).
    pub fn logs(&self, query: &LogsQuery) -> Result<LogsPage> {
        self.record_logs(query, &RecordScope::default())
    }

    /// Pages or reads detail under an exact, reversible records drill.
    pub fn record_logs(&self, query: &LogsQuery, scope: &RecordScope) -> Result<LogsPage> {
        logs::load(self, query, scope)
    }

    /// Prepare one independent first page during a concurrent import.
    /// A replaced path or a different observer generation returns `None`.
    pub fn open_record_first<'a>(
        store: &Store,
        observer: &'a crate::store::UsageRevisionObserver,
        timeout: std::time::Duration,
        window: StatisticsWindow,
    ) -> Result<Option<RecordFirstRead<'a>>> {
        if store.emit_only() {
            return Err(crate::LlmusageError::NotInitialized);
        }
        let opening = observer.database_fence(store)?;
        #[cfg(test)]
        if let Some(barrier) = BEFORE_RECORD_OPEN.take() {
            barrier();
        }
        // The configured path may have been repointed since the first check.
        // Never create a replacement database or change its journal mode.
        let conn = Connection::open_with_flags(
            &store.paths.db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        conn.busy_timeout(timeout)?;
        crate::store::sqlite_functions::register_functions(&conn)?;
        let dashboard = Self {
            store: store.clone(),
            conn,
            window,
        };
        let Some(pin) = observer.follow_fence(store, &opening)? else {
            return Ok(None);
        };
        Ok(Some(RecordFirstRead {
            dashboard,
            observer,
            pin,
        }))
    }

    /// Loads a stable, server-ranked Top Sessions list.
    pub fn top_sessions(&self, query: &TopSessionsQuery) -> Result<Vec<TopSessionRow>> {
        top_sessions::load(self, query, false)
    }

    /// The statistics clients request priced-record coverage alongside the existing server ordering.
    pub fn ranked_sessions(&self, query: &TopSessionsQuery) -> Result<Vec<TopSessionRow>> {
        top_sessions::load(self, query, true)
    }

    /// Loads a zero-filled Monday-first 7x24 activity grid.
    pub fn hour_of_week(&self, filter: &QueryFilter) -> Result<Vec<HourOfWeekCell>> {
        hour_of_week::load(self, filter)
    }

    /// Builds the full dashboard snapshot used by static HTML export.
    ///
    /// The snapshot still embeds the legacy four-window trends (`day`/`week`/
    /// `month`/`all`) for backwards-compat HTML export. It intentionally uses
    /// the legacy scalar trend shape because `/api/trends?window=` still
    /// exposes that contract.
    pub fn snapshot(&self, filter: &QueryFilter) -> Result<DashboardSnapshot> {
        let diagnostics = self.diagnostics()?;
        self.with_read_snapshot(|| {
            let core = self.core_snapshot_with_diagnostics(filter, &diagnostics)?;
            let home_overview = self.home_overview_compact(filter)?;
            Ok(DashboardSnapshot {
                overview: core.overview,
                sync_command_center: core.sync_command_center,
                day_trends: core.day_trends,
                week_trends: core.week_trends,
                month_trends: core.month_trends,
                all_trends: core.all_trends,
                models: core.models,
                sources: core.sources,
                hosts: core.hosts,
                projects: core.projects,
                costs: core.costs,
                activity: self.activity_breakdown(filter)?,
                tools: self.tool_breakdown(filter)?,
                optimize: self.optimize(filter)?,
                compare: self.model_compare(filter, None, None)?,
                explorer: self.explorer(&ExplorerQuery {
                    filter: filter.clone(),
                    ..Default::default()
                })?,
                health: core.health,
                diagnostics: core.diagnostics,
                home_overview: Some(home_overview),
                heatmap: Some(self.heatmap(filter, 366)?),
                trends_daily: Some(self.trends_daily(filter)?),
                top_sessions: Some(self.top_sessions(&TopSessionsQuery {
                    filter: filter.clone(),
                    ..TopSessionsQuery::default()
                })?),
                hour_of_week: Some(self.hour_of_week(filter)?),
            })
        })
    }

    /// Builds the core dashboard sections without behavior analytics.
    ///
    /// Web handlers use this to return the first screen even when
    /// Activity/Tools/Optimize/Compare time out or fail.
    pub fn core_snapshot(&self, filter: &QueryFilter) -> Result<DashboardCoreSnapshot> {
        let diagnostics = self.diagnostics()?;
        self.core_snapshot_with_diagnostics(filter, &diagnostics)
    }

    /// Builds the core sections reusing an already-computed diagnostics
    /// payload.
    ///
    /// The web layer caches `Dashboard::diagnostics()` at the request
    /// boundary and injects the cached value here; `Dashboard::diagnostics`
    /// itself stays a cold read and `home_overview` is untouched.
    /// Database metric sections share one deferred read transaction.
    pub fn core_snapshot_with_diagnostics(
        &self,
        filter: &QueryFilter,
        diagnostics: &DiagnosticsPayload,
    ) -> Result<DashboardCoreSnapshot> {
        self.with_read_snapshot(|| {
            let overview = self.overview(filter)?;
            #[cfg(test)]
            self.fire_snapshot_section_hooks()?;
            Ok(DashboardCoreSnapshot {
                overview,
                sync_command_center: self
                    .sync_command_center_with_diagnostics(filter, diagnostics)?,
                day_trends: self.trends("day", filter)?,
                week_trends: self.trends("week", filter)?,
                month_trends: self.trends("month", filter)?,
                all_trends: self.trends("all", filter)?,
                models: self.model_breakdown(filter)?,
                sources: self.source_breakdown(filter)?,
                hosts: self.host_breakdown(filter)?,
                projects: self.project_breakdown(filter)?,
                costs: self.cost_breakdown(filter)?,
                health: self.health()?,
                diagnostics: diagnostics.clone(),
            })
        })
    }

    /// Reads a consistent view of usage without diagnostics or worker-state queries.
    pub fn usage_snapshot(
        &self,
        filter: &QueryFilter,
        window: &str,
    ) -> Result<DashboardUsageSnapshot> {
        self.with_read_snapshot(|| {
            let overview = self.overview(filter)?;
            #[cfg(test)]
            self.fire_snapshot_section_hooks()?;
            Ok(DashboardUsageSnapshot {
                overview,
                trends: self.trends(window, filter)?,
                models: self.model_breakdown(filter)?,
                sources: self.source_breakdown(filter)?,
                hosts: self.host_breakdown(filter)?,
                projects: self.project_breakdown(filter)?,
                costs: self.cost_breakdown(filter)?,
            })
        })
    }

    /// Builds the range-dependent live projection without legacy trend windows
    /// or full cursor detail.
    pub fn interactive_snapshot(
        &self,
        filter: &QueryFilter,
        window: &str,
    ) -> Result<DashboardInteractiveSnapshot> {
        let diagnostics = self.diagnostics()?;
        self.interactive_snapshot_with_diagnostics(filter, window, &diagnostics)
    }

    /// Builds the interactive projection reusing an already-computed
    /// diagnostics payload. See [`Dashboard::core_snapshot_with_diagnostics`].
    pub fn interactive_snapshot_with_diagnostics(
        &self,
        filter: &QueryFilter,
        window: &str,
        diagnostics: &DiagnosticsPayload,
    ) -> Result<DashboardInteractiveSnapshot> {
        self.with_read_snapshot(|| {
            let usage = self.usage_snapshot(filter, window)?;
            Ok(DashboardInteractiveSnapshot {
                overview: usage.overview,
                sync_command_center: self
                    .sync_command_center_with_diagnostics(filter, diagnostics)?,
                trends: usage.trends,
                models: usage.models,
                sources: usage.sources,
                hosts: usage.hosts,
                projects: usage.projects,
                costs: usage.costs,
                health: self.health_summary()?,
                diagnostics: diagnostics.clone(),
            })
        })
    }

    /// Starts a deferred read transaction on the first snapshot entry and
    /// reuses it for nested composite snapshot calls. Independent health and
    /// diagnostics endpoints do not enter this boundary.
    pub(super) fn with_read_snapshot<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.conn.is_autocommit() {
            return f();
        }
        // `new_unchecked` keeps `self.conn` usable for section queries.
        // Drop rolls back on success, query error, and SQLite interrupt so the
        // next statement on this connection is autocommit again.
        let _txn = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Deferred,
        )?;
        f()
    }

    #[cfg(test)]
    fn fire_snapshot_section_hooks(&self) -> Result<()> {
        assert!(
            !self.conn.is_autocommit(),
            "snapshot section barrier must run inside the deferred read transaction"
        );
        SNAPSHOT_SECTION_BARRIER.with(|cell| {
            if let Some(hook) = cell.borrow_mut().as_mut() {
                hook();
            }
        });
        if SNAPSHOT_INTERRUPT_NEXT.with(|flag| flag.replace(false)) {
            // sqlite3_interrupt is a no-op until a statement is running, so the
            // worker keeps the flag set across prepare/step of the slow query.
            let handle = self.conn.get_interrupt_handle();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let worker_stop = std::sync::Arc::clone(&stop);
            let worker = std::thread::spawn(move || {
                while !worker_stop.load(std::sync::atomic::Ordering::SeqCst) {
                    handle.interrupt();
                    std::thread::yield_now();
                }
            });
            let _stop_worker = InterruptWorkerGuard {
                stop,
                worker: Some(worker),
            };
            self.test_slow_query()?;
        }
        if SNAPSHOT_FAIL_NEXT.with(|flag| flag.replace(false)) {
            self.conn.execute(
                "SELECT * FROM __llmusage_snapshot_consistency_missing__",
                [],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
struct InterruptWorkerGuard {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl Drop for InterruptWorkerGuard {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
#[must_use]
pub(crate) struct SnapshotTestHooksGuard;

#[cfg(test)]
impl Drop for SnapshotTestHooksGuard {
    fn drop(&mut self) {
        clear_snapshot_test_hooks();
    }
}

#[cfg(test)]
pub(crate) fn set_snapshot_section_barrier(hook: impl FnMut() + 'static) -> SnapshotTestHooksGuard {
    SNAPSHOT_SECTION_BARRIER.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(hook));
    });
    SnapshotTestHooksGuard
}

#[cfg(test)]
pub(crate) fn fail_next_snapshot_section() -> SnapshotTestHooksGuard {
    SNAPSHOT_FAIL_NEXT.with(|flag| flag.set(true));
    SnapshotTestHooksGuard
}

#[cfg(test)]
pub(crate) fn interrupt_next_snapshot_section() -> SnapshotTestHooksGuard {
    SNAPSHOT_INTERRUPT_NEXT.with(|flag| flag.set(true));
    SnapshotTestHooksGuard
}

#[cfg(test)]
fn clear_snapshot_test_hooks() {
    SNAPSHOT_SECTION_BARRIER.with(|cell| {
        *cell.borrow_mut() = None;
    });
    SNAPSHOT_FAIL_NEXT.with(|flag| flag.set(false));
    SNAPSHOT_INTERRUPT_NEXT.with(|flag| flag.set(false));
}
