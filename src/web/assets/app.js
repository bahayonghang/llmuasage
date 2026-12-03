import { formatDateTime, formatIsoDate, normalizeIsoDateValue, parseIsoDate, utcCalendarDate } from './data/format.js';
import { UI_COPY, getLocale, getShellCopy, onLocaleChange, setLocale } from './copy.js';
import {
  buildContext,
  buildExplorerQuery,
  buildFilterQuery,
  clearLiveRequestCache,
  loadDashboardInteractiveSnapshot,
  loadDashboardSecondarySections,
  loadDashboardSnapshot,
  loadExplorer,
} from './data.js';
import { panelFingerprint, stableSerialize } from './data/render-key.js';
import {
  SECONDARY_SECTIONS,
  createSecondaryQueue,
  pageForAnchor,
  secondaryPlan,
  armDashboardCoreDeadline,
  classifyDashboardError,
  createDashboardLoadState,
  dashboardLocaleRenderMode,
  isDegradedSectionPayload,
  isNewerSyncRun,
  reduceDashboardLoadState,
  runLoadersWithConcurrency,
} from './load-state.js';
import { renderHero } from './render/hero.js';
import { csvSummary, clearMarkup, distributionMarkup, periodReadout, summaryMarkup } from './render/statistics.js';
import { rangeDescription } from './render/overview.js';
import { renderDashboardLoadInstrument, renderSyncCommandCenter } from './render/sync-command-center.js';
import { renderTrends } from './render/trends.js';
import { renderModels } from './render/models.js';
import { renderSources } from './render/sources.js';
import { renderHosts } from './render/hosts.js';
import { renderProjects } from './render/projects.js';
import { renderCosts } from './render/costs.js';
import { renderInsights } from './render/insights.js';
import {
  renderActivity,
  renderCompare,
  renderOptimize,
  renderTools,
} from './render/behavior.js';
import { renderExplorer } from './render/explorer.js';
import { renderSummaryCards } from './render/summary-cards.js';
import { fetchRecordDistribution } from './data/fetch.js';
import { renderSessionAnalysis } from './render/session-analysis.js';
import { RecentSessions, renderRecentSessions } from './render/recent-sessions.js';
import { loadJson } from './data/fetch.js';
import { renderRecordChart } from './render/records.js';
import { renderCalendarHeatmap } from './render/calendar-heatmap.js';
import { renderTrendsDaily } from './render/trends-daily.js';
import { renderTopSessions } from './render/top-sessions.js';
import { HOME_PANELS, renderOverviewNotice, renderPanelFailure } from './render/overview.js';
import { renderHourOfWeek } from './render/hour-of-week.js';
import { loadInitialLogs, resetLogsViewer, setupLogsViewer } from './render/logs-viewer.js';
import { downloadAnalyticsCsv } from './csv-export.js';
import { applyDomI18n, bindI18nDomSync } from './i18n.js';
import { initTheme, toggleTheme } from './theme.js';
import { setRenderer, setRuntimeState } from './runtime.js';

window.__LLMUSAGE_BOOTSTRAP__?.claim?.();

const logger = window.console;
const DEFAULT_TREND_WINDOW = 'day';
const VALID_TREND_WINDOWS = new Set(['day', 'week', 'month', 'all']);
const DEFAULT_RANGE_PRESET = 'today';
const CUSTOM_RANGE_PRESET = 'custom';
const VALID_RANGE_PRESETS = new Set(['today', 'rolling24h', '1d', '7d', '30d', 'all', CUSTOM_RANGE_PRESET]);
const RANGE_TO_TREND_WINDOW = Object.freeze({ today: 'day', rolling24h: 'day', '1d': 'day', '7d': 'week', '30d': 'month', all: 'all' });
const TREND_WINDOW_TO_RANGE = Object.freeze({ day: '1d', week: '7d', month: '30d', all: 'all' });
const AUTO_REFRESH_STORAGE_KEY = 'llmusage:autoRefreshMs';
const VALID_AUTO_REFRESH_MS = new Set([0, 30000, 60000]);
const SECONDARY_LOAD_CONCURRENCY = 2;
const JOB_POLL_INTERVAL_MS = 900;
const JOB_FAST_POLL_DURATION_MS = 30 * 60 * 1000;
const JOB_SLOW_POLL_INTERVAL_MS = 30000;
const DEFAULT_EXPLORER = Object.freeze({
  granularity: 'day',
  metric: 'attributed_cost_usd',
  groupBy: 'source',
  sessionId: '',
  toolName: '',
  toolKind: '',
  tokenType: '',
  limit: 8,
  includeOther: true,
  includeNonTool: true,
});
let dashboardState = null;

/*
 * ========================================================================
 * 步骤1：主入口
 * ========================================================================
 * 目标：
 * 1) 主题与语言先于数据生效，避免渲染过程中读到错误的 UI_COPY
 * 2) 按 live / snapshot 模式加载 dashboard 数据
 * 3) 调用 buildContext 派生渲染上下文
 * 4) 依次调用各区域 render 函数
 * 5) 设置侧边栏高亮、趋势窗口切换、JSON 导出、主题与语言切换
 */
async function main() {
  logger.info('llmusage dashboard 启动');

  // 1.1 提前应用持久化的主题与 locale
  initTheme();
  applyDomI18n(document);
  bindI18nDomSync();

  const state = {
    mode: document.body?.dataset?.mode === 'snapshot' ? 'snapshot' : 'live',
    trendWindow: initialTrendWindowFromUrl(),
    rangePreset: document.body?.dataset?.mode === 'snapshot' ? 'all' : initialRangePresetFromUrl(),
    asOf: new URLSearchParams(window.location.search).get('as_of') || new Date().toISOString(),
    filters: readFiltersFromUrl(),
    explorer: document.body?.dataset?.mode === 'snapshot' ? { ...DEFAULT_EXPLORER } : initialExplorerStateFromUrl(),
    autoRefreshMs: readAutoRefreshPreference(),
    autoRefreshTimer: null,
    reloadPromise: null,
    reloadGeneration: 0,
    rangeReloadController: null,
    loadCompletionFrame: null,
    secondaryRefreshing: false,
    loadState: createDashboardLoadState(0),
    rawData: null,
    onSessionSortChange: updateExportButton,
    recordTrail: window.history.state?.recordTrail || [],
    recordMetric: 'tokens',
    recordSplit: 'model',
    reloadRecords: () => void loadDashboardProgressive(state).catch(error => renderBootstrapError(error, state)),
    onRecordDrill: (drill) => {
      if (JSON.stringify(state.recordTrail.at(-1)?.filter) === JSON.stringify(drill.filter)) return;
      state.recordTrail = [...state.recordTrail, { ...drill, metric: state.recordMetric, split: state.recordSplit }];
      window.history.pushState({ ...window.history.state, recordTrail: state.recordTrail }, '');
      state.reloadRecords();
      const logs = document.getElementById('logs');
      logs?.scrollIntoView({block: 'start'});
      logs?.focus({preventScroll:true});
    },
    undoRecordDrill: () => {
      if (window.history.state?.recordTrail?.length) window.history.back();
      else { state.recordTrail = state.recordTrail.slice(0,-1); state.reloadRecords(); }
    },
    onHeatmapDateChange: () => reloadDashboard(state, { invalidate: true }).catch((error) => renderBootstrapError(error, state)),
    expanded: {
      models: false,
      projects: false,
      costs: false,
    },
  };
  dashboardState = state;

  setRuntimeState(state);
  setRenderer(renderDashboard);
  syncFilterControls(state);
  const endpoint = document.getElementById('endpoint-host');
  if (endpoint) endpoint.textContent = window.location.host || getShellCopy('shell.endpoint.localFile');
  setupLocalStatistics(state);
  setupNavigation(state);
  setupFilterControls(state);
  setupExplorerControls(state);
  setupPanelToggles(state);
  setupExport(state);
  setupLogsViewer(state);
  setupSyncJob(state);
  setupAutoRefresh(state);
  setupThemeToggle();
  setupLocaleToggle(state);
  setupDashboardRetry(state);
  renderDashboardLoadInstrument(state.loadState);
  window.__LLMUSAGE_BOOTSTRAP__?.ready?.();
  onLocaleChange(() => {
    const renderMode = dashboardLocaleRenderMode(state);
    if (renderMode === 'error') {
      renderBootstrapError(new Error(state.loadState.errorMessage || getShellCopy('shell.load.errorDetail')), state);
      return;
    }
    if (renderMode === 'data') {
      renderDashboard(state.rawData);
      if (state.page === 'sessions' && state.recentSessions) paintRecentSessions(state);
      updateSyncButton(state);
    }
    renderDashboardLoadInstrument(state.loadState);
  });

  try {
    // 1.2 live 首屏先加载 interactive core；snapshot 保持完整载入。
    if (state.mode === 'snapshot') {
      await reloadDashboard(state);
    } else {
      await loadDashboardProgressive(state);
    }

    logger.info('llmusage dashboard 渲染完成');
  } catch (error) {
    logger.error('llmusage dashboard 数据加载失败', error);
    renderBootstrapError(error);
  }
}

async function loadDashboardData(state) {
  logger.info('开始加载 dashboard 数据');
  let snapshot = await loadDashboardSnapshot(state);
  if (state.mode !== 'snapshot' && (!hasUsableExplorer(snapshot) || !isDefaultExplorerState(state))) {
    snapshot = { ...snapshot };
    try {
      snapshot.explorer = await loadExplorer(state);
    } catch (error) {
      logger.warn('/api/explorer degraded', error);
      snapshot.explorer = degradedExplorerPayload(error);
    }
  }
  logger.info('完成 dashboard 数据加载');
  return snapshot;
}

function hasUsableExplorer(snapshot) {
  return Boolean(snapshot?.explorer?.support || snapshot?.explorer?.rows || snapshot?.explorer?.series);
}

function isDefaultExplorerState(state) {
  const explorer = { ...DEFAULT_EXPLORER, ...(state?.explorer || {}) };
  return (
    explorer.granularity === DEFAULT_EXPLORER.granularity
    && explorer.metric === DEFAULT_EXPLORER.metric
    && explorer.groupBy === DEFAULT_EXPLORER.groupBy
    && !explorer.sessionId
    && !explorer.toolName
    && !explorer.toolKind
    && !explorer.tokenType
    && clampExplorerLimit(explorer.limit) === DEFAULT_EXPLORER.limit
    && explorer.includeOther !== false
    && explorer.includeNonTool !== false
  );
}

function stableFilterKey(filters = {}) {
  const params = new URLSearchParams();
  for (const key of ['source', 'model', 'project_hash', 'host', 'host_id', 'timezone']) {
    if (filters[key]) {
      params.set(key, filters[key]);
    }
  }
  return params.toString();
}

function sameStableFilters(left, right) {
  return stableFilterKey(left) === stableFilterKey(right);
}

function mergeCoreSnapshot(previous, core, options = {}) {
  return {
    ...(previous || {}),
    statistics: core?.statistics,
    statistics_distribution: null,
    source_summary: core?.source_summary,
    resolved_range: core?.resolved_range,
    access: core?.access,
    overview: core?.overview,
    trends: core?.trends,
    models: core?.models,
    sources: core?.sources,
    hosts: core?.hosts,
    projects: core?.projects,
    costs: core?.costs,
    health: core?.health,
    diagnostics: core?.diagnostics,
    sync_command_center: core?.sync_command_center,
    _meta: {
      ...((previous && previous._meta) || {}),
      secondary_refreshing: Boolean(options.secondaryRefreshing),
    },
  };
}

/*
 * 面板级 dirty-check 注册表：每个渲染入口先比对"本面板数据指纹"，
 * 未变则跳过 DOM 写入。指纹由 data/render-key.js 计算（稳定序列化 +
 * 易变字段剔除，key 含 locale——locale 切换令指纹自然失效，无需特判）。
 */
const panelFingerprintCache = new Map();

function renderPanel(panel, fingerprint, render) {
  if (fingerprint && panelFingerprintCache.get(panel) === fingerprint) {
    return false;
  }
  render();
  if (fingerprint) {
    panelFingerprintCache.set(panel, fingerprint);
  }
  return true;
}

function jobFingerprintPart(snapshot) {
  if (!snapshot) return null;
  return {
    status: snapshot.status,
    job_id: snapshot.job_id,
    summary: snapshot.summary,
    started_at: snapshot.started_at,
    finished_at: snapshot.finished_at,
    last_event: snapshot.last_event ?? null,
  };
}

function renderRecords(rawData, state) {
  if (state?.page !== 'records') return;
  const root = document.getElementById('record-chart');
  if (!root) return;
  const data = rawData?.record_distribution;
  const status = state.mode === 'snapshot' ? 'snapshot' : data?.support?.level === 'degraded' ? 'error' : !data || data?.support?.level === 'loading' ? 'loading' : 'ready';
  renderRecordChart(root, {
    data, status, error: data?.support?.reason, locale: getLocale(), timezone: state.filters?.timezone,
    trail: state.recordTrail, metric: state.recordMetric || 'tokens', split: state.recordSplit || 'model',
    onDrill: state.onRecordDrill, onUndo: state.undoRecordDrill, onRetry: state.reloadRecords,
    onChange: (name, value) => {
      state[name === 'metric' ? 'recordMetric' : 'recordSplit'] = value;
      void refreshRecordChart(state);
    },
  });
}
async function refreshRecordChart(state) {
  const generation = state.reloadGeneration;
  const version = (state.recordVersion || 0) + 1;
  state.recordVersion = version;
  state.rawData.record_distribution = secondaryLoadingPayload('record_distribution');
  renderRecords(state.rawData, state);
  const current = () => generation === state.reloadGeneration && version === state.recordVersion && state.page === 'records';
  try {
    const payload = await state.enqueueSecondary(() => fetchRecordDistribution(state, {signal: state.rangeReloadController.signal}), true);
    if (current()) state.rawData.record_distribution = payload;
  } catch (error) {
    if (current()) state.rawData.record_distribution = secondaryFailurePayload('record_distribution', error);
  }
  if (current()) renderRecords(state.rawData, state);
}
function paintRecentSessions(state) {
  const root = document.getElementById('recent-sessions');
  if (root && state.page === 'sessions') renderRecentSessions(root, state.recentSessions, {
    locale: getLocale(), timezone: state.filters?.timezone, snapshot: state.mode === 'snapshot',
    onOpen: (id,label) => state.openRankedSession(id,label,'recent'),
  });
}

function refreshRecentSessions(state, controller) {
  const query = buildFilterQuery(state, {includeWindow:false});
  const list = state.recentSessions ??= new RecentSessions();
  return list.activate(query, cursor => {
    const version = list.version;
    return state.enqueueSecondary(async () => {
      const params = new URLSearchParams(query);
      params.set('page_size', '20');
      if (cursor) params.set('cursor', cursor);
      const cached = state.recentSessionPage;
      const revalidate = cursor && cached?.cursor === cursor && cached.query === query;
      if (revalidate) params.set('validate_cursor', 'true');
      const page = await loadJson('/api/statistics/recent-sessions?' + params, {signal:controller.signal});
      if (revalidate && page === null) return cached.page;
      if (version === list.version && !controller.signal.aborted) {
        state.recentSessionPage = {query, cursor:page.first_cursor ?? cursor, page};
      }
      return page;
    });
  }, () => paintRecentSessions(state));
}

function renderSessions(raw, state) {
  if (state?.page !== 'sessions') return;
  const root = document.getElementById('session-analysis');
  if (!root) return;
  const data = raw?.session_analysis;
  const status = state.mode === 'snapshot' ? 'snapshot' : data?.support?.level === 'degraded' ? 'error' : data?.summary ? 'ready' : 'loading';
  renderSessionAnalysis(root, { data, status, locale: getLocale(), timezone: state.filters?.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone,
    scope: [rangeDescription(raw, state), state.filters?.source, state.filters?.model, state.filters?.host_id, state.filters?.project_hash].filter(Boolean).join(' · '),
    onRetry: () => void retryHomePanel(state, 'session_analysis') });
}

function renderDashboard(rawData) {
  renderSessions(rawData,dashboardState);
  if (dashboardState?.page === 'sessions' && dashboardState.mode === 'snapshot') paintRecentSessions(dashboardState);
  renderRecords(rawData, dashboardState);
  renderPrimaryDashboard(rawData);
  renderBehaviorSections(rawData);
  renderExplorerPanel(rawData);
  renderOverviewNotice(rawData, dashboardState);
  updateExportButton(dashboardState);
}

function renderPrimaryDashboard(rawData) {
  const context = buildContext(rawData);
  const locale = getLocale();
  const expanded = dashboardState?.expanded || {};
  syncFilterControls(dashboardState, context);
  const page = dashboardState?.page;
  if (page === 'overview' && rawData.statistics) {
    renderLocalStatistics(rawData, dashboardState);
    return;
  }
  if (page === 'status') {
    refreshSyncCommandCenter(dashboardState);
    renderPanel('insights', panelFingerprint('insights', rawData, { locale }), () => renderInsights(context));
  }
  if (page && page !== 'overview' && page !== 'status') return;

  renderDashboardHero(rawData, context, dashboardState);
  renderActiveJobDiagnostic(dashboardState);
  const timeZone = dashboardState?.filters?.timezone;
  renderPanel('trends', panelFingerprint('trends', rawData, { locale, extra: timeZone }), () => renderTrends(context, timeZone));
  renderPanel(
    'models',
    panelFingerprint('models', rawData, { locale, extra: { expanded: Boolean(expanded.models) } }),
    () => renderModels(context, dashboardState),
  );
  renderPanel('sources', panelFingerprint('sources', rawData, { locale }), () => renderSources(context));
  renderPanel('hosts', panelFingerprint('hosts', rawData, { locale }), () => renderHosts(context));
  renderPanel(
    'projects',
    panelFingerprint('projects', rawData, { locale, extra: { expanded: Boolean(expanded.projects) } }),
    () => renderProjects(context, dashboardState),
  );
  renderPanel(
    'costs',
    panelFingerprint('costs', rawData, { locale, extra: { expanded: Boolean(expanded.costs) } }),
    () => renderCosts(context, dashboardState),
  );
  syncPanelToggleControls(context, dashboardState);
}


function updateMarkup(id, markup) {
  const el = document.getElementById(id);
  if (el && el.dataset.markup !== markup) {
    el.innerHTML = markup;
    el.dataset.markup = markup;
  }
}

function renderLocalStatistics(raw, state) {
  const section = document.getElementById('statistics-overview');
  if (!section || state.statisticsQuery !== buildFilterQuery(state)) return;
  section.hidden = false;
  const locale = getLocale();
  const filters = state.filters || {};
  const scope = document.getElementById('statistics-scope');
  if (scope) scope.textContent = [rangeDescription(raw,state), filters.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone,
    filters.source || getShellCopy('shell.filters.allSources'), filters.model, filters.host_id || filters.host, filters.project_hash].filter(Boolean).join(' · ');
  updateMarkup('statistics-clear', clearMarkup(filters,locale));
  updateMarkup('statistics-summary', summaryMarkup(raw.statistics,locale,filters.timezone));
  const dist = raw.statistics_distribution;
  updateMarkup('statistics-distribution', distributionMarkup(dist,dist?.support?.level || (dist ? 'ready' : 'loading'),locale,{ ...filters, range: state.rangePreset }));
}

function setupLocalStatistics(state) {
  if (document.body.dataset.mode !== 'live') return;
  const section = document.getElementById('statistics-overview');
  if (!section) return;
  document.getElementById('legacy-overview').hidden = true;
  document.getElementById('overview-total').id = 'legacy-overview-total';
  section.hidden = false;
  const status = document.getElementById('status');
  const sourceDetails = document.getElementById('hero-meta');
  const syncDetails = document.getElementById('status-panel');
  status.querySelector('.section-head').after(sourceDetails, syncDetails);
  for (const id of ['trends','models','cost']) document.getElementById(id).dataset.page = 'status';
  section.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (!button) return;
    if (button.hasAttribute('data-stat-retry')) {
      button.disabled = true;
      void retryHomePanel(state,'statistics_distribution');
      return;
    }
    const key = button.dataset.statFilter;
    if (key !== 'model' && key !== 'source') return;
    state.filters = { ...state.filters, [key]: state.filters?.[key] === button.dataset.value ? '' : button.dataset.value };
    syncFilterControls(state);
    void reloadDashboardFastRange(state).catch(error => logger.warn('Statistics filter failed',error));
  });
  section.addEventListener('input', event => {
    const slider = event.target;
    if (!slider.matches('[data-stat-period]')) return;
    const bucket = state.rawData?.statistics_distribution?.periods?.[Number(slider.value)];
    if (!bucket) return;
    slider.setAttribute('aria-valuetext', bucket.label);
    section.querySelector('[data-stat-readout]').textContent = periodReadout(bucket,getLocale());
  });
}

function renderDashboardHero(rawData, context, state) {
  const extra = { timezone: state?.filters?.timezone, job: jobFingerprintPart(state?.activeJobSnapshot) };
  renderPanel('hero', panelFingerprint('hero', rawData, { locale: getLocale(), extra }), () => renderHero(context, state));
}

const SECONDARY_SECTION_RENDERERS = {
  activity: renderActivity,
  tools: renderTools,
  optimize: renderOptimize,
  compare: renderCompare,
  home_overview: renderSummaryCards,
  heatmap: renderCalendarHeatmap,
  trends_daily: renderTrendsDaily,
  top_sessions: renderTopSessions,
  hour_of_week: renderHourOfWeek,
};

function secondaryPanelOptions(rawData, section) {
  const state = dashboardState;
  const extra = { refreshing: Boolean(rawData?._meta?.secondary_refreshing) };
  if (HOME_PANELS[section]) {
    extra.range = state?.rangePreset;
    extra.asOf = state?.asOf;
    extra.since = state?.filters?.since;
    extra.until = state?.filters?.until;
    extra.timezone = state?.filters?.timezone;
  }
  if (section === 'top_sessions') {
    extra.pending = state?.loadState?.phase === 'core_pending' || state?.loadState?.settledSections?.includes(section) === false;
    extra.sort = state?.topSessionsSort;
    extra.appliedSort = state?.topSessionsAppliedSort;
    extra.loading = Boolean(state?.topSessionsLoading);
    extra.error = state?.topSessionsError;
  }
  return { locale: getLocale(), extra };
}

function renderSectionBody(section, renderer, rawData) {
  if (HOME_PANELS[section] && rawData[section]?.support?.level === 'degraded') {
    renderPanelFailure(section, dashboardState, rawData[section].support);
  } else {
    renderer(buildContext(rawData), dashboardState);
  }
}

function renderBehaviorSections(rawData) {
  for (const [section, renderer] of Object.entries(SECONDARY_SECTION_RENDERERS)) {
    if (dashboardState?.page && !secondaryPlan(dashboardState).includes(section)) continue;
    // 先算指纹、脏才 buildContext：数据未变时整条链零派生、零 DOM 写入
    renderPanel(section, panelFingerprint(section, rawData, secondaryPanelOptions(rawData, section)), () => renderSectionBody(section, renderer, rawData));
  }
}

function secondaryLoadingPayload(section) {
  const support = { supported: false, level: 'loading', reason: null };
  switch (section) {
    case 'activity': return { support, breakdown: [] };
    case 'tools': return { support, breakdown: [] };
    case 'optimize': return { support, findings: [], score: null, grade: null };
    case 'explorer': return { support, rows: [], series: [], totals: { value: 0 } };
    case 'compare': return { support, candidates: [], metrics: [], working_style: [] };
    case 'home_overview': return { support, summary: null, by_platform: {} };
    case 'heatmap': return { support, rows: [] };
    case 'trends_daily': return { support, rows: [] };
    case 'top_sessions': return { support, rows: [] };
    case 'hour_of_week': return { support, rows: [] };
    default: return { support };
  }
}

function secondaryFailurePayload(section, error) {
  const payload = secondaryLoadingPayload(section);
  return {
    ...payload,
    support: {
      supported: false,
      level: 'degraded',
      forbidden: [401, 403].includes(error?.status),
      timeout: [408, 504].includes(error?.status) || /timed? ?out|timeout|超时/i.test(error?.message || ''),
      reason: error?.message || 'Secondary dashboard section failed.',
    },
  };
}

function renderCurrentLoadState(state) {
  if (state.loadState?.phase === 'complete') {
    renderDashboardLoadInstrument({
      ...state.loadState,
      phase: 'secondary_loading',
      terminal: true,
    });
    if (state.loadCompletionFrame === null) {
      const generation = state.loadState.generation;
      state.loadCompletionFrame = window.requestAnimationFrame(() => {
        state.loadCompletionFrame = null;
        if (state.loadState?.phase !== 'complete' || state.loadState.generation !== generation) return;
        renderDashboardLoadInstrument(state.loadState);
        panelFingerprintCache.delete('syncCommandCenter');
        refreshSyncCommandCenter(state);
      });
    }
    return;
  }
  renderDashboardLoadInstrument(state.loadState);
}

async function loadInteractiveCore(state, generation, controller, options = {}) {
  if (document.body.dataset.mode === 'live' && (state.page === 'sessions' || state.page === 'records')) {
    return {};
  }
  let timedOut = false;
  const cancelDeadline = armDashboardCoreDeadline({
    setTimer: (callback, delay) => window.setTimeout(callback, delay),
    clearTimer: (timer) => window.clearTimeout(timer),
    onSlow: () => {
      if (generation !== state.reloadGeneration || controller.signal.aborted) return;
      state.loadState = reduceDashboardLoadState(state.loadState, { type: 'slow', generation });
      if (!options.silent) renderCurrentLoadState(state);
    },
    onTimeout: () => {
      timedOut = true;
      controller.abort();
    },
  });

  try {
    return await loadDashboardInteractiveSnapshot(state, {
      signal: controller.signal,
      scope: state.page === 'overview' ? 'statistics' : state.page === 'status' ? 'interactive' : 'usage',
      legacyFallback: false,
    });
  } catch (error) {
    if (timedOut) {
      const timeoutError = new Error(getShellCopy('shell.load.timeout'));
      timeoutError.dashboardErrorKind = 'timeout';
      throw timeoutError;
    }
    throw error;
  } finally {
    cancelDeadline();
  }
}

async function loadDashboardProgressive(state, options = {}) {
  const query = buildFilterQuery(state);
  if (!options.restoredEntry && state.recordBase && state.recordBase !== query) {
    state.recordTrail = [];
    window.history.replaceState({ ...window.history.state, recordTrail: [] }, '');
  }
  state.recordBase = query;
  const recentKey = buildFilterQuery(state, {includeWindow:false});
  if (state.recentSessions && state.recentSessions.key !== recentKey) {
    state.recentSessions.reset(recentKey);
    paintRecentSessions(state);
  }
  const generation = ++state.reloadGeneration;
  if (state.recentSessions) state.recentSessions.version++;
  if (state.loadCompletionFrame !== null) {
    window.cancelAnimationFrame(state.loadCompletionFrame);
    state.loadCompletionFrame = null;
  }
  state.rangeReloadController?.abort();
  const controller = new AbortController();
  state.rangeReloadController = controller;
  let returnDrill = options.returnDrill;
  if (returnDrill) {
    // Respect any focus the reader moves while the originating chart is loading.
    document.addEventListener('focusin', () => { returnDrill = null; }, { once: true, signal: controller.signal });
  }
  state.enqueueSecondary = createSecondaryQueue(SECONDARY_LOAD_CONCURRENCY, controller.signal);
  state.topSessionsLoading = false;
  state.topSessionsError = null;
  if (state.page === 'overview' && state.mode === 'live' && state.statisticsQuery !== query) {
    const section = document.getElementById('statistics-overview');
    if (section) section.hidden = true;
  }
  const previous = options.retainPrevious ? state.rawData : null;
  state.exportError = false;
  const previousLoad = state.loadState;
  state.secondaryRefreshing = Boolean(previous) && !options.silent;
  state.loadState = reduceDashboardLoadState(state.loadState, {
    type: 'retry',
    generation,
    startedAtMs: Date.now(),
  });
  updateExportButton(state);
  if (!options.silent) {
    renderOverviewNotice(state.rawData, state);
    renderCurrentLoadState(state);
  }
  if (previous && !options.silent) {
    state.rawData = {
      ...previous,
      _meta: { ...previous?._meta, secondary_refreshing: true },
    };
    renderBehaviorSections(state.rawData);
    renderExplorerPanel(state.rawData);
  }

  try {
    const core = await loadInteractiveCore(state, generation, controller, { silent: Boolean(options.silent) });
    if (generation !== state.reloadGeneration || controller.signal.aborted) return state.rawData;

    const target = window.location.hash || document.querySelector('aside nav a.active')?.dataset.target || '';
    const publicMode = core?.access?.mode === 'public_read_only';
    if (publicMode) showPage(state, 'overview', true);
    const sections = publicMode ? [] : secondaryPlan(state, target);
    const lastRun = core?.sync_command_center?.last_run;
    const previousJob = state.activeJobSnapshot;
    if (isTerminalJob(previousJob) && (core?.sync_command_center?.safety?.worker_lock === 'busy'
      || isNewerSyncRun(lastRun, previousJob))) {
      state.activeJobSnapshot = null;
      state.activeJobId = null;
    }
    state.loadState = reduceDashboardLoadState(state.loadState, { type: 'core_succeeded', generation, sections });
    state.statisticsQuery = core?.statistics ? query : null;
    state.rawData = mergeCoreSnapshot(previous, core, { secondaryRefreshing: state.secondaryRefreshing });
    if (core?.access?.mode === 'public_read_only') {
      state.secondaryRefreshing = false;
      syncExplorerControls(state);
      resetLogsViewer(state);
      syncUrlFromState(state);
      renderDashboard(state.rawData);
      renderDashboardLoadInstrument(state.loadState);
      updateSyncButton(state);
      return state.rawData;
    }
    if (state.page === 'sessions' && !options.silent) state.rawData.session_analysis = null;
    if (state.page === 'records' && !options.silent) {
      state.rawData.record_distribution = null;
      if (!options.preserveRecordPage) resetLogsViewer(state);
    }
    for (const section of SECONDARY_SECTIONS) {
      // Once the new core is visible, its overview must not show old range totals.
      if (!previous || (!options.silent && HOME_PANELS[section])) {
        state.rawData = { ...state.rawData, [section]: secondaryLoadingPayload(section) };
      }
    }
    syncUrlFromState(state);
    renderDashboard(state.rawData);
    if (!options.silent) renderCurrentLoadState(state);
    updateSyncButton(state);

    void settleSecondarySections(state, generation, controller, {
      silent: Boolean(options.silent),
      restoreFocus: returnDrill && (section => {
        if (!returnDrill || section !== (returnDrill.calendar ? 'heatmap' : 'record_distribution')) return;
        // Chromium can restore the old history entry's focus after the current layout.
        // Let the restored chart paint before focusing its control.
        requestAnimationFrame(() => requestAnimationFrame(() => {
          if (returnDrill && !controller.signal.aborted) restoreRecordDrillFocus(returnDrill, state.rawData);
        }));
      }),
    });
    return state.rawData;
  } catch (error) {
    if (generation !== state.reloadGeneration) return state.rawData;
    const errorKind = error.dashboardErrorKind || classifyDashboardError(error);
    if (errorKind === 'cancelled') return state.rawData;
    state.loadState = reduceDashboardLoadState(state.loadState, {
      type: 'failed',
      generation,
      errorKind,
      message: error?.message,
    });
    if (options.silent) {
      state.loadState = { ...previousLoad, generation };
      updateExportButton(state);
      throw error;
    }
    renderBootstrapError(error, state);
    throw error;
  }
}

async function settleSecondarySections(state, generation, controller, options = {}) {
  const available = loadDashboardSecondarySections(state, { signal: controller.signal });
  available.logs = () => loadInitialLogs(state);
  available.recent_sessions = async () => {
    await refreshRecentSessions(state, controller);
    if (['error','stale'].includes(state.recentSessions.status)) throw new Error(state.recentSessions.status);
  };
  const loaders = Object.fromEntries(state.loadState.plannedSections.map((key) => [key, available[key]]));
  const recordVersion = state.recordVersion || 0;
  const explorerVersion = state.explorerVersion || 0;
  await runLoadersWithConcurrency(loaders, SECONDARY_LOAD_CONCURRENCY, (section, payload, error) => {
    if (generation !== state.reloadGeneration || controller.signal.aborted) return;
    const sectionPayload = error ? secondaryFailurePayload(section, error) : payload;
    const degraded = isDegradedSectionPayload(sectionPayload);
    if (section !== 'logs' && (section !== 'record_distribution' || recordVersion === (state.recordVersion || 0)) && (section !== 'explorer' || explorerVersion === (state.explorerVersion || 0))) {
      state.rawData = { ...state.rawData, [section]: sectionPayload };
    }
    state.loadState = reduceDashboardLoadState(state.loadState, {
      type: 'secondary_settled',
      generation,
      section,
      degraded,
    });
    renderSecondarySection(section, state.rawData);
    if (!degraded) options.restoreFocus?.(section);
    if (HOME_PANELS[section]) renderOverviewNotice(state.rawData, state);
    if (!options.silent) renderCurrentLoadState(state);
    updateExportButton(state);
  }, load => load === available.recent_sessions ? load() : state.enqueueSecondary(load));
  if (generation !== state.reloadGeneration || controller.signal.aborted) return;
  state.secondaryRefreshing = false;
  state.rawData = {
    ...state.rawData,
    _meta: { ...state.rawData?._meta, secondary_refreshing: false },
  };
  renderBehaviorSections(state.rawData);
  renderExplorerPanel(state.rawData);
  renderOverviewNotice(state.rawData, state);
  renderCurrentLoadState(state);
}

function renderExplorerPanel(rawData) {
  if (dashboardState?.page && dashboardState.page !== 'explorer') return;
  renderPanel(
    'explorer',
    panelFingerprint('explorer', rawData, secondaryPanelOptions(rawData)),
    () => {
      // 先算指纹、脏才 buildContext：数据未变时整条链零派生、零 DOM 写入
      const context = buildContext(rawData);
      renderExplorer(context, dashboardState);
    },
  );
}

// secondary 到达回调：按 section 路由，只更新自己的 section。
function renderSecondarySection(section, rawData) {
  if (section === 'statistics_distribution') {
    if (rawData.statistics) renderLocalStatistics(rawData, dashboardState);
    return;
  }
  if (section === 'session_analysis') { renderSessions(rawData, dashboardState); return; }
  if (section === 'record_distribution') { renderRecords(rawData, dashboardState); return; }
  if (section === 'source_summary') {
    if (!Array.isArray(rawData.source_summary)) rawData.source_summary = undefined;
    renderDashboardHero(rawData, buildContext(rawData), dashboardState);
    renderOverviewNotice(rawData, dashboardState);
    return;
  }
  if (section === 'explorer') {
    renderExplorerPanel(rawData);
    return;
  }
  if (section === 'top_sessions') {
    const payload = rawData?.top_sessions;
    const support = Array.isArray(payload) ? null : payload?.support;
    if (support?.level !== 'loading' && support?.level !== 'degraded') {
      dashboardState.topSessionsAppliedSort = dashboardState.topSessionsSort || 'tokens';
      dashboardState.topSessionsLoading = false;
      dashboardState.topSessionsError = null;
    }
  }
  const renderer = SECONDARY_SECTION_RENDERERS[section];
  if (!renderer) return;
  renderPanel(section, panelFingerprint(section, rawData, secondaryPanelOptions(rawData, section)), () => renderSectionBody(section, renderer, rawData));
}

function isAbortError(error) {
  return error?.name === 'AbortError';
}

function syncControlFingerprint(state) {
  return [jobFingerprintPart(state?.activeJobSnapshot), Boolean(state?.syncActionPending), state?.syncActionError || state?.syncPollError || ''];
}

function renderActiveJobDiagnostic(state) {
  const line = document.getElementById('sync-job-failure');
  if (!line) return;
  const job = state?.activeJobSnapshot;
  const message = state?.mode !== 'snapshot' && state?.rawData?.access?.mode !== 'public_read_only'
    && job?.status === 'failed' ? job.error : '';
  line.textContent = message || '';
  line.hidden = !message;
}

function refreshSyncCommandCenter(state = dashboardState) {
  if (!state?.rawData || (state.page && state.page !== 'status')) return;
  const context = buildContext(state.rawData);
  renderActiveJobDiagnostic(state);
  renderDashboardHero(state.rawData, context, state);
  renderPanel(
    'syncCommandCenter',
    panelFingerprint('syncCommandCenter', state.rawData, { locale: getLocale(), extra: syncControlFingerprint(state) }),
    () => renderSyncCommandCenter(context, state),
  );
}

function appVersion() {
  return document.body?.dataset?.appVersion || 'unknown';
}

function readFiltersFromUrl() {
  const params = new URLSearchParams(window.location.search || '');
  const filters = {};
  for (const key of ['source', 'model', 'since', 'until', 'project_hash', 'host', 'host_id', 'timezone']) {
    const value = params.get(key);
    if (value && value !== 'all') {
      filters[key] = value;
    }
  }
  return filters;
}

function customTrendWindow(filters) {
  const days = (Date.parse(filters.until) - Date.parse(filters.since)) / 86400000 + 1;
  return days <= 2 ? 'day' : days <= 62 ? 'week' : 'all';
}

function initialTrendWindowFromUrl() {
  const params = new URLSearchParams(window.location.search || '');
  if (params.has('since') || params.has('until')) return customTrendWindow(Object.fromEntries(params));
  const requestedWindow = params.get('window');
  if (VALID_TREND_WINDOWS.has(requestedWindow)) {
    return requestedWindow;
  }
  return RANGE_TO_TREND_WINDOW[params.get('range')] || DEFAULT_TREND_WINDOW;
}

function initialRangePresetFromUrl() {
  const params = new URLSearchParams(window.location.search || '');
  const requested = params.get('range') || params.get('window');
  if (params.get('since') || params.get('until')) {
    return requested === 'rolling24h' ? requested : CUSTOM_RANGE_PRESET;
  }
  if (requested === 'day' || requested === '24h') return '1d';
  if (VALID_RANGE_PRESETS.has(requested)) return requested;
  return TREND_WINDOW_TO_RANGE[requested] || DEFAULT_RANGE_PRESET;
}

function initialExplorerStateFromUrl() {
  const params = new URLSearchParams(window.location.search || '');
  const next = { ...DEFAULT_EXPLORER };
  if (params.get('granularity')) next.granularity = params.get('granularity');
  if (params.get('metric')) next.metric = params.get('metric');
  if (params.get('group_by')) next.groupBy = params.get('group_by');
  if (params.get('session_id') || params.get('session')) {
    next.sessionId = params.get('session_id') || params.get('session');
  }
  if (params.get('tool_name') || params.get('tool')) {
    next.toolName = params.get('tool_name') || params.get('tool');
  }
  if (params.get('tool_kind')) next.toolKind = params.get('tool_kind');
  if (params.get('token_type')) next.tokenType = params.get('token_type');
  if (params.get('limit')) {
    next.limit = clampExplorerLimit(params.get('limit'));
  }
  if (params.has('include_other')) {
    next.includeOther = parseQueryBool(params.get('include_other'));
  }
  if (params.has('is_tool')) {
    next.includeNonTool = !parseQueryBool(params.get('is_tool'));
  }
  return next;
}

function readAutoRefreshPreference() {
  try {
    const stored = Number(window.localStorage?.getItem(AUTO_REFRESH_STORAGE_KEY) || 0);
    return VALID_AUTO_REFRESH_MS.has(stored) ? stored : 0;
  } catch (_) {
    return 0;
  }
}

function degradedExplorerPayload(error) {
  return {
    support: {
      supported: false,
      level: 'degraded',
      reason: error?.message || 'Explorer query failed; fixed dashboard panels are still available.',
      strategy: 'unknown',
    },
    warning: error?.message || 'Explorer query failed.',
    granularity: 'day',
    metric: 'attributed_cost_usd',
    group_by: 'source',
    limit: 8,
    include_other: true,
    totals: { value: 0 },
    rows: [],
    series: [],
  };
}

function persistAutoRefreshPreference(value) {
  try {
    window.localStorage?.setItem(AUTO_REFRESH_STORAGE_KEY, String(value));
  } catch (_) {
    /* localStorage may be unavailable in restricted contexts. */
  }
}

function renderBootstrapError(error, state = dashboardState) {
  if (state?.loadState?.phase !== 'error') {
    state.loadState = reduceDashboardLoadState(state.loadState, {
      type: 'failed',
      generation: state.loadState?.generation,
      errorKind: classifyDashboardError(error),
      message: error?.message,
    });
  }
  renderOverviewNotice(state.rawData, state);
  panelFingerprintCache.delete('hero');
  panelFingerprintCache.delete('trends');
  const errorCopy = UI_COPY.hero.error;
  const message = error?.message || errorCopy.generic;
  const hostEl = document.getElementById('endpoint-host');
  if (hostEl) {
    hostEl.textContent = window.location.host;
  }

  const syncEl = document.getElementById('endpoint-sync');
  if (syncEl) {
    syncEl.textContent = '--';
  }

  const statusCard = `
    <div class="status-panel-head">
      <div>
        <div class="status-eyebrow">${escapeHtml(UI_COPY.hero.statusEyebrow)}</div>
        <div class="status-panel-title">${escapeHtml(errorCopy.title)}</div>
      </div>
      <span class="status-pill" data-tone="warn"><span class="pulse"></span>${escapeHtml(errorCopy.pill)}</span>
    </div>
    <div class="status-list">
      <div class="status-row">
        <span class="status-row-name">${escapeHtml(errorCopy.detail)}</span>
        <span class="status-row-time mono">${escapeHtml(message)}</span>
      </div>
    </div>
  `;
  const errorBlock = `
    <div class="bootstrap-error">
      ${escapeHtml(message)}
    </div>
  `;

  const heroMeta = document.getElementById('hero-meta');
  if (heroMeta) {
    heroMeta.innerHTML = `
      <div class="hero-meta-item">
        ${escapeHtml(errorCopy.heroMeta)}<span class="mono">${escapeHtml(errorCopy.heroMetaState)}</span>
      </div>
    `;
  }

  const statusPanel = document.getElementById('status-panel');
  if (statusPanel) {
    statusPanel.innerHTML = statusCard;
  }

  for (const id of ['kpi-grid', 'trends-stats', 'trends-table', 'trends-sources']) {
    const el = document.getElementById(id);
    if (el) {
      el.innerHTML = errorBlock;
    }
  }

  const bars = document.getElementById('trends-bars');
  if (bars) {
    bars.innerHTML = '';
  }

  const labels = document.getElementById('trends-labels');
  if (labels) {
    labels.innerHTML = '';
  }
  updateExportButton(state);
  renderDashboardLoadInstrument(state?.loadState);
}

async function retryHomePanel(state, section) {
  const generation = state.reloadGeneration;
  const signal = state.rangeReloadController?.signal;
  const load = loadDashboardSecondarySections(state, { signal, cache: false })[section];
  state.rawData = { ...state.rawData, [section]: secondaryLoadingPayload(section) };
  renderSecondarySection(section, state.rawData);
  renderOverviewNotice(state.rawData, state);
  updateExportButton(state);
  let payload;
  try {
    payload = await state.enqueueSecondary(load, true);
  } catch (error) {
    payload = secondaryFailurePayload(section, error);
  }
  if (signal?.aborted || generation !== state.reloadGeneration) return;
  state.rawData = { ...state.rawData, [section]: payload };
  if (!isDegradedSectionPayload(payload)) {
    const degradedSections = state.loadState.degradedSections.filter((entry) => entry !== section);
    state.loadState = { ...state.loadState, degradedSections, secondaryDegraded: degradedSections.length };
  }
  renderSecondarySection(section, state.rawData);
  renderOverviewNotice(state.rawData, state);
  updateExportButton(state);
  if (state.loadState.phase === 'secondary_loading') renderCurrentLoadState(state);
}

function setupDashboardRetry(state) {
  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('[data-dashboard-retry]');
    if (state.mode === 'snapshot') {
      if (!button || button.disabled) return;
      button.disabled = true;
      state.snapshot = null;
      state.loadState = createDashboardLoadState(state.reloadGeneration);
      renderDashboardLoadInstrument(state.loadState);
      void reloadDashboard(state).catch(error => renderBootstrapError(error, state));
      return;
    }
    if (state.rawData?.access?.mode === 'public_read_only') return;
    const retry = event.target.closest?.('[data-retry-section]');
    if (retry && HOME_PANELS[retry.dataset.retrySection] && !retry.disabled
      && state.loadState.settledSections.includes(retry.dataset.retrySection)) {
      retry.disabled = true;
      void retryHomePanel(state, retry.dataset.retrySection);
      return;
    }
    if (event.target.closest?.('[data-view-all]')) {
      const { since, until, ...remaining } = state.filters || {};
      state.filters = remaining;
      state.rangePreset = 'all';
      state.asOf = new Date().toISOString();
      state.heatmapDrill = null;
      state.trendWindow = 'all';
      syncFilterControls(state);
      void reloadDashboardFastRange(state).catch((error) => logger.warn('Range reload failed', error));
      return;
    }
    if (!button || button.disabled) return;
    button.disabled = true;
    clearLiveRequestCache();
    state.reloadPromise = null;
    void loadDashboardProgressive(state, { retainPrevious: Boolean(state.rawData) }).catch((error) => {
      if (!isAbortError(error)) logger.error('dashboard retry failed', error);
    });
  });
}

function escapeHtml(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

function showPage(state, page, publicMode = false) {
  state.page = page;
  document.querySelectorAll('main [data-page]').forEach((section) => {
    section.hidden = section.dataset.page !== page;
  });
  document.querySelectorAll('aside nav a[data-target]').forEach((link) => {
    const selected = link.dataset.target === page;
    link.classList.toggle('active', selected);
    if (selected) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
    link.hidden = publicMode && link.dataset.target !== 'overview';
  });
  document.querySelectorAll('aside nav').forEach((nav) => {
    const empty = !nav.querySelector('a:not([hidden])');
    nav.hidden = empty;
    const label = document.getElementById(nav.getAttribute('aria-labelledby'));
    if (label) label.hidden = empty;
  });
  const crumb = document.querySelector('.crumbs strong');
  const active = document.querySelector('aside nav a.active [data-i18n]');
  if (crumb && active) {
    crumb.dataset.i18n = active.dataset.i18n;
    crumb.textContent = active.textContent;
  }
}

function restoreRecordDrillFocus(drill, data) {
  if (drill.calendar) {
    document.querySelector(`#calendar-heatmap [data-date="${CSS.escape(drill.calendar)}"]`)?.focus();
  } else {
    const distribution = data.record_distribution;
    const filter = drill.filter;
    const isPeriod = Boolean(filter.start_at);
    const split = filter.model ? 'model' : 'source';
    const index = isPeriod
      ? distribution?.periods?.findIndex(row => row.start_at === filter.start_at && row.end_at === filter.end_at)
      : distribution?.[split === 'model' ? 'models' : 'sources']?.findIndex(row => row.name === filter[split]);
    if (index >= 0) document.querySelector(`#record-chart [data-${isPeriod ? 'period' : 'rank'}="${index}"]`)?.focus();
  }
}

export function setupNavigation(state, reload = loadDashboardProgressive) {
  const readPage = () => {
    const id = window.location.hash.slice(1);
    return document.getElementById(id)?.closest('[data-page]')?.dataset.page || pageForAnchor(id);
  };
  const publicShell = document.body.dataset.mode === 'public';
  showPage(state, publicShell ? 'overview' : readPage(), publicShell);
  const navigate = () => {
    const publicMode = publicShell || state.rawData?.access?.mode === 'public_read_only';
    const next = publicMode ? 'overview' : readPage();
    const previous = state.page;
    const selection = {
      asOf: new URLSearchParams(window.location.search).get('as_of') || state.asOf,
      rangePreset: initialRangePresetFromUrl(),
      trendWindow: initialTrendWindowFromUrl(),
      filters: readFiltersFromUrl(),
    };
    const changedFilters = state.mode === 'live' && buildFilterQuery(state) !== buildFilterQuery(selection);
    if (changedFilters) {
      Object.assign(state, selection);
      state.heatmapDrill = null;
      syncFilterControls(state);
    }
    const entry = window.history?.state || {};
    const ranked = next === 'records' ? entry.rankedSession : null;
    const changedSession = (state.recordSession || '') !== (ranked?.id || '');
    state.recordSession = ranked?.id || '';
    state.recordSessionLabel = ranked?.label || '';
    state.recordSessionKind = ranked?.kind;
    if (next === 'sessions' && previous === 'records') {
      const origin = entry.rankOrigin || state.lastSessionOrigin;
      if (origin && new URL(origin.url).search === window.location.search) {
        if (origin.kind === 'recent') {
          const list = state.recentSessions ??= new RecentSessions();
          list.restore(buildFilterQuery(state, {includeWindow:false}), origin, origin.id);
        } else state.pendingRankFocus = origin.id;
        state.topSessionsSort = origin.sort;
      }
      state.lastSessionOrigin = null;
    }
    showPage(state, next, publicMode);
    const trail = next === 'records' ? window.history?.state?.recordTrail || [] : [];
    const changedDrill = JSON.stringify(trail) !== JSON.stringify(state.recordTrail || []);
    const returnDrill = !changedFilters && previous === 'records' && next === 'records'
      && trail.length < state.recordTrail?.length ? state.recordTrail[trail.length] : null;
    // Park focus before replacing the previous view's buttons, so its ordinary
    // rerender does not re-focus an old metric or split during Back navigation.
    if (returnDrill) document.getElementById('record-chart')?.focus({preventScroll:true});
    if (returnDrill?.metric) state.recordMetric = returnDrill.metric;
    if (returnDrill?.split) state.recordSplit = returnDrill.split;
    state.recordTrail = trail;
    if (previous !== next || changedFilters || changedDrill || changedSession) {
      resetLogsViewer(state);
      if (state.mode === 'snapshot') {
        if (state.rawData) renderDashboard(state.rawData);
      } else {
        void reload(state, { returnDrill, restoredEntry: true }).catch((error) => logger.error('Dashboard navigation failed', error));
      }
    }
    document.getElementById(window.location.hash.slice(1))?.scrollIntoView({ block: 'start' });
  };
  state.openRankedSession = (id, label, kind = 'rank') => {
    if (state.mode !== 'live') return;
    const origin = { id, label, kind, url: window.location.href, sort: state.topSessionsSort || 'tokens',
      ...(kind === 'recent' ? state.recentSessions.position() : {}) };
    state.lastSessionOrigin = origin;
    window.history.replaceState({ ...window.history.state, rankOrigin: origin }, '');
    window.history.pushState({ rankedSession: origin }, '', '#logs');
    navigate();
    document.getElementById('logs')?.focus({preventScroll:true});
  };
  state.returnToRank = () => {
    const origin = window.history.state?.rankedSession;
    if (!origin) return;
    window.history.pushState({ rankOrigin: origin }, '', origin.url);
    navigate();
  };
  const ranked = state.page === 'records' && window.history?.state?.rankedSession;
  state.recordSession = ranked?.id || '';
  state.recordSessionLabel = ranked?.label || '';
  state.recordSessionKind = ranked?.kind;
  window.addEventListener('popstate', navigate);
  window.addEventListener('hashchange', navigate);
}

function sourceOptions() {
  const configured = document.body?.dataset?.supportedSources || '';
  return configured
    .split(',')
    .map((source) => source.trim())
    .filter(Boolean);
}

function populateSourceFilter() {
  const select = document.querySelector('[data-filter="source"]');
  if (!select || select.dataset.populated === 'true') return;

  const options = sourceOptions()
    .map((source) => `<option value="${escapeHtml(source)}">${escapeHtml(source)}</option>`)
    .join('');
  select.insertAdjacentHTML('beforeend', options);
  select.dataset.populated = 'true';
}

function syncFilterControls(state, context = null) {
  if (!state) return;
  populateSourceFilter();

  document.querySelectorAll('[data-window]').forEach((button) => {
    const active = button.dataset.window === state.trendWindow;
    button.classList.toggle('active', active);
    const pressed = String(active);
    if (button.getAttribute('aria-pressed') !== pressed) {
      button.setAttribute('aria-pressed', pressed);
    }
  });
  syncRangePresetControls(state);

  const snapshotMode = state.mode === 'snapshot';
  // A data refresh must leave unsubmitted edits intact, even after focus moves.
  if (!context) {
    const filters = state.filters || {};
    for (const key of ['source', 'model', 'since', 'until']) {
      const input = document.querySelector(`[data-filter="${key}"]`);
      if (input) input.value = filters[key] || (key === 'source' ? 'all' : '');
    }
  }

  if (context) {
    const models = new Set((context.panels?.models || []).map((row) => row.model).filter(Boolean));
    const modelInput = document.querySelector('[data-filter="model"]');
    if (modelInput) {
      modelInput.setAttribute('list', 'filter-model-options');
      let list = document.getElementById('filter-model-options');
      if (!list) {
        list = document.createElement('datalist');
        list.id = 'filter-model-options';
        modelInput.after(list);
      }
      const modelOptions = [...models].slice(0, 50);
      const modelOptionsKey = modelOptions.join(' ');
      if (list.dataset.optionsKey !== modelOptionsKey) {
        list.dataset.optionsKey = modelOptionsKey;
        list.innerHTML = modelOptions
          .map((model) => `<option value="${escapeHtml(model)}"></option>`)
          .join('');
      }
    }
  }

  document
    .querySelectorAll('#filter-rail [data-filter], #filter-rail [data-range-preset], #filters-apply, #filters-reset')
    .forEach((el) => {
      el.disabled = snapshotMode;
      if (snapshotMode) {
        el.setAttribute('title', getShellCopy('shell.filters.snapshotDisabled'));
      } else {
        el.removeAttribute('title');
      }
    });
}

function currentFilterInputs(state) {
  const source = document.querySelector('[data-filter="source"]')?.value || 'all';
  const filters = { ...state?.filters };
  for (const key of ['source', 'model', 'since', 'until']) delete filters[key];
  if (source && source !== 'all') filters.source = source;
  for (const key of ['model', 'since', 'until']) {
    const value = document.querySelector(`[data-filter="${key}"]`)?.value?.trim();
    if (!value) continue;
    if (key === 'since' || key === 'until') {
      const normalized = normalizeIsoDateValue(value);
      if (normalized) filters[key] = normalized;
    } else {
      filters[key] = value;
    }
  }
  return filters;
}

function parseQueryBool(value) {
  return !['0', 'false', 'no', 'off'].includes(String(value || '').trim().toLowerCase());
}

function clampExplorerLimit(value) {
  const parsed = Number.parseInt(String(value || ''), 10);
  if (!Number.isFinite(parsed)) return DEFAULT_EXPLORER.limit;
  return Math.max(1, Math.min(50, parsed));
}

function normalizeRangePreset(value) {
  return VALID_RANGE_PRESETS.has(value) ? value : DEFAULT_RANGE_PRESET;
}

function syncRangePresetControls(state) {
  const activePreset = normalizeRangePreset(state?.rangePreset);
  document.querySelectorAll('[data-range-preset]').forEach((button) => {
    const active = button.dataset.rangePreset === activePreset;
    if (button.dataset.rangePreset === '1d') button.hidden = !active;
    button.classList.toggle('active', active);
    const pressed = String(active);
    if (button.getAttribute('aria-pressed') !== pressed) {
      button.setAttribute('aria-pressed', pressed);
    }
  });
}

function utcMonthStart(date) {
  return utcCalendarDate(date.getUTCFullYear(), date.getUTCMonth(), 1);
}

function addUtcMonths(date, delta) {
  return utcCalendarDate(date.getUTCFullYear(), date.getUTCMonth() + delta, 1);
}

function localTodayAsUtcDate() {
  const now = new Date();
  return utcCalendarDate(now.getFullYear(), now.getMonth(), now.getDate());
}

function sameUtcDate(a, b) {
  return Boolean(
    a &&
      b &&
      a.getUTCFullYear() === b.getUTCFullYear() &&
      a.getUTCMonth() === b.getUTCMonth() &&
      a.getUTCDate() === b.getUTCDate(),
  );
}

function datePickerLocale() {
  return getLocale() === 'zh' ? 'zh-CN' : 'en-US';
}

function datePickerMonthTitle(date) {
  return new Intl.DateTimeFormat(datePickerLocale(), {
    month: 'long',
    year: 'numeric',
    timeZone: 'UTC',
  }).format(date);
}

function datePickerWeekdays() {
  const value = getShellCopy('shell.date.weekdays');
  return value.split('|').filter(Boolean);
}

const datePickerState = {
  popover: null,
  input: null,
  month: null,
  cursor: null,
};

function ensureDatePickerPopover() {
  if (datePickerState.popover) return datePickerState.popover;
  const popover = document.createElement('div');
  popover.className = 'date-picker-popover';
  popover.id = 'date-picker';
  popover.setAttribute('role', 'dialog');
  popover.setAttribute('aria-modal', 'false');
  popover.addEventListener('click', handleDatePickerClick);
  popover.addEventListener('keydown', handleDatePickerKey);
  document.body.appendChild(popover);
  datePickerState.popover = popover;
  return popover;
}

function openDatePicker(input, focusDay = true) {
  if (input.disabled) return;
  const selected = parseIsoDate(input.value) || localTodayAsUtcDate();
  closeDatePicker();
  datePickerState.input = input;
  datePickerState.cursor = selected;
  input.setAttribute('aria-expanded', 'true');
  input.setAttribute('aria-controls', 'date-picker');
  datePickerState.month = utcMonthStart(selected);
  ensureDatePickerPopover().setAttribute('aria-label', input.labels[0].textContent);
  renderDatePicker();
  if (focusDay) focusCalendarDay();
}

function closeDatePicker(returnFocus = false) {
  const { input } = datePickerState;
  if (!input) return;
  input.setAttribute('aria-expanded', 'false');
  input.removeAttribute('aria-controls');
  datePickerState.popover?.remove();
  datePickerState.popover = null;
  datePickerState.input = null;
  datePickerState.month = null;
  datePickerState.cursor = null;
  if (returnFocus) input.focus({ preventScroll: true });
}

function positionDatePicker() {
  const { popover, input } = datePickerState;
  if (!popover || !input) return;
  const rect = input.getBoundingClientRect();
  const width = popover.offsetWidth || 260;
  const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
  const top = Math.min(rect.bottom + 6, window.innerHeight - popover.offsetHeight - 8);
  popover.style.left = `${left}px`;
  popover.style.top = `${Math.max(8, top)}px`;
}

function renderDatePicker() {
  const { popover, input } = datePickerState;
  if (!popover || !input) return;

  const selected = parseIsoDate(input.value);
  const today = localTodayAsUtcDate();
  const month = datePickerState.month || utcMonthStart(selected || today);
  const firstDay = month.getUTCDay();
  const gridStart = utcCalendarDate(month.getUTCFullYear(), month.getUTCMonth(), 1 - firstDay);
  const weekdays = datePickerWeekdays();

  let cells = weekdays
    .map((day) => `<div class="date-picker-weekday">${escapeHtml(day)}</div>`)
    .join('');

  for (let index = 0; index < 42; index += 1) {
    const day = utcCalendarDate(gridStart.getUTCFullYear(), gridStart.getUTCMonth(), gridStart.getUTCDate() + index);
    const iso = formatIsoDate(day);
    const classes = ['date-picker-day'];
    if (day.getUTCMonth() !== month.getUTCMonth()) classes.push('is-outside');
    if (sameUtcDate(day, today)) classes.push('is-today');
    if (sameUtcDate(day, selected)) classes.push('is-selected');
    cells += `<button type="button" class="${classes.join(' ')}" data-date-value="${iso}"
      aria-label="${iso}" aria-pressed="${sameUtcDate(day, selected)}" tabindex="${sameUtcDate(day, datePickerState.cursor) ? 0 : -1}">${day.getUTCDate()}</button>`;
  }

  popover.innerHTML = `
    <div class="date-picker-head">
      <button class="date-picker-nav" type="button" data-date-nav="-1" aria-label="${escapeHtml(getShellCopy('shell.date.prevMonth'))}">‹</button>
      <div class="date-picker-title">${escapeHtml(datePickerMonthTitle(month))}</div>
      <button class="date-picker-nav" type="button" data-date-nav="1" aria-label="${escapeHtml(getShellCopy('shell.date.nextMonth'))}">›</button>
    </div>
    <div class="date-picker-grid">${cells}</div>
    <div class="date-picker-actions">
      <button type="button" data-date-action="clear">${escapeHtml(getShellCopy('shell.date.clear'))}</button>
      <button type="button" data-date-action="today">${escapeHtml(getShellCopy('shell.date.today'))}</button>
    </div>
  `;
  positionDatePicker();
}

function focusCalendarDay() {
  datePickerState.popover.querySelector('[data-date-value][tabindex="0"]').focus({ preventScroll: true });
}

function handleDatePickerKey(event) {
  if (event.key === 'Escape') {
    event.preventDefault();
    closeDatePicker(true);
    return;
  }
  if (event.key === 'Tab') {
    const edge = event.shiftKey ? '[data-date-nav="-1"]' : '[data-date-action="today"]';
    if (event.target.matches(edge)) {
      if (event.shiftKey) event.preventDefault();
      closeDatePicker(true);
    }
    return;
  }
  const offset = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 }[event.key];
  if (!offset || !event.target.matches('[data-date-value]')) return;
  event.preventDefault();
  const cursor = datePickerState.cursor;
  cursor.setUTCDate(cursor.getUTCDate() + offset);
  datePickerState.month = utcMonthStart(cursor);
  renderDatePicker();
  focusCalendarDay();
}

function handleDatePickerClick(event) {
  const nav = event.target.closest('[data-date-nav]');
  if (nav) {
    datePickerState.month = addUtcMonths(datePickerState.month, Number(nav.dataset.dateNav));
    datePickerState.cursor = new Date(datePickerState.month);
    renderDatePicker();
    datePickerState.popover.querySelector(`[data-date-nav="${nav.dataset.dateNav}"]`).focus();
    return;
  }

  const action = event.target.closest('[data-date-action]')?.dataset?.dateAction;
  if (action === 'clear') {
    datePickerState.input.value = '';
    datePickerState.input.dispatchEvent(new Event('input', { bubbles: true }));
    closeDatePicker(true);
    return;
  }
  if (action === 'today') {
    datePickerState.input.value = formatIsoDate(localTodayAsUtcDate());
    datePickerState.input.dispatchEvent(new Event('input', { bubbles: true }));
    closeDatePicker(true);
    return;
  }

  const day = event.target.closest('[data-date-value]');
  if (day) {
    datePickerState.input.value = day.dataset.dateValue;
    datePickerState.input.dispatchEvent(new Event('input', { bubbles: true }));
    closeDatePicker(true);
  }
}

function setupDateInputs(state) {
  if (state.mode === 'snapshot') return;
  document.querySelectorAll('[data-date-input]').forEach((input) => {
    // Pointer users can type directly or choose a day. Keyboard opening enters the calendar.
    input.addEventListener('click', () => openDatePicker(input, false));
    input.addEventListener('input', () => {
      if (document.activeElement === input) closeDatePicker();
    });
    input.addEventListener('change', () => {
      const normalized = normalizeIsoDateValue(input.value);
      if (normalized) input.value = normalized;
    });
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' || event.key === 'Tab') closeDatePicker();
      if (event.key === 'ArrowDown' || event.key === 'Enter') {
        event.preventDefault();
        openDatePicker(input);
      }
    });
  });

  document.addEventListener('click', (event) => {
    if (!datePickerState.popover) return;
    if (event.composedPath().includes(datePickerState.popover) || event.target.closest('[data-date-input]')) return;
    closeDatePicker();
  });
  window.addEventListener('resize', positionDatePicker);
  window.addEventListener('scroll', positionDatePicker, true);
  onLocaleChange(renderDatePicker);
}

function setupRangePresetControls(state) {
  syncRangePresetControls(state);
  const group = document.getElementById('range-presets');
  if (!group || state.mode === 'snapshot') return;

  group.addEventListener('click', async (event) => {
    const button = event.target.closest('[data-range-preset]');
    if (!button || button.disabled) return;
    const preset = button.dataset.rangePreset;
    if (!VALID_RANGE_PRESETS.has(preset)) return;
    if (preset === CUSTOM_RANGE_PRESET) {
      const resolved = state.rawData?.resolved_range || {};
      const day = formatDateTime(state.asOf, state.filters?.timezone).slice(0, 10);
      state.filters = { ...state.filters, since: resolved.since || day, until: resolved.until || day };
      state.rangePreset = CUSTOM_RANGE_PRESET;
      state.heatmapDrill = null;
      state.trendWindow = customTrendWindow(state.filters);
      syncFilterControls(state);
      document.getElementById('filter-since')?.focus();
      await reloadDashboard(state, { invalidate: true }).catch((error) => renderBootstrapError(error, state));
      return;
    }

    try {
      const previousFilters = { ...(state.filters || {}) };
      const filters = currentFilterInputs(state);
      delete filters.since;
      delete filters.until;
      state.filters = filters;
      state.rangePreset = preset;
      state.asOf = new Date().toISOString();
      state.heatmapDrill = null;
      state.trendWindow = RANGE_TO_TREND_WINDOW[preset] || state.trendWindow;
      syncFilterControls(state);
      closeDatePicker();
      if (sameStableFilters(previousFilters, filters)) {
        await reloadDashboardFastRange(state);
      } else {
        await reloadDashboard(state, { invalidate: true });
      }
    } catch (error) {
      if (isAbortError(error)) return;
      logger.error('快捷时间范围切换失败', error);
      renderBootstrapError(error);
    }
  });
}

function syncUrlFromState(state) {
  if (state.mode === 'snapshot') return;
  const query = buildFilterQuery(state);
  const params = new URLSearchParams(query.slice(1));
  const explorerParams = new URLSearchParams(buildExplorerQuery(state).slice(1));
  for (const [key, value] of explorerParams.entries()) {
    params.set(key, value);
  }
  const mergedQuery = params.toString();
  const next = `${window.location.pathname}${mergedQuery ? `?${mergedQuery}` : ''}${window.location.hash || ''}`;
  window.history.replaceState(window.history.state, '', next);
}

export async function reloadDashboard(state, options = {}) {
  const key = buildFilterQuery(state);
  if (state.reloadPromise && state.reloadKey === key && !state.rangeReloadController?.signal?.aborted) {
    return state.reloadPromise;
  }
  state.rangeReloadController?.abort();
  state.rangeReloadController = null;
  if (options.invalidate) clearLiveRequestCache();

  state.reloadKey = key;
  const pending = state.mode === 'snapshot'
    ? loadDashboardData(state).then((snapshot) => {
      state.rawData = snapshot;
      state.loadState = { ...state.loadState, phase: 'complete' };
      renderDashboard(snapshot);
      renderDashboardLoadInstrument(state.loadState);
      return snapshot;
    })
    : loadDashboardProgressive(state, { retainPrevious: Boolean(state.rawData) });

  state.reloadPromise = pending;
  try {
    return await pending;
  } finally {
    if (state.reloadPromise === pending) state.reloadPromise = null;
  }
}

async function reloadDashboardFastRange(state, options = {}) {
  if (state.mode === 'snapshot') {
    return reloadDashboard(state);
  }
  state.reloadPromise = null;
  return loadDashboardProgressive(state, {
    retainPrevious: Boolean(state.rawData),
    silent: Boolean(options.silent),
    preserveRecordPage: Boolean(options.preserveRecordPage),
  });
}

// 自动刷新 / sync 完成后的重载统一走 interactive 路径（fast-range 流程）。
// interactive 契约接受 since/until；自定义日期筛选无需回退 full scope。
async function reloadDashboardAfterDataChange(state, options = {}) {
  return reloadDashboardFastRange(state, { ...options, preserveRecordPage: true });
}

async function refreshDashboardInPlace(state) {
  if (state.mode === 'snapshot') return;
  try {
    await reloadDashboardAfterDataChange(state, { silent: true });
  } catch (error) {
    logger.error('自动刷新失败', error);
  }
}

function stopAutoRefresh(state) {
  if (state.autoRefreshTimer) {
    window.clearInterval(state.autoRefreshTimer);
    state.autoRefreshTimer = null;
  }
}

function scheduleAutoRefresh(state) {
  stopAutoRefresh(state);
  if (state.mode === 'snapshot' || !state.autoRefreshMs) {
    return;
  }
  state.autoRefreshTimer = window.setInterval(() => {
    if (document.hidden || state.activeJobSnapshot?.status === 'running' || state.topSessionsLoading
      || ['core_pending', 'secondary_loading'].includes(state.loadState?.phase)) {
      return;
    }
    void refreshDashboardInPlace(state);
  }, state.autoRefreshMs);
}

function syncAutoRefreshControls(state) {
  document.querySelectorAll('[data-refresh-interval]').forEach((button) => {
    const interval = Number(button.dataset.refreshInterval || 0);
    const active = interval === Number(state.autoRefreshMs || 0);
    button.classList.toggle('active', active);
    const pressed = String(active);
    if (button.getAttribute('aria-pressed') !== pressed) {
      button.setAttribute('aria-pressed', pressed);
    }
    button.disabled = state.mode === 'snapshot';
    if (state.mode === 'snapshot') {
      button.setAttribute('title', getShellCopy('shell.refresh.snapshotDisabled'));
    } else {
      button.removeAttribute('title');
    }
  });
}

function setupAutoRefresh(state) {
  const refresh = document.getElementById('btn-refresh');
  if (refresh) {
    refresh.hidden = state.mode === 'snapshot';
    refresh.addEventListener('click', () => {
      state.asOf = new Date().toISOString();
      clearLiveRequestCache();
      void reloadDashboardFastRange(state).catch((error) => logger.error('Dashboard refresh failed', error));
    });
  }
  syncAutoRefreshControls(state);
  scheduleAutoRefresh(state);
  const group = document.getElementById('auto-refresh');
  if (!group) return;

  if (state.mode === 'snapshot') {
    return;
  }

  group.addEventListener('click', (event) => {
    const button = event.target.closest('[data-refresh-interval]');
    if (!button) return;
    const next = Number(button.dataset.refreshInterval || 0);
    if (!VALID_AUTO_REFRESH_MS.has(next)) {
      return;
    }
    state.autoRefreshMs = next;
    persistAutoRefreshPreference(next);
    syncAutoRefreshControls(state);
    scheduleAutoRefresh(state);
  });
}

function setupFilterControls(state) {
  populateSourceFilter();
  setupTrendSegments(state);
  setupRangePresetControls(state);
  setupDateInputs(state);

  const apply = document.getElementById('filters-apply');
  const reset = document.getElementById('filters-reset');
  const rail = document.getElementById('filter-rail');

  if (state.mode === 'snapshot') {
    return;
  }

  apply?.addEventListener('click', async () => {
    try {
      state.filters = currentFilterInputs(state);
      state.heatmapDrill = null;
      if (state.filters.since || state.filters.until) {
        state.rangePreset = CUSTOM_RANGE_PRESET;
        state.trendWindow = customTrendWindow(state.filters);
      } else if (state.rangePreset === CUSTOM_RANGE_PRESET) {
        state.rangePreset = DEFAULT_RANGE_PRESET;
        state.trendWindow = DEFAULT_TREND_WINDOW;
      }
      syncFilterControls(state);
      closeDatePicker();
      await reloadDashboard(state, { invalidate: true });
    } catch (error) {
      logger.error('筛选加载失败', error);
      renderBootstrapError(error);
    }
  });

  reset?.addEventListener('click', async () => {
    try {
      state.filters = {};
      state.asOf = new Date().toISOString();
      state.heatmapDrill = null;
      state.rangePreset = DEFAULT_RANGE_PRESET;
      state.trendWindow = DEFAULT_TREND_WINDOW;
      syncFilterControls(state);
      closeDatePicker();
      await reloadDashboard(state, { invalidate: true });
    } catch (error) {
      logger.error('筛选重置失败', error);
      renderBootstrapError(error);
    }
  });

  rail?.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.defaultPrevented && event.target.matches('input')) {
      event.preventDefault();
      apply?.click();
    }
  });
}

function syncExplorerControls(state) {
  if (!state) return;
  const explorer = { ...DEFAULT_EXPLORER, ...(state.explorer || {}) };
  const snapshotMode = state.mode === 'snapshot' || state.rawData?.access?.mode === 'public_read_only';
  const values = {
    metric: explorer.metric,
    groupBy: explorer.groupBy,
    granularity: explorer.granularity,
    limit: clampExplorerLimit(explorer.limit),
    sessionId: explorer.sessionId || '',
    toolName: explorer.toolName || '',
    toolKind: explorer.toolKind || '',
    tokenType: explorer.tokenType || '',
    includeOther: explorer.includeOther !== false,
    includeNonTool: explorer.includeNonTool !== false,
  };

  for (const [key, value] of Object.entries(values)) {
    const control = document.querySelector(`[data-explorer-control="${key}"]`);
    if (!control) continue;
    if (control.type === 'checkbox') {
      control.checked = Boolean(value);
    } else if (document.activeElement !== control) {
      control.value = String(value);
    }
  }

  document
    .querySelectorAll('#explorer-controls [data-explorer-control], #explorer-apply, #explorer-reset')
    .forEach((el) => {
      el.disabled = snapshotMode;
      if (snapshotMode) {
        el.setAttribute('title', state.mode === 'snapshot' ? getShellCopy('shell.explorer.snapshotDisabled') : UI_COPY.hero.unavailable);
      } else {
        el.removeAttribute('title');
      }
    });
}

function currentExplorerInputs() {
  const valueFor = (key) => document.querySelector(`[data-explorer-control="${key}"]`)?.value?.trim() || '';
  return {
    granularity: valueFor('granularity') || DEFAULT_EXPLORER.granularity,
    metric: valueFor('metric') || DEFAULT_EXPLORER.metric,
    groupBy: valueFor('groupBy') || DEFAULT_EXPLORER.groupBy,
    sessionId: valueFor('sessionId'),
    toolName: valueFor('toolName'),
    toolKind: valueFor('toolKind'),
    tokenType: valueFor('tokenType'),
    limit: clampExplorerLimit(valueFor('limit')),
    includeOther: document.querySelector('[data-explorer-control="includeOther"]')?.checked !== false,
    includeNonTool: document.querySelector('[data-explorer-control="includeNonTool"]')?.checked !== false,
  };
}

async function reloadExplorer(state) {
  if (!state.rawData || state.mode === 'snapshot' || state.rawData.access?.mode === 'public_read_only') return;
  const generation = state.reloadGeneration;
  const version = state.explorerVersion = (state.explorerVersion || 0) + 1;
  const query = { ...state };
  const signal = state.rangeReloadController?.signal;
  state.rawData = { ...state.rawData, explorer: secondaryLoadingPayload('explorer') };
  renderExplorerPanel(state.rawData);
  let explorer;
  try {
    explorer = await state.enqueueSecondary(() => loadExplorer(query, { signal }), true);
  } catch (error) {
    if (isAbortError(error)) return;
    explorer = degradedExplorerPayload(error);
  }
  if (generation !== state.reloadGeneration || version !== state.explorerVersion) return;
  state.rawData = { ...state.rawData, explorer };
  syncUrlFromState(state);
  renderExplorerPanel(state.rawData);
}

function setupExplorerControls(state) {
  syncExplorerControls(state);
  const controls = document.getElementById('explorer-controls');
  const apply = document.getElementById('explorer-apply');
  const reset = document.getElementById('explorer-reset');

  if (!controls || state.mode === 'snapshot') {
    return;
  }

  apply?.addEventListener('click', async () => {
    state.explorer = currentExplorerInputs();
    await reloadExplorer(state);
  });

  reset?.addEventListener('click', async () => {
    state.explorer = { ...DEFAULT_EXPLORER };
    syncExplorerControls(state);
    await reloadExplorer(state);
  });

  controls.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.target.closest('button')) {
      event.preventDefault();
      apply?.click();
    }
  });
}

/*
 * ========================================================================
 * 步骤2.1：设置面板展开/折叠
 * ========================================================================
 * 目标：
 * 1) shell 中的 data-toggle-panel 按钮必须有真实行为
 * 2) 不足以展开的面板隐藏按钮，避免假 affordance
 * 3) aria-expanded 与当前状态同步
 */
// 面板展开/折叠只重渲对应面板，无关面板零 DOM 写入。
function renderExpandedPanel(panel) {
  const rawData = dashboardState?.rawData;
  if (!rawData) return;
  const context = buildContext(rawData);
  const locale = getLocale();
  const expanded = dashboardState?.expanded || {};
  if (panel === 'models') {
    renderPanel('models', panelFingerprint('models', rawData, { locale, extra: { expanded: Boolean(expanded.models) } }), () => renderModels(context, dashboardState));
  } else if (panel === 'projects') {
    renderPanel('projects', panelFingerprint('projects', rawData, { locale, extra: { expanded: Boolean(expanded.projects) } }), () => renderProjects(context, dashboardState));
  } else if (panel === 'costs') {
    renderPanel('costs', panelFingerprint('costs', rawData, { locale, extra: { expanded: Boolean(expanded.costs) } }), () => renderCosts(context, dashboardState));
  }
  syncPanelToggleControls(context, dashboardState);
}

function setupPanelToggles(state) {
  document.addEventListener('click', (event) => {
    const button = event.target.closest('[data-toggle-panel]');
    if (!button) return;

    const panel = button.dataset.togglePanel;
    if (!panel || !Object.prototype.hasOwnProperty.call(state.expanded, panel)) {
      return;
    }
    if (button.disabled || button.hidden) {
      return;
    }

    state.expanded[panel] = !state.expanded[panel];
    renderExpandedPanel(panel);
  });
}

function syncPanelToggleControls(context, state = dashboardState) {
  const panelConfigs = {
    models: {
      count: context.panels.models?.length || 0,
      limit: 8,
      expandKey: 'shell.models.expand',
      collapseKey: 'shell.models.collapse',
    },
    projects: {
      count: context.panels.projects?.length || 0,
      limit: 6,
      expandKey: 'shell.projects.expand',
      collapseKey: 'shell.projects.collapse',
    },
    costs: {
      count: context.panels.costs?.length || 0,
      limit: 5,
      expandKey: 'shell.cost.expand',
      collapseKey: 'shell.cost.collapse',
    },
  };

  Object.entries(panelConfigs).forEach(([panel, config]) => {
    const button = document.querySelector(`[data-toggle-panel="${panel}"]`);
    if (!button) return;

    const hasMore = config.count > config.limit;
    button.hidden = !hasMore;
    button.disabled = !hasMore;
    const expanded = Boolean(state?.expanded?.[panel]);
    const expandedValue = String(expanded);
    if (button.getAttribute('aria-expanded') !== expandedValue) {
      button.setAttribute('aria-expanded', expandedValue);
    }
    if (hasMore) {
      const label = getShellCopy(expanded ? config.collapseKey : config.expandKey);
      if (button.textContent !== label) {
        button.textContent = label;
      }
    }
  });
}

/*
 * ========================================================================
 * 步骤3：设置趋势区时间窗口切换
 * ========================================================================
 * 目标：
 * 1) 监听 seg 按钮点击
 * 2) 重新请求趋势数据并重渲染整页
 */
function setupTrendSegments(state) {
  const seg = document.getElementById('seg');
  if (!seg) return;

  seg.addEventListener('click', async (e) => {
    if (e.target.tagName !== 'BUTTON') {
      return;
    }

    const nextWindow = e.target.dataset.window || DEFAULT_TREND_WINDOW;
    if (nextWindow === state.trendWindow && (nextWindow !== 'day' || state.rangePreset === 'rolling24h')) {
      return;
    }

    try {
      const previousFilters = { ...(state.filters || {}) };
      state.trendWindow = nextWindow;
      state.rangePreset = state.mode === 'snapshot' ? 'all' : nextWindow === 'day' ? 'rolling24h' : TREND_WINDOW_TO_RANGE[nextWindow] || DEFAULT_RANGE_PRESET;
      state.asOf = new Date().toISOString();
      state.heatmapDrill = null;
      state.filters = currentFilterInputs(state);
      delete state.filters.since;
      delete state.filters.until;
      syncFilterControls(state);
      closeDatePicker();
      if (sameStableFilters(previousFilters, state.filters)) {
        await reloadDashboardFastRange(state);
      } else {
        await reloadDashboard(state, { invalidate: true });
      }
    } catch (error) {
      if (isAbortError(error)) return;
      logger.error('趋势窗口切换失败', error);
      renderBootstrapError(error);
    }
  });
}

/*
 * ========================================================================
 * 步骤4：把当前 dashboard 数据导出为本地 CSV 文件
 * ========================================================================
 * 目标：
 * 1) 复用浏览器内已加载的 state.rawData，不发起额外网络请求
 * 2) 由 CSV 纯函数完成本地化多段结构和公式注入防护
 * 3) 通过 Blob + 临时 anchor 触发下载，文件名带日期
 * 4) 按钮短暂置为「已导出」，给用户一个完成反馈
 */
const CSV_SECTIONS = ['trends_daily', 'top_sessions'];

function exportStatus(state) {
  if (state?.loadState?.phase === 'error') return 'exportLoadFailed';
  if (!state?.rawData || state.loadState?.phase === 'core_pending') return 'exportWaiting';
  if (state.mode === 'snapshot' || state.rawData.access?.mode === 'public_read_only') return null;
  if (state.exporting || state.topSessionsLoading) return 'exportWaiting';
  return null;
}

function updateExportButton(state) {
  const button = document.getElementById('btn-export');
  if (!button) return;
  const status = exportStatus(state);
  if (button.disabled !== Boolean(status)) button.disabled = Boolean(status);
  const title = status ? UI_COPY.actions[status] : state.exportError ? UI_COPY.actions.exportUnavailable : '';
  if (button.title !== title) button.title = title;
  const label = button.querySelector('span');
  const text = status ? UI_COPY.actions[status] : state.exportError ? UI_COPY.actions.exportUnavailable : state.exportDone ? UI_COPY.actions.exportDone : getShellCopy('shell.btn.export');
  if (label && label.textContent !== text) label.textContent = text;
}

function setupExport(state) {
  const button = document.getElementById('btn-export');
  if (!button) return;
  updateExportButton(state);
  button.addEventListener('click', async () => {
    if (exportStatus(state)) return;
    const generation = state.reloadGeneration;
    let data = { ...state.rawData };
    state.exporting = true;
    state.exportError = false;
    updateExportButton(state);
    try {
      if (state.mode === 'live' && data.access?.mode !== 'public_read_only') {
        const signal = state.rangeReloadController.signal;
        const stats = data.statistics || (await state.enqueueSecondary(() => loadDashboardInteractiveSnapshot(state, {
          scope: 'statistics', signal, legacyFallback: false,
        }))).statistics;
        if (generation !== state.reloadGeneration) return;
        if (!data.overview) {
          const core = await state.enqueueSecondary(() => loadDashboardInteractiveSnapshot(state, {
            scope: 'usage', signal, legacyFallback: false,
          }));
          if (generation !== state.reloadGeneration) return;
          data = mergeCoreSnapshot(data, core);
        }
        const loaders = loadDashboardSecondarySections(state, { signal, includePricing: false });
        data.home_overview = {summary: csvSummary(stats)};
        // CSV retains its historical cost projection, including legacy amounts without a pricing status.
        const missing = CSV_SECTIONS.filter((key) => (key === 'top_sessions' && state.page === 'sessions')
          || !state.loadState.settledSections.includes(key) || isDegradedSectionPayload(data[key]));
        await Promise.all(missing.map(async (key) => { data[key] = await state.enqueueSecondary(loaders[key]); }));
        if (CSV_SECTIONS.some((key) => isDegradedSectionPayload(data[key]))) throw new Error('CSV section unavailable');
      }
      if (generation !== state.reloadGeneration) return;
      downloadAnalyticsCsv(data, getLocale());
      state.exportDone = true;
      window.clearTimeout(state.exportFeedbackTimer);
      state.exportFeedbackTimer = window.setTimeout(() => {
        state.exportDone = false;
        updateExportButton(state);
      }, 1200);
    } catch (error) {
      if (generation === state.reloadGeneration && !isAbortError(error)) state.exportError = true;
    } finally {
      state.exporting = false;
      updateExportButton(state);
    }
  });
}

function syncOptionsFromState(state) {
  const options = {};
  if (state.filters?.source) {
    options.source = state.filters.source;
  }
  const recentDays = {
    '1d': 1,
    '7d': 7,
    '30d': 30,
  }[state.rangePreset] || {
    day: 1,
    week: 7,
    month: 30,
  }[state.trendWindow];
  if (recentDays) {
    options.recent_days = recentDays;
  }
  return options;
}

async function postJson(path, body = {}) {
  const response = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    let detail = '';
    try {
      const payload = await response.clone().json();
      detail = payload?.error?.detail || payload?.error?.message || '';
    } catch (_) {}
    throw new Error(detail || `请求失败：${response.status}`);
  }
  return response.json();
}

async function getJobSnapshot(jobId) {
  const response = await fetch(`/api/jobs/${encodeURIComponent(jobId)}`, { headers: { Accept: 'application/json' } });
  if (response.status === 404) return null;
  if (!response.ok) {
    let detail = '';
    try {
      const payload = await response.clone().json();
      detail = payload?.error?.detail || payload?.error?.message || '';
    } catch (_) {}
    throw new Error(detail || `请求失败：${response.status}`);
  }
  return response.json();
}

// 幂等写保护：自动刷新 tick / 轮询都会调这里，内容未变时不触碰 DOM。
let lastSyncButtonHtml = null;

function updateSyncButton(state, snapshot = state.activeJobSnapshot) {
  const btn = document.getElementById('btn-sync');
  if (!btn) return;

  const snapshotMode = state.mode === 'snapshot';
  const publicView = state.rawData?.access?.mode === 'public_read_only';
  btn.hidden = publicView;
  const running = ['running', 'cancelling'].includes(snapshot?.status);
  const locked = state.rawData?.sync_command_center?.safety?.worker_lock === 'busy';
  btn.disabled = snapshotMode || publicView || (locked && !running);
  btn.setAttribute('aria-disabled', String(btn.disabled || Boolean(state.syncActionPending) || snapshot?.status === 'cancelling'));
  const jobStatus = snapshot?.status || 'idle';
  if (btn.dataset.jobStatus !== jobStatus) {
    btn.dataset.jobStatus = jobStatus;
  }
  btn.title = snapshotMode ? getShellCopy('shell.sync.snapshotDisabled') : snapshot?.summary || '';
  const buttonHtml = `
    <svg class="i" viewBox="0 0 24 24" style="width: 13px; height: 13px;"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15A9 9 0 1 1 18 6.36L23 10"/></svg>
    <span>${escapeHtml(running ? getShellCopy('shell.sync.cancel') : getShellCopy('shell.btn.sync'))}</span>
  `;
  if (lastSyncButtonHtml !== buttonHtml) {
    lastSyncButtonHtml = buttonHtml;
    btn.innerHTML = buttonHtml;
  }
}

function isTerminalJob(snapshot) {
  return ['completed', 'failed', 'cancelled'].includes(snapshot?.status);
}

// 轮询快照浅比对：只有这些字段变化才写 DOM（状态行、进度文本），
// 未变化的 tick 完全跳过 updateSyncButton 与 sync-command-center 重渲。
function jobPollFingerprint(snapshot) {
  return stableSerialize(jobFingerprintPart(snapshot));
}

async function pollJobUntilTerminal(state, jobId) {
  let lastRenderedFingerprint = jobPollFingerprint(state.activeJobSnapshot);
  const fastUntil = Date.now() + JOB_FAST_POLL_DURATION_MS;
  const observing = () => jobId === state.activeJobId && !isTerminalJob(state.activeJobSnapshot);
  while (jobId && observing()) {
    const delay = Date.now() < fastUntil ? JOB_POLL_INTERVAL_MS : JOB_SLOW_POLL_INTERVAL_MS;
    await new Promise((resolve) => setTimeout(resolve, delay));
    if (!observing()) break;
    let snapshot;
    try {
      snapshot = await getJobSnapshot(jobId);
    } catch (error) {
      if (!observing()) break;
      state.syncPollError = error.message || String(error);
      refreshSyncCommandCenter(state);
      continue;
    }
    if (!observing()) break;
    const recovered = Boolean(state.syncPollError);
    state.syncPollError = '';
    if (!snapshot) {
      // The in-memory registry may have restarted or retired this job.
      state.activeJobId = null;
      state.activeJobSnapshot = null;
      updateSyncButton(state);
      refreshSyncCommandCenter(state);
      clearLiveRequestCache();
      await reloadDashboardAfterDataChange(state);
      return null;
    }
    if (state.activeJobSnapshot?.status === 'cancelling' && snapshot.status === 'running') {
      snapshot = state.activeJobSnapshot;
    }
    state.activeJobSnapshot = snapshot;
    const fingerprint = jobPollFingerprint(snapshot);
    if (!recovered && fingerprint === lastRenderedFingerprint) {
      continue;
    }
    lastRenderedFingerprint = fingerprint;
    updateSyncButton(state, snapshot);
    refreshSyncCommandCenter(state);
  }
  return jobId === state.activeJobId ? state.activeJobSnapshot : null;
}

function setupSyncJob(state) {
  const btn = document.getElementById('btn-sync');
  if (!btn) return;
  if (state.mode === 'snapshot') {
    updateSyncButton(state);
    return;
  }

  btn.addEventListener('click', async () => {
    if (btn.disabled || state.syncActionPending || state.activeJobSnapshot?.status === 'cancelling') return;
    const jobId = state.activeJobId;
    const cancelling = Boolean(jobId && state.activeJobSnapshot?.status === 'running');
    state.syncActionError = '';
    if (!cancelling) state.syncPollError = '';
    state.syncActionPending = true;
    updateSyncButton(state);
    refreshSyncCommandCenter(state);
    try {
      const payload = cancelling
        ? await postJson(`/api/jobs/${encodeURIComponent(state.activeJobId)}/cancel`, {})
        : await postJson('/api/jobs', syncOptionsFromState(state));
      if (!cancelling || (state.activeJobId === jobId && !isTerminalJob(state.activeJobSnapshot))) {
        state.activeJobId = payload.job_id || jobId;
        state.activeJobSnapshot = payload.snapshot;
      }
    } catch (error) {
      state.syncActionError = error.message || String(error);
    } finally {
      state.syncActionPending = false;
      updateSyncButton(state);
      refreshSyncCommandCenter(state);
    }
    if (cancelling || state.syncActionError) return;
    try {
      const terminal = await pollJobUntilTerminal(state, state.activeJobId);
      if (terminal?.status === 'completed') {
        clearLiveRequestCache();
        await reloadDashboardAfterDataChange(state);
      }
    } catch (error) {
      state.syncActionError = error.message || String(error);
      refreshSyncCommandCenter(state);
    }
  });
}

/*
 * ========================================================================
 * 步骤5：主题与语言切换按钮
 * ========================================================================
 */
function setupThemeToggle() {
  const btn = document.getElementById('toggle-theme');
  if (!btn) return;

  btn.addEventListener('click', () => {
    toggleTheme();
  });
}

function setupLocaleToggle(_state) {
  const btn = document.getElementById('toggle-locale');
  if (!btn) return;

  btn.addEventListener('click', () => {
    setLocale(getLocale() === 'zh' ? 'en' : 'zh');
    // Translated link widths can move the focused toggle outside the narrow rail.
    if (document.activeElement === btn && window.matchMedia('(max-width: 720px)').matches) {
      btn.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
    }
  });
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', main);
} else {
  main();
}
