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
import { applyRecordDrills, type RecordDrill } from "../../../src/web/assets/render/records.js";
import { RecordChart, type RecordChartView } from "../features/logs/RecordChart";
import { LogsPage } from "../features/logs/LogsPage";
import { ModelsPanel } from "../features/models/ModelsPanel";
import { OverviewPanel } from "../features/overview/OverviewPanel";
import { ProjectsPanel } from "../features/projects/ProjectsPanel";
import { QuotaPage } from "../features/quota/QuotaPage";
import { SessionAnalysisPanel } from "../features/sessions/SessionAnalysisPanel";
import { RecentSessionsPanel } from "../features/sessions/RecentSessionsPanel";
import { RecentSessions, type RecentPage } from "../../../src/web/assets/render/recent-sessions.js";
import { readableSessionLabel, type SessionAnalysis } from "../../../src/web/assets/render/session-analysis.js";
import { TopSessionsPanel } from "../features/sessions/TopSessionsPanel";
import { SourcesPanel } from "../features/sources/SourcesPanel";
import { deriveRuntimeStatus, StatusPanel } from "../features/status/StatusPanel";
import { SyncAction, SyncCenter } from "../features/sync/SyncCenter";
import { csvSummary, type StatisticsSummary, type StatisticsDistribution } from "../../../src/web/assets/render/statistics.js";
import { TrendsPanel } from "../features/trends/TrendsPanel";
import {
  allocateRequestId,
  invokeCommand,
  normalizeInvokeError,
  type DesktopCommandError,
} from "../runtime/invoke";
import { COPY, NAV_ITEMS, type Copy } from "./i18n";
import { applyRange, rangeToFilterDto, windowFromState, syncOptionsFromState } from "./filters";
import { createLoadController } from "./load-state";
import { StatisticsReads } from "./statistics-reads";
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
  createSectionQueue,
  type SecondarySection,
  emitLogsNavigationIntent,
} from "./secondary";
import type {
  ActivityPayload,
  DailyTrendPoint,
  ExplorerPayload,
  ExplorerQueryState,
  FilterDto,
  FilterState,
  HeatmapPoint,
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
const RANGES: RangePreset[] = ["today", "rolling24h", "7d", "30d", "all", "custom"];
type RecordHistoryEntry = RecordDrill & { previous: FilterState; view: RecordChartView };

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
  const [recentSessions] = useState(() => new RecentSessions());
  const [recentPaint, setRecentPaint] = useState({generation:0, revision:0});
  const rankOrigin = useRef<{ id: string; label: string; state: FilterState; recent?: boolean } | null>(null);
  const focusRank = useRef("");
  useEffect(() => {
    const followLocation = () => {
      const next = window.location.hash.slice(1);
      if (pageRef.current === "records" && pageForAnchor(next) !== "records") {
        restoreDrill.current = null;
        if (pageForAnchor(next) === "sessions" && rankOrigin.current) {
          if (rankOrigin.current.recent) recentSessions.focus = rankOrigin.current.id;
          else focusRank.current = rankOrigin.current.id;
          setFilter(rankOrigin.current.state);
          setRecordTrail([]);
        }
        setLogsSession("");
        rankOrigin.current = null;
      }
      setAnchor(next);
    };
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
  const [activeLoad, setActiveLoad] = useState<{
    generation: number; state: FilterState; filter: FilterDto; page: DashboardPage;
  } | null>(null);
  const [snapshot, setSnapshot] = useState<(UsageSnapshot & { generation: number; appliedFilter: FilterDto; page: DashboardPage }) | null>(null);
  const [summary, setSummary] = useState<{ generation: number; state: FilterState; filter: FilterDto; value: StatisticsSummary } | null>(null);
  const [exporting, setExporting] = useState(false);
  const [sourceChoices, setSourceChoices] = useState<string[]>([]);
  const [sectionLoad, setSectionLoad] = useState<{ generation: number; filter: FilterDto } | null>(null);
  const [slow, setSlow] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [job, setJob] = useState<JobSnapshot | null>(null);
  const [syncPending, setSyncPending] = useState(false);
  const [syncError, setSyncError] = useState<DesktopCommandError | null>(null);
  const [syncPollError, setSyncPollError] = useState<DesktopCommandError | null>(null);
  const [commandError, setCommandError] = useState<DesktopCommandError | null>(null);
  const [explorerQuery, setExplorerQuery] = useState<ExplorerQueryState>(DEFAULT_EXPLORER_QUERY);
  const [sessionsSort, setSessionsSort] = useState<"tokens" | "duration" | "cost">("tokens");
  const [recordView, setRecordView] = useState<RecordChartView>({metric: "tokens", split: "model"});
  const restoreDrill = useRef<RecordHistoryEntry | null>(null);
  const [recordTrail, setRecordTrail] = useState<RecordHistoryEntry[]>([]);
  const recordsQuery = useMemo(() => activeLoad && { ...activeLoad, filter: { ...activeLoad.filter, canonical_session: logsSession || undefined } }, [activeLoad, logsSession]);
  const [secondary, setSecondary] = useState<Record<string, SecondarySectionState<unknown>>>({});
  const copy = COPY[locale];

  const scopeRef = useRef(activeLoad);
  const filterRef = useRef(filter);
  filterRef.current = filter;
  const explorerQueryRef = useRef(explorerQuery);
  explorerQueryRef.current = explorerQuery;
  const sessionsSortRef = useRef(sessionsSort);
  sessionsSortRef.current = sessionsSort;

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

  function isCurrentGeneration(generation: number) {
    const scope = scopeRef.current;
    return generation === controllerRef.current.generation && scope?.generation === generation &&
      scope.page === pageRef.current && scope.state === filterRef.current;
  }

  const [queue] = useState(createSectionQueue);
  const [statisticsReads] = useState(() => new StatisticsReads());

  async function trackedRead<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    const id = (args?.request as {request_id?: number} | undefined)?.request_id;
    try {
      return await statisticsReads.read<T>(command, args);
    } finally {
      if (id !== undefined) {
        const ids = controllerRef.current.inflightIds;
        const at = ids.indexOf(id);
        if (at >= 0) ids.splice(at, 1);
      }
    }
  }

  function updateRuntime(current: () => boolean) {
    return invokeCommand<RuntimeInfoDto>("runtime_info").then(info => {
      if (current()) {
        setRuntimeInfo(info);
        if (!info.lock) setSyncError(previous => previous?.code === "lock_busy" ? null : previous);
      }
      return info.statistics_revision ?? undefined;
    }).catch(error => {
      if (current()) setCommandError(normalizeInvokeError(error));
      return undefined;
    });
  }

  function refreshCurrent() {
    statisticsReads.invalidate();
    void controllerRef.current.loadDashboardProgressive(filterRef.current);
  }

  function requestSection(section: SecondarySection, generation: number, filter: FilterDto, forCsv = false, recentCursor?: string | null) {
    const explorer = explorerQueryRef.current;
    const sort = sessionsSortRef.current;
    const loaders = createSecondaryLoaders({
      invokeCommand: forCsv ? invokeCommand : trackedRead,
      recentCursor,
      filter: section === "heatmap" && logsSession ? { ...filter, canonical_session: logsSession } : filter, explorer, sessionsSort: sort, includePricing: !forCsv, onRequestId: trackRequestId,
      isCurrent: () => isCurrentGeneration(generation) &&
        (section !== "top_sessions" || sort === sessionsSortRef.current) &&
        (section !== "explorer" || explorer === explorerQueryRef.current),
    });
    const variant = section === "explorer" ? JSON.stringify(explorer) : section === "top_sessions" ? sort : recentCursor ?? "";
    return queue(`${generation}:${section}:${variant}${section === "top_sessions" && forCsv ? ":csv" : ""}`, loaders[section]);
  }

  async function loadSection(section: SecondarySection, generation: number, filter: FilterDto) {
    const explorer = explorerQueryRef.current;
    const sort = sessionsSortRef.current;
    const current = () => isCurrentGeneration(generation) &&
      (section !== "top_sessions" || sort === sessionsSortRef.current) &&
      (section !== "explorer" || explorer === explorerQueryRef.current);
    if (section === "recent_sessions") {
      const scope = JSON.stringify(filter);
      let entering = true;
      await recentSessions.activate(scope,
        cursor => {
          const restore = entering;
          entering = false;
          return statisticsReads.recentPage(scope, cursor, restore,
            () => requestSection(section,generation,filter,false,cursor) as Promise<RecentPage>);
        },
        () => { if (current()) setRecentPaint(last => ({generation, revision:last.revision + 1})); });
      return;
    }
    try {
      const payload = await requestSection(section, generation, filter);
      if (!current()) return;
      if (section === "source_options") setSourceChoices(payload as string[]);
      else {
        if (section === "statistics_distribution") {
          const rows = (payload as StatisticsDistribution).sources;
          setSourceChoices(current => Array.from(new Set([...current,...rows.flatMap(row => row.name ? [row.name] : [])])));
        }
        applySection(section, payload, null);
      }
    } catch (error) {
      if (current()) applySection(section, null, error);
    }
  }

  useEffect(() => {
    if (!sectionLoad || !isCurrentGeneration(sectionLoad.generation)) return;
    for (const section of PAGE_SECTIONS[pageRef.current]) {
      void loadSection(section, sectionLoad.generation, sectionLoad.filter);
    }
  }, [sectionLoad]);

  const controllerRef = useRef(
    createLoadController({
      invokeCommand: trackedRead,
      coreCommand: () => {
        if (pageRef.current === "overview") return "statistics_summary";
        if (pageRef.current === "status") return "dashboard_interactive";
        return null;
      },
      onStart: (generation, state, filter) => {
        recentSessions.version++;
        const scope = { generation, state, filter, page: pageRef.current };
        scopeRef.current = scope;
        const revision = updateRuntime(() => scopeRef.current === scope && pageRef.current === scope.page);
        if (["overview", "records", "sessions"].includes(scope.page)) statisticsReads.begin(revision);
        else statisticsReads.invalidate();
        setActiveLoad(scope);
        if (pageRef.current !== "overview" && pageRef.current !== "status") setSecondary({});
        setLoadError(null);
        setSlow(false);
      },
      onSectionsOnly: (generation, filter) => setSectionLoad({ generation, filter }),
      onSlow: () => setSlow(true),
      onFail: (generation, error) => {
        if (!isCurrentGeneration(generation)) return;
        const parsed = normalizeInvokeError(error);
        setCommandError(parsed);
        setLoadError(parsed.message);
        setSlow(false);
      },
      onSummary: (generation, value, filter) => {
        const applied = scopeRef.current;
        if (!applied || applied.generation !== generation || !isCurrentGeneration(generation)) return;
        setSummary({ generation, value, filter, state: applied.state });
        setSlow(false);
        setLoadError(null);
        setSecondary({});
        setSectionLoad({ generation, filter });
      },
      onSnapshot: (generation, next, appliedFilter) => {
        if (!isCurrentGeneration(generation)) return;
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
        setSnapshot({ ...next, generation, appliedFilter, page: pageRef.current });
        setSourceChoices(next.sources.map(row => row.source));
        setSlow(false);
        setLoadError(null);
        setSecondary({});
        setSectionLoad({ generation, filter: appliedFilter });
      },
    }),
  );

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  useEffect(() => {
    if (!job) return;
    let current = true;
    void updateRuntime(() => current);
    return () => { current = false; };
  }, [job?.status]);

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
    void savePrefs(toPrefsDto(theme, locale, autoRefreshMs, recordTrail[0]?.previous ?? filter)).catch((error) => {
      setCommandError(normalizeInvokeError(error));
    });
  }, [prefsReady, theme, locale, autoRefreshMs, filter]);

  useEffect(() => {
    if (!prefsReady || page === "quota") {
      return;
    }
    const refresh = createAutoRefreshController(autoRefreshMs, refreshCurrent);
    return () => refresh.stop();
  }, [prefsReady, autoRefreshMs, page]);

  useEffect(() => {
    if (!prefsReady) {
      return;
    }
    setSlow(false);
    if (page === "quota") {
      statisticsReads.invalidate();
      controllerRef.current.generation++;
      const ids = controllerRef.current.inflightIds.splice(0);
      if (ids.length) void invokeCommand("cancel_queries", { request: { request_ids: ids } });
      return;
    }
    void controllerRef.current.loadDashboardProgressive(filter);
  }, [filter, prefsReady, page, logsSession]);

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
          if (pageRef.current !== "quota") refreshCurrent();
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
    today: copy.rangeToday,
    rolling24h: copy.rangeRolling,
    "1d": copy.range1d,
    "7d": copy.range7d,
    "30d": copy.range30d,
    all: copy.rangeAll,
    custom: copy.rangeCustom,
  };

  const sourceOptions = useMemo(() => {
    const ids = new Set(sourceChoices);
    if (filter.source) {
      ids.add(filter.source);
    }
    return [...ids];
  }, [sourceChoices, filter.source]);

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
    if (!currentLoad) return;
    setSecondary((current) => ({ ...current, explorer: loadingSection() }));
    await loadSection("explorer", currentLoad.generation, currentLoad.filter);
  }

  async function handleSessionsSort(sort: "tokens" | "duration" | "cost"): Promise<void> {
    setSessionsSort(sort);
    sessionsSortRef.current = sort;
    if (!currentLoad) return;
    setSecondary((current) => ({ ...current, top_sessions: loadingSection() }));
    await loadSection("top_sessions", currentLoad.generation, currentLoad.filter);
  }

  function changeSelection(update: (base: FilterState) => FilterState) {
    restoreDrill.current = null;
    const base = recordTrail[0]?.previous ?? filter;
    setRecordTrail([]);
    setFilter(update(base));
  }

  function applyRecordDrill(drill: RecordDrill) {
    if (JSON.stringify(recordTrail.at(-1)?.filter) === JSON.stringify(drill.filter)) return;
    const next = applyRecordDrills(filter, [drill]);
    if (drill.filter.since) {
      next.parentRange = filter.parentRange ?? filter.range;
      next.range = "custom";
    }
    next.asOf = filter.asOf ?? activeLoad?.filter.as_of ?? new Date().toISOString();
    setRecordTrail([...recordTrail, { ...drill, previous: filter, view: recordView }]);
    setFilter(next);
    if (!drill.calendar) document.getElementById("logs")?.focus();
  }

  function undoRecordDrill() {
    const last = recordTrail.at(-1);
    if (!last) return;
    restoreDrill.current = last;
    setRecordView(last.view);
    setRecordTrail(recordTrail.slice(0, -1));
    setFilter(last.previous);
  }

  function restoreDrillFocus(calendar: boolean) {
    const last = restoreDrill.current;
    if (!last || Boolean(last.calendar) !== calendar || scopeRef.current?.state !== last.previous ||
        filterRef.current !== last.previous || pageRef.current !== "records") return;
    const selector = last.calendar ? "#heatmap [data-date]" :
      last.filter.model || last.filter.source ? "#record-chart [data-rank]" : "#record-chart [data-period]";
    const target = Array.from(document.querySelectorAll<HTMLButtonElement>(selector)).find(el =>
      last.calendar ? el.dataset.date === last.calendar :
      el.hasAttribute("data-rank") ? el.querySelector("span")?.textContent === (last.filter.model ?? last.filter.source) :
      el.getAttribute("aria-label")?.startsWith(last.label + " · "));
    if (!target) return;
    restoreDrill.current = null;
    if (document.activeElement === document.body || document.activeElement?.closest(".record-drill")) target.focus();
  }

  useEffect(() => {
    if (secondary.heatmap?.status === "ready") restoreDrillFocus(true);
  }, [secondary.heatmap]);

  function handleHeatmapDate(date: string) {
    if (recordTrail.at(-1)?.calendar === date) undoRecordDrill();
    else applyRecordDrill({filter: { since: date, until: date }, calendar: date, label: date});
  }


  const currentLoad = activeLoad?.page === page && activeLoad.state === filter ? activeLoad : null;
  function openSession(id: string, label: string, applied: FilterDto, recent = false) {
    const state = { ...filter, asOf: applied.as_of ?? filter.asOf };
    rankOrigin.current = { id, label, state, recent };
    setFilter(state);
    emitLogsNavigationIntent(id);
  }
  const needsCore = page === "overview" || page === "status";
  const canExport = currentLoad !== null && !loadError &&
    (!needsCore || (page === "overview" ? summary : snapshot)?.generation === currentLoad.generation);

  async function handleExportCsv(): Promise<void> {
    if (!canExport || !currentLoad || currentLoad.generation !== controllerRef.current.generation || exporting) return;
    const { generation } = currentLoad;
    const globalSelection = recordTrail[0]?.previous;
    const appliedFilter = globalSelection
      ? rangeToFilterDto({ ...globalSelection, asOf: currentLoad.filter.as_of ?? globalSelection.asOf })
      : currentLoad.filter;
    const isCurrent = () => isCurrentGeneration(generation) && sessionsSort === sessionsSortRef.current;
    const parts = globalSelection ? {} : { ...secondary };
    const required = ["trends_daily", "top_sessions"] as const;
    setExporting(true);
    try {
      const breakdowns = !globalSelection && snapshot?.generation === generation ? snapshot : queue(
        `${generation}:dashboard_usage`, async () => {
          if (!isCurrent()) return null;
          const requestId = allocateRequestId();
          trackRequestId(requestId);
          return invokeCommand<UsageSnapshot>("dashboard_usage", {
            request: { request_id: requestId, filter: appliedFilter, window: windowFromState(globalSelection ?? currentLoad.state) },
          });
        },
      );
      const exportSummary = !globalSelection && summary?.generation === generation ? summary.value
        : requestSection("statistics_summary",generation,appliedFilter,true) as Promise<StatisticsSummary>;
      const missingSections = required.map(async (key) => {
        if (key === "top_sessions" || parts[key]?.status !== "ready") {
          const payload = await requestSection(key, generation, appliedFilter, true);
          parts[key] = { status: "ready", payload };
        }
      });
      const [exportSnapshot, totals] = await Promise.all([breakdowns, exportSummary, ...missingSections]);
      if (!exportSnapshot || !isCurrent()) return;
      await saveAnalyticsCsv(buildAnalyticsCsv({
        home_overview: { summary: csvSummary(totals) },
        trends_daily: readSection<DailyTrendPoint[]>(parts, "trends_daily").payload ?? [],
        projects: exportSnapshot.projects, models: exportSnapshot.models, sources: exportSnapshot.sources,
        top_sessions: readSection<TopSessionRow[]>(parts, "top_sessions").payload ?? [],
      }, locale));
    } catch (error) {
      if (generation === controllerRef.current.generation) setCommandError(normalizeInvokeError(error));
    } finally {
      setExporting(false);
    }
  }

  const renderedPage = page === "overview" ? (currentLoad && summary?.generation === currentLoad.generation ? page : null)
    : needsCore ? snapshot?.page : activeLoad?.page;
  useEffect(() => {
    if (!anchor || renderedPage !== page) return;
    document.getElementById(anchor)?.scrollIntoView?.({ block: "start" });
  }, [anchor, page, renderedPage]);

  useEffect(() => {
    if (page !== "sessions" || !focusRank.current || secondary.top_sessions?.status !== "ready") return;
    const row = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-session-id]")).find(el => el.dataset.sessionId === focusRank.current);
    if (row) { row.focus(); focusRank.current = ""; }
  }, [page, secondary.top_sessions]);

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
                    // Direct navigation follows the current selection. History and the explicit
                    // back action restore the session's original selection and focus.
                    if (page === "records" && item.id === "sessions" && rankOrigin.current &&
                        JSON.stringify(recordTrail[0]?.previous ?? filter) !== JSON.stringify(rankOrigin.current.state)) {
                      rankOrigin.current = null;
                    }
                    if (page === "records" && item.id !== "records" && recordTrail.length) {
                      setFilter(recordTrail[0].previous);
                      setRecordTrail([]);
                    }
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
                onClick={() => {
                  statisticsReads.invalidate();
                  setFilter(current => ({ ...current, asOf: new Date().toISOString() }));
                }}>
                {copy.refreshRange}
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
              disabled={!canExport || exporting}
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
              onFocus={() => { if (page === "overview" && currentLoad) void loadSection("source_options",currentLoad.generation,currentLoad.filter); }}
              value={filter.source ?? ""}
              onChange={(event) =>
                changeSelection((current) => ({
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
              {(filter.range === "1d" ? ["1d" as const, ...RANGES] : RANGES).map((range) => (
                <button
                  key={range}
                  type="button"
                  className={filter.range === range ? "active" : ""}
                  aria-pressed={filter.range === range}
                  data-testid={`range-${range}`}
                  onClick={() => {
                    changeSelection((current) => applyRange(current, range));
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
                    changeSelection((current) => ({ ...current, range: "custom", parentRange: undefined, since: event.target.value }))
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
                    changeSelection((current) => ({ ...current, range: "custom", parentRange: undefined, until: event.target.value }))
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
            <button type="button" className="btn" onClick={refreshCurrent}>
              {copy.retry}
            </button>
          </div>
        ) : null}
        {page === "quota" && <QuotaPage copy={copy} />}
        {page !== "quota" && renderedPage === page ? (
          <div data-testid="core-blocks">
            {page === "overview" && summary && (
              <OverviewPanel
                summary={summary.value} period={summary.filter} locale={locale} copy={copy}
                distribution={readSection<StatisticsDistribution>(secondary, "statistics_distribution")}
                onFilter={(key,value) => changeSelection(current => ({...current,[key]: value && current[key] !== value ? value : undefined}))}
                onViewAll={() => changeSelection(current => applyRange(current, "all"))}
                onRetry={() => {
                  if (currentLoad) void loadSection("statistics_distribution", currentLoad.generation, currentLoad.filter);
                }}
              />
            )}
            {page === "records" && recordsQuery && (
              <div id="records">
                <h1 className="section-title">{copy.navRecords}</h1>
                <RecordChart read={statisticsReads.read} filter={recordsQuery.filter} schedule={queue} locale={locale} trail={recordTrail}
                  view={recordView} onViewChange={setRecordView} onDrill={applyRecordDrill} onUndo={undoRecordDrill} onReady={() => restoreDrillFocus(false)} />
                <HeatmapPanel
                  status={readSection<HeatmapPoint[]>(secondary, "heatmap").status}
                  rows={readSection<HeatmapPoint[]>(secondary, "heatmap").payload}
                  reason={readSection<HeatmapPoint[]>(secondary, "heatmap").error}
                  since={filter.range === "custom" ? filter.since : undefined}
                  until={filter.range === "custom" ? filter.until : undefined}
                  selectedDate={recordTrail.at(-1)?.calendar}
                  copy={copy}
                  onDateClick={handleHeatmapDate}
                />
                {recordTrail.length > 0 && <div className="record-drill"><strong>{recordTrail.map(item => item.label).join(" › ")}</strong>
                  <button type="button" className="btn" onClick={undoRecordDrill}>{copy.logsUndo}</button></div>}
                <LogsPage read={statisticsReads.read} query={recordsQuery} schedule={queue} session={logsSession} sessionLabel={rankOrigin.current?.label}
                  backLabel={rankOrigin.current?.recent ? copy.recentBack : copy.rankBack}
                  onRankBack={rankOrigin.current ? () => { window.location.hash = "sessions"; } : undefined}
                  onClearSession={() => { rankOrigin.current = null; setLogsSession(""); }} copy={copy} />
              </div>
            )}
            {page === "sessions" && (
              <div id="sessions">
                <h1 className="section-title">{copy.navSessions}</h1>
                {currentLoad && <SessionAnalysisPanel result={readSection<SessionAnalysis>(secondary, "session_analysis")}
                  filter={currentLoad.filter} locale={locale} copy={copy} onRetry={() => void loadSection("session_analysis", currentLoad.generation, currentLoad.filter)} />}
                <div className="session-layout">
                  <TopSessionsPanel
                    status={readSection<TopSessionRow[]>(secondary, "top_sessions").status}
                    rows={readSection<TopSessionRow[]>(secondary, "top_sessions").payload}
                    sort={sessionsSort}
                    reason={readSection<TopSessionRow[]>(secondary, "top_sessions").error}
                    copy={copy}
                    onSortChange={(sort) => void handleSessionsSort(sort)}
                    onSessionClick={(session) => {
                      const row = readSection<TopSessionRow[]>(secondary, "top_sessions").payload?.find(item => item.session_id === session);
                      if (!row || !currentLoad) return;
                      const label = readableSessionLabel(row) || row.project_label || [row.source, copy.unnamedSession].filter(Boolean).join(" ");
                      openSession(session, label, currentLoad.filter);
                    }}
                  />
                  <HourOfWeekPanel
                    status={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").status}
                    cells={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").payload}
                    reason={readSection<HourOfWeekCell[]>(secondary, "hour_of_week").error}
                    copy={copy}
                  />
                </div>
                {currentLoad && <RecentSessionsPanel list={recentSessions} revision={recentPaint.generation === currentLoad.generation ? recentPaint.revision : 0} filter={currentLoad.filter}
                  locale={locale} onOpen={(id,label) => openSession(id,label,currentLoad.filter,true)} />}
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
            {page === "status" && snapshot?.sync_command_center && snapshot.diagnostics && (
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
                <TrendsPanel trends={snapshot.trends} copy={copy} timezone={snapshot.appliedFilter.timezone} />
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
