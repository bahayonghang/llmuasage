import { useEffect, useMemo, useRef, useState } from "react";
import appIcon from "../../src-tauri/icons/icon.png";
import { BehaviorPanel } from "../features/behavior/BehaviorPanel";
import { CostsPanel } from "../features/costs/CostsPanel";
import { buildAnalyticsCsv } from "../features/export/csv";
import { saveAnalyticsCsv } from "../features/export/save";
import { ExplorerPanel } from "../features/explorer/ExplorerPanel";
import { HeatmapPanel } from "../features/heatmap/HeatmapPanel";
import { HourOfWeekPanel } from "../features/heatmap/HourOfWeekPanel";
import { HostsPanel } from "../features/hosts/HostsPanel";
import { LogsPage } from "../features/logs/LogsPage";
import { ModelsPanel } from "../features/models/ModelsPanel";
import { OverviewPanel } from "../features/overview/OverviewPanel";
import { ProjectsPanel } from "../features/projects/ProjectsPanel";
import { QuotaPage } from "../features/quota/QuotaPage";
import { TopSessionsPanel } from "../features/sessions/TopSessionsPanel";
import { SourcesPanel } from "../features/sources/SourcesPanel";
import { deriveRuntimeStatus, StatusPanel } from "../features/status/StatusPanel";
import { SyncAction, SyncCenter } from "../features/sync/SyncCenter";
import { TrendsDailyPanel } from "../features/trends/TrendsDailyPanel";
import { TrendsPanel } from "../features/trends/TrendsPanel";
import {
  allocateRequestId,
  invokeCommand,
  normalizeInvokeError,
  type DesktopCommandError,
} from "../runtime/invoke";
import { COPY, NAV_ITEMS, type Copy } from "./i18n";
import { applyRange, rangeToFilterDto, syncOptionsFromState } from "./filters";
import { createLoadController } from "./load-state";
import {
  AUTO_REFRESH_OPTIONS,
  createAutoRefreshController,
  filterFromPrefs,
  loadPrefs,
  savePrefs,
  toPrefsDto,
} from "./prefs";
import {
  DEFAULT_EXPLORER_QUERY,
  PAGE_SECTIONS,
  LOGS_NAVIGATE_EVENT,
  pageForAnchor,
  type DashboardPage,
  createSecondaryLoaders,
  runLoadersWithConcurrency,
  SECONDARY_CONCURRENCY,
  applyHeatmapDateClick,
  emitLogsNavigationIntent,
  loadSecondarySections,
  toExplorerDto,
  type HeatmapDrill,
} from "./secondary";
import type {
  ActivityPayload,
  DailyTrendPoint,
  ExplorerPayload,
  ExplorerQueryState,
  FilterDto,
  FilterState,
  HeatmapPoint,
  HomeOverviewPayload,
  HourOfWeekCell,
  UsageSnapshot,
  JobSnapshot,
  Locale,
  ModelComparePayload,
  OptimizePayload,
  RangePreset,
  RuntimeInfoDto,
  SecondarySectionState,
  ThemeName,
  ToolsPayload,
  TopSessionRow,
  AutoRefreshMs,
} from "./types";

const DEFAULT_FILTER: FilterState = { range: "all", window: "all" };
const RANGES: RangePreset[] = ["1d", "7d", "30d", "all", "custom"];

function loadingSection<T>(): SecondarySectionState<T> {
  return { status: "loading", payload: null };
}

function readSection<T>(
  store: Record<string, SecondarySectionState<unknown>>,
  key: string,
): SecondarySectionState<T> {
  const value = store[key];
  if (!value) {
    return loadingSection<T>();
  }
  return value as SecondarySectionState<T>;
}

function applyTheme(theme: ThemeName): void {
  document.documentElement.setAttribute("data-theme", theme);
}

function lockIdentity(lock?: RuntimeInfoDto["lock"] | null): string | undefined {
  if (!lock) {
    return undefined;
  }
  return `${lock.holder_kind}:${lock.holder_pid}@${lock.acquired_at}`;
}

function lockHolderText(info: RuntimeInfoDto | null, copy: Copy): string {
  return lockIdentity(info?.lock) ?? copy.noLock;
}

export function Shell() {
  const [anchor, setAnchor] = useState(() => {
    const initial = window.location.hash.slice(1);
    return initial === "quota" ? "overview" : initial;
  });
  const page = pageForAnchor(anchor);
  const pageRef = useRef(page);
  pageRef.current = page;
  const [logsSession, setLogsSession] = useState("");
  useEffect(() => {
    const followLocation = () => setAnchor(window.location.hash.slice(1));
    const followSession = (event: Event) => {
      setLogsSession((event as CustomEvent<{ session: string }>).detail.session);
      window.location.hash = "logs";
    };
    window.addEventListener("hashchange", followLocation);
    window.addEventListener(LOGS_NAVIGATE_EVENT, followSession);
    return () => {
      window.removeEventListener("hashchange", followLocation);
      window.removeEventListener(LOGS_NAVIGATE_EVENT, followSession);
    };
  }, []);
  const [locale, setLocale] = useState<Locale>("zh");
  const [theme, setTheme] = useState<ThemeName>("dark");
  const [autoRefreshMs, setAutoRefreshMs] = useState<AutoRefreshMs>(0);
  const [prefsReady, setPrefsReady] = useState(false);
  const [filter, setFilter] = useState<FilterState>(DEFAULT_FILTER);
  const [runtimeInfo, setRuntimeInfo] = useState<RuntimeInfoDto | null>(null);
  const [snapshot, setSnapshot] = useState<(UsageSnapshot & { appliedFilter: FilterDto; page: DashboardPage }) | null>(null);
  const [exporting, setExporting] = useState(false);
  const [slow, setSlow] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [job, setJob] = useState<JobSnapshot | null>(null);
  const [syncPending, setSyncPending] = useState(false);
  const [syncError, setSyncError] = useState<DesktopCommandError | null>(null);
  const [syncPollError, setSyncPollError] = useState<DesktopCommandError | null>(null);
  const [commandError, setCommandError] = useState<DesktopCommandError | null>(null);
  const [explorerQuery, setExplorerQuery] = useState<ExplorerQueryState>(DEFAULT_EXPLORER_QUERY);
  const [sessionsSort, setSessionsSort] = useState<"tokens" | "duration" | "cost">("tokens");
  const [heatmapDrill, setHeatmapDrill] = useState<HeatmapDrill>({ date: null, previous: null });
  const [secondary, setSecondary] = useState<Record<string, SecondarySectionState<unknown>>>({});
  const copy = COPY[locale];

  const filterRef = useRef(filter);
  filterRef.current = filter;
  const explorerQueryRef = useRef(explorerQuery);
  explorerQueryRef.current = explorerQuery;
  const sessionsSortRef = useRef(sessionsSort);
  sessionsSortRef.current = sessionsSort;
  const explorerSeqRef = useRef(0);
  const snapshotRef = useRef(snapshot);
  snapshotRef.current = snapshot;

  const applySection = (section: string, payload: unknown, error: unknown) => {
    setSecondary((current) => ({
      ...current,
      [section]: error
        ? {
            status: "degraded",
            payload: payload ?? null,
            error: normalizeInvokeError(error).message,
          }
        : { status: "ready", payload },
    }));
  };

  const trackRequestId = (id: number) => {
    controllerRef.current.inflightIds.push(id);
  };

  const loadSecondaryRef = useRef<(generation: number) => Promise<void>>(async () => {});
  loadSecondaryRef.current = async (generation: number) => {
    const explorerSeq = explorerSeqRef.current;
    const sort = sessionsSortRef.current;
    setSecondary(
      Object.fromEntries(PAGE_SECTIONS[pageRef.current].map((section) => [section, loadingSection()])),
    );
    await loadSecondarySections({
      sections: PAGE_SECTIONS[pageRef.current],
      generation,
      isCurrent: (value) => value === controllerRef.current.generation,
      filter: filterRef.current,
      explorer: explorerQueryRef.current,
      sessionsSort: sessionsSortRef.current,
      onRequestId: trackRequestId,
      onResult: (section, payload, error) => {
        if (section === "top_sessions" && sort !== sessionsSortRef.current) return;
        if (section === "explorer" && explorerSeq !== explorerSeqRef.current) {
          return;
        }
        applySection(section, payload, error);
      },
    });
  };

  const controllerRef = useRef(
    createLoadController({
      coreCommand: () => pageRef.current === "status" ? "dashboard_interactive" : "dashboard_usage",
      onSlow: () => setSlow(true),
      onFail: (_generation, error) => {
        const parsed = normalizeInvokeError(error);
        setCommandError(parsed);
        setLoadError(parsed.message);
        setSlow(false);
      },
      onSnapshot: (generation, next, appliedFilter) => {
        const latest = next.sync_command_center?.last_run;
        setJob((current) => {
          if (!current?.finished_at || !latest) return current;
          const localFinish = Date.parse(current.finished_at);
          const start = Date.parse(latest.started_at);
          // Both clocks use whole seconds. A later finish distinguishes a tied start.
          const newer = start > localFinish ||
            (start === localFinish && Date.parse(latest.finished_at ?? "") > localFinish);
          return newer ? null : current;
        });
        setSnapshot({ ...next, appliedFilter, page: pageRef.current });
        setSlow(false);
        setLoadError(null);
        void loadSecondaryRef.current(generation);
      },
    }),
  );

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  useEffect(() => {
    let current = true;
    void invokeCommand<RuntimeInfoDto>("runtime_info").then((info) => {
      if (!current) return;
      setRuntimeInfo(info);
      if (!info.lock) setSyncError((previous) => previous?.code === "lock_busy" ? null : previous);
    }).catch((error) => { if (current) setCommandError(normalizeInvokeError(error)); });
    return () => { current = false; };
  }, [snapshot, job?.status]);

  useEffect(() => {
    let cancelled = false;
    void loadPrefs()
      .then((prefs) => {
        if (cancelled) {
          return;
        }
        setTheme(prefs.theme);
        setLocale(prefs.locale);
        setAutoRefreshMs(prefs.auto_refresh_ms);
        setFilter(filterFromPrefs(prefs));
      })
      .finally(() => {
        if (!cancelled) {
          setPrefsReady(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!prefsReady) {
      return;
    }
    void savePrefs(toPrefsDto(theme, locale, autoRefreshMs, filter)).catch((error) => {
      setCommandError(normalizeInvokeError(error));
    });
  }, [prefsReady, theme, locale, autoRefreshMs, filter]);

  useEffect(() => {
    if (!prefsReady || page === "quota") {
      return;
    }
    const refresh = createAutoRefreshController(autoRefreshMs, () => {
      void controllerRef.current.loadDashboardProgressive(filterRef.current);
    });
    return () => refresh.stop();
  }, [prefsReady, autoRefreshMs, page]);

  useEffect(() => {
    if (!prefsReady) {
      return;
    }
    setSlow(false);
    if (page === "quota") {
      controllerRef.current.generation++;
      const ids = controllerRef.current.inflightIds.splice(0);
      if (ids.length) void invokeCommand("cancel_queries", { request: { request_ids: ids } });
      return;
    }
    void controllerRef.current.loadDashboardProgressive(filter);
  }, [filter, prefsReady, page]);

  useEffect(() => {
    if (!job || (job.status !== "running" && job.status !== "cancelling")) {
      return;
    }
    let current = true;
    let pending = false;
    const timer = window.setInterval(() => {
      if (pending) return;
      pending = true;
      void invokeCommand<JobSnapshot | null>("job_snapshot", { id: job.job_id }).then((next) => {
        if (!current || !next) return;
        setSyncPollError(null);
        if (job.status === "cancelling" && next.status === "running") return;
        setJob(next);
        if (next.status !== "running" && next.status !== "cancelling") {
          if (pageRef.current !== "quota") void controllerRef.current.loadDashboardProgressive(filter);
        }
      }).catch((cause) => {
        if (current) setSyncPollError(normalizeInvokeError(cause));
      }).finally(() => { pending = false; });
    }, 800);
    return () => {
      current = false;
      window.clearInterval(timer);
    };
  }, [job, filter]);

  const status = deriveRuntimeStatus({
    lastErrorCode: syncError?.code ?? syncPollError?.code ?? commandError?.code,
    jobStatus: job?.status,
    lockPresent: Boolean(runtimeInfo?.lock) || snapshot?.sync_command_center?.safety.worker_lock === "busy",
    lastRunStatus: snapshot?.sync_command_center?.last_run?.status,
  });
  const writesBlocked = status === "lock_lost" || status === "lock_busy";
  const running = job?.status === "running" || job?.status === "cancelling";
  const statusHolder =
    syncError?.holder ?? syncPollError?.holder ?? commandError?.holder ??
    lockIdentity(runtimeInfo?.lock) ??
    snapshot?.sync_command_center?.safety.worker_lock_holder;

  const rangeLabel: Record<RangePreset, string> = {
    "1d": copy.range1d,
    "7d": copy.range7d,
    "30d": copy.range30d,
    all: copy.rangeAll,
    custom: copy.rangeCustom,
  };

  const sourceOptions = useMemo(() => {
    const ids = new Set(snapshot?.sources.map((row) => row.source) ?? []);
    if (filter.source) {
      ids.add(filter.source);
    }
    return [...ids];
  }, [snapshot, filter.source]);

  async function handleSyncAction(): Promise<void> {
    if (syncPending || job?.status === "cancelling" || (!running && writesBlocked)) return;
    setSyncPending(true);
    setSyncError(null);
    if (!running) setSyncPollError(null);
    try {
      if (running && job) {
        const accepted = await invokeCommand<boolean>("cancel_job", { id: job.job_id });
        if (accepted) setJob((current) => current?.status === "running" ? { ...current, status: "cancelling" } : current);
      } else {
        setJob(await invokeCommand<JobSnapshot>("start_sync", { request: syncOptionsFromState(filter) }));
      }
    } catch (cause) {
      setSyncError(normalizeInvokeError(cause));
    } finally {
      setSyncPending(false);
    }
  }

  async function handleExplorerChange(next: ExplorerQueryState): Promise<void> {
    setExplorerQuery(next);
    explorerQueryRef.current = next;
    if (!snapshotRef.current) {
      return;
    }
    const generation = controllerRef.current.generation;
    const seq = (explorerSeqRef.current += 1);
    setSecondary((current) => ({ ...current, explorer: loadingSection() }));
    const requestId = allocateRequestId();
    trackRequestId(requestId);
    try {
      const payload = await invokeCommand<ExplorerPayload>("explorer", {
        request: toExplorerDto(rangeToFilterDto(filterRef.current), requestId, next),
      });
      if (generation !== controllerRef.current.generation || seq !== explorerSeqRef.current) {
        return;
      }
      applySection("explorer", payload, null);
    } catch (error) {
      if (generation !== controllerRef.current.generation || seq !== explorerSeqRef.current) {
        return;
      }
      applySection("explorer", null, error);
    }
  }

  async function handleSessionsSort(sort: "tokens" | "duration" | "cost"): Promise<void> {
    setSessionsSort(sort);
    sessionsSortRef.current = sort;
    if (!snapshotRef.current) {
      return;
    }
    const generation = controllerRef.current.generation;
    const requestId = allocateRequestId();
    trackRequestId(requestId);
    try {
      const payload = await invokeCommand<TopSessionRow[]>("top_sessions", {
        request: {
          request_id: requestId,
          filter: rangeToFilterDto(filterRef.current),
          sort,
          limit: 10,
        },
      });
      if (generation !== controllerRef.current.generation || sort !== sessionsSortRef.current) {
        return;
      }
      applySection("top_sessions", payload, null);
    } catch (error) {
      if (generation !== controllerRef.current.generation || sort !== sessionsSortRef.current) {
        return;
      }
      applySection("top_sessions", null, error);
    }
  }

  function handleHeatmapDate(date: string): void {
    const next = applyHeatmapDateClick(filter, heatmapDrill, date);
    setHeatmapDrill(next.drill);
    setFilter(next.filter);
  }

  async function handleExportCsv(): Promise<void> {
    if (!snapshot || exporting) return;
    const generation = controllerRef.current.generation;
    const loaders = createSecondaryLoaders({
      filter: snapshot.appliedFilter,
      explorer: explorerQuery,
      sessionsSort,
      onRequestId: trackRequestId,
      isCurrent: () => generation === controllerRef.current.generation,
    });
    const parts = { ...secondary };
    const required = ["home_overview", "trends_daily", "top_sessions"] as const;
    const missing = required.filter((key) => parts[key]?.status !== "ready");
    setExporting(true);
    try {
      await runLoadersWithConcurrency(Object.fromEntries(missing.map((key) => [key, loaders[key]])),
        SECONDARY_CONCURRENCY, (key, payload, error) => {
          if (error) throw error;
          parts[key] = { status: "ready", payload };
        });
      if (generation !== controllerRef.current.generation) return;
      await saveAnalyticsCsv(buildAnalyticsCsv({
        home_overview: readSection<HomeOverviewPayload>(parts, "home_overview").payload ?? undefined,
        trends_daily: readSection<DailyTrendPoint[]>(parts, "trends_daily").payload ?? [],
        projects: snapshot.projects, models: snapshot.models, sources: snapshot.sources,
        top_sessions: readSection<TopSessionRow[]>(parts, "top_sessions").payload ?? [],
      }, locale));
    } catch (error) {
      setCommandError(normalizeInvokeError(error));
    } finally {
      setExporting(false);
    }
  }

  useEffect(() => {
    if (!anchor || snapshot?.page !== page) return;
    document.getElementById(anchor)?.scrollIntoView?.({ block: "start" });
  }, [anchor, page, snapshot?.page]);

  const syncActionProps = { job, status, copy, pending: syncPending, onAction: () => void handleSyncAction() };

  const refreshLabel: Record<AutoRefreshMs, string> = {
    0: copy.autoRefreshOff,
    30000: copy.autoRefresh30,
    60000: copy.autoRefresh60,
  };

  return (
    <div className="app" data-locale={locale} lang={locale === "zh" ? "zh-CN" : "en"}>
      <aside className="sidebar" data-testid="sidebar">
        <div className="brand">
          <img src={appIcon} alt="" width={32} height={32} />
          <div>
            <div className="brand-name">llmusage</div>
            <div className="brand-sub">
              v{runtimeInfo?.version ?? "…"} · {copy.brandSub}
            </div>
          </div>
        </div>
        {(["overview", "distribution", "ops"] as const).map((group) => (
          <div key={group}>
            <div className="nav-label" id={"nav-label-" + group}>
              {group === "overview"
                ? copy.navGroupOverview
                : group === "distribution"
                  ? copy.navGroupDistribution
                  : copy.navGroupOps}
            </div>
            <nav aria-labelledby={"nav-label-" + group}>
              {NAV_ITEMS.filter((item) => item.group === group).map((item) => (
                <a
                  key={item.id}
                  href={"#" + item.id}
                  aria-current={page === item.id ? "location" : undefined}
                  data-testid={"nav-" + item.id}
                  onClick={() => {
                    if (item.id === "records") setLogsSession("");
                    if (window.location.hash === "#" + item.id) setAnchor(item.id);
                  }}

                >
                  {copy[item.labelKey]}
                </a>
              ))}
            </nav>
          </div>
        ))}
        <div className="sidebar-footer">
          <div className="sidebar-meta" data-testid="root-dir">
            <strong>{copy.rootDir}</strong>
            {runtimeInfo?.root_dir ?? "…"}
          </div>
          <div className="sidebar-meta" data-testid="lock-holder">
            <strong>{copy.lockHolder}</strong>
            {lockHolderText(runtimeInfo, copy)}
            {commandError?.holder ? ` · ${commandError.holder}` : ""}
          </div>
          <div className="sidebar-toggles">
            <button
              type="button"
              className="toggle-btn"
              data-testid="theme-toggle"
              onClick={() => setTheme((current) => (current === "dark" ? "light" : "dark"))}
            >
              {theme === "dark" ? copy.themeToLight : copy.themeToDark}
            </button>
            <button
              type="button"
              className="toggle-btn"
              data-testid="locale-toggle"
              onClick={() => setLocale((current) => (current === "zh" ? "en" : "zh"))}
            >
              {copy.localeToggle}
            </button>
          </div>
        </div>
      </aside>
      <main>
        <div className="topbar">
          <div>{copy.brandSub} · llmusage</div>
          <div className="topbar-actions">
            {page !== "quota" && (
              <button type="button" className="btn" data-testid="refresh-stats" disabled={!prefsReady}
                onClick={() => void controllerRef.current.loadDashboardProgressive(filter)}>
                {copy.refresh}
              </button>
            )}
            <div className="seg" role="group" aria-label={copy.autoRefresh} data-testid="auto-refresh">
              {AUTO_REFRESH_OPTIONS.map((interval) => (
                <button
                  key={interval}
                  type="button"
                  className={autoRefreshMs === interval ? "active" : ""}
                  data-testid={`auto-refresh-${interval}`}
                  aria-pressed={autoRefreshMs === interval}
                  onClick={() => setAutoRefreshMs(interval)}
                >
                  {refreshLabel[interval]}
                </button>
              ))}
            </div>
            <button
              type="button"
              className="btn"
              data-testid="export-csv"
              disabled={snapshot?.page !== page || exporting || Boolean(loadError)}
              onClick={() => void handleExportCsv()}
            >
              {copy.exportCsv}
            </button>
            <SyncAction {...syncActionProps} />
          </div>
        </div>
        <form
          className="filter-rail"
          onSubmit={(event) => {
            event.preventDefault();
            setFilter((current) => ({ ...current }));
          }}
        >
          <div className="filter-group">
            <label htmlFor="source-filter">{copy.source}</label>
            <select
              id="source-filter"
              value={filter.source ?? ""}
              onChange={(event) =>
                setFilter((current) => ({
                  ...current,
                  source: event.target.value || undefined,
                }))
              }
            >
              <option value="">{copy.allSources}</option>
              {sourceOptions.map((source) => (
                <option key={source} value={source}>
                  {source}
                </option>
              ))}
            </select>
          </div>
          <div className="filter-group">
            <span id="range-label">{copy.range}</span>
            <div className="range-presets" role="group" aria-labelledby="range-label">
              {RANGES.map((range) => (
                <button
                  key={range}
                  type="button"
                  className={filter.range === range ? "active" : ""}
                  aria-pressed={filter.range === range}
                  data-testid={`range-${range}`}
                  onClick={() => {
                    setHeatmapDrill({ date: null, previous: null });
                    setFilter((current) => applyRange(current, range));
                  }}
                >
                  {rangeLabel[range]}
                </button>
              ))}
            </div>
          </div>
          {filter.range === "custom" ? (
            <div className="custom-dates">
              <div className="filter-group">
                <label htmlFor="since-input">{copy.since}</label>
                <input
                  id="since-input"
                  value={filter.since ?? ""}
                  placeholder="YYYY-MM-DD"
                  onChange={(event) =>
                    setFilter((current) => ({ ...current, since: event.target.value }))
                  }
                />
              </div>
              <div className="filter-group">
                <label htmlFor="until-input">{copy.until}</label>
                <input
                  id="until-input"
                  value={filter.until ?? ""}
                  placeholder="YYYY-MM-DD"
                  onChange={(event) =>
                    setFilter((current) => ({ ...current, until: event.target.value }))
                  }
                />
              </div>
            </div>
          ) : null}
        </form>
        {slow ? (
          <p className="load-banner" data-testid="core-slow">
            {copy.loadSlow}
          </p>
        ) : null}
        {loadError ? (
          <div className="alert filter-query-error" role="alert" data-testid="core-failed">
            <span>{copy.loadFailed}: {loadError}</span>
            <button type="button" className="btn" onClick={() => void controllerRef.current.loadDashboardProgressive(filter)}>
              {copy.retry}
            </button>
          </div>
        ) : null}
        {page === "quota" && <QuotaPage copy={copy} />}
        {snapshot?.page === page && page !== "quota" ? (
          <div data-testid="core-blocks">
            {page === "overview" && (
              <>
                <OverviewPanel
                  overview={snapshot.overview}
                  period={snapshot.appliedFilter}
                  copy={copy}
                  summaryStatus={readSection<HomeOverviewPayload>(secondary, "home_overview").status}
                  summary={readSection<HomeOverviewPayload>(secondary, "home_overview").payload?.summary ?? null}
                  summaryReason={readSection<HomeOverviewPayload>(secondary, "home_overview").error}
                />
                <TrendsDailyPanel
                  status={readSection<DailyTrendPoint[]>(secondary, "trends_daily").status}
                  rows={readSection<DailyTrendPoint[]>(secondary, "trends_daily").payload}
                  reason={readSection<DailyTrendPoint[]>(secondary, "trends_daily").error}
                  copy={copy}
                />
                <TrendsPanel trends={snapshot.trends} copy={copy} />
                <ModelsPanel models={snapshot.models} copy={copy} />
                <SourcesPanel sources={snapshot.sources} copy={copy} />
                <HostsPanel
                  hosts={snapshot.hosts}
                  copy={copy}
                  onHostClick={(hostId) => setFilter((current) => ({ ...current, host_id: hostId }))}
                />
                <ProjectsPanel
                  projects={snapshot.projects}
                  copy={copy}
                  onProjectClick={(projectHash) =>
                    setFilter((current) => ({ ...current, project_hash: projectHash }))
                  }
                />
                <CostsPanel costs={snapshot.costs} copy={copy} />
              </>
            )}
            {page === "records" && (
              <div id="records">
                <h1 className="section-title">{copy.navRecords}</h1>
                <HeatmapPanel
                  status={readSection<HeatmapPoint[]>(secondary, "heatmap").status}
                  rows={readSection<HeatmapPoint[]>(secondary, "heatmap").payload}
                  reason={readSection<HeatmapPoint[]>(secondary, "heatmap").error}
                  since={filter.range === "custom" ? filter.since : undefined}
                  until={filter.range === "custom" ? filter.until : undefined}
                  selectedDate={filter.since === heatmapDrill.date && filter.until === heatmapDrill.date ? heatmapDrill.date : null}
                  copy={copy}
                  onDateClick={handleHeatmapDate}
                />
                <LogsPage filter={filter} initialSession={logsSession} copy={copy} />
              </div>
            )}
            {page === "sessions" && (
              <div id="sessions">
                <h1 className="section-title">{copy.navSessions}</h1>
                <div className="session-layout">
                  <TopSessionsPanel
                    status={readSection<TopSessionRow[]>(secondary, "top_sessions").status}
                    rows={readSection<TopSessionRow[]>(secondary, "top_sessions").payload}
                    sort={sessionsSort}
                    reason={readSection<TopSessionRow[]>(secondary, "top_sessions").error}
                    copy={copy}
                    onSortChange={(sort) => void handleSessionsSort(sort)}
                    onSessionClick={(session) => emitLogsNavigationIntent(session)}
                  />
                  <HourOfWeekPanel
                    status={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").status}
                    cells={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").payload}
                    reason={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").error}
                    copy={copy}
                  />
                </div>
              </div>
            )}
            {page === "behavior" && (
              <BehaviorPanel
                activity={readSection<ActivityPayload>(secondary, "activity")}
                tools={readSection<ToolsPayload>(secondary, "tools")}
                optimize={readSection<OptimizePayload>(secondary, "optimize")}
                compare={readSection<ModelComparePayload>(secondary, "compare")}
                copy={copy}
              />
            )}
            {page === "explorer" && (
              <ExplorerPanel
                query={explorerQuery}
                status={readSection<ExplorerPayload>(secondary, "explorer").status}
                payload={readSection<ExplorerPayload>(secondary, "explorer").payload}
                reason={readSection<ExplorerPayload>(secondary, "explorer").error}
                copy={copy}
                onChange={(next) => void handleExplorerChange(next)}
              />
            )}
            {page === "status" && snapshot.sync_command_center && snapshot.diagnostics && (
              <>
                <SyncCenter
                  center={snapshot.sync_command_center}
                  job={job}
                  copy={copy}
                  status={status}
                  error={syncError?.message ?? syncPollError?.message}
                  action={<SyncAction {...syncActionProps} testId="sync-center-action" />}
                  holder={statusHolder}
                />
                <StatusPanel
                  status={status}
                  holder={statusHolder}
                  diagnostics={snapshot.diagnostics}
                  copy={copy}
                />
              </>
            )}
          </div>
        ) : null}
      </main>
    </div>
  );
}
