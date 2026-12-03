export const SECONDARY_SECTIONS = Object.freeze([
  'home_overview', 'heatmap', 'hour_of_week', 'top_sessions', 'trends_daily',
  'activity', 'tools', 'optimize', 'explorer', 'compare',
]);

export function isSingleDayRange(state) {
  return ['today', '1d'].includes(state?.rangePreset) || Boolean(state?.filters?.since && state.filters.since === state.filters.until);
}

const PAGE_SECTIONS = {
  overview: ['statistics_distribution'],
  records: ['logs', 'heatmap'],
  sessions: ['top_sessions', 'hour_of_week'],
  behavior: ['activity', 'tools', 'optimize', 'compare'],
  explorer: ['explorer'],
  status: [],
};

export function pageForAnchor(target = '') {
  const id = target.replace(/^#/, '').replaceAll('-', '_');
  if (Object.hasOwn(PAGE_SECTIONS, id)) return id;
  if (/^(logs|calendar_heatmap|heatmap)(_|$)/.test(id)) return 'records';
  if (/^(top_sessions|hour_of_week)(_|$)/.test(id)) return 'sessions';
  if (/^(activity|tools|optimize|compare)(_|$)/.test(id)) return 'behavior';
  if (/^explorer(_|$)/.test(id)) return 'explorer';
  if (/^(status|sync_command_center|sync_job|failures|insights)(_|$)/.test(id)) return 'status';
  return 'overview';
}

export function secondaryPlan(state, target = '') {
  const page = state.page || pageForAnchor(target);
  const sections = page === 'overview' && state.mode === 'snapshot' ? ['home_overview','trends_daily'] : PAGE_SECTIONS[page];
  const id = target.replace(/^#/, '').replaceAll('-', '_').replace('calendar_heatmap', 'heatmap');
  const first = sections.find((key) => id === key || id.startsWith(key + '_'));
  const ordered = first ? [first, ...sections.filter((key) => key !== first)] : sections;
  return ordered.filter((key) => key !== 'heatmap' || !isSingleDayRange(state) || state.heatmapDrill?.date);
}

export const CORE_SLOW_MS = 2000;
export const CORE_TIMEOUT_MS = 6000;

export function armDashboardCoreDeadline({ setTimer, clearTimer, onSlow, onTimeout }) {
  const slowTimer = setTimer(onSlow, CORE_SLOW_MS);
  const timeoutTimer = setTimer(onTimeout, CORE_TIMEOUT_MS);
  return () => {
    clearTimer(slowTimer);
    clearTimer(timeoutTimer);
  };
}

// Manual retries and sort changes share the two background request slots.
export function createSecondaryQueue(concurrency, signal) {
  const pending = [];
  const capacity = Math.max(1, concurrency);
  let active = 0;
  function pump() {
    while (pending.length && active < capacity) {
      const entry = pending.shift();
      active++;
      Promise.resolve().then(() => {
        if (signal?.aborted) throw signal.reason;
        return entry.load();
      }).then(entry.resolve, entry.reject).finally(() => {
        active--;
        pump();
      });
    }
  }
  signal?.addEventListener('abort', () => {
    for (const entry of pending.splice(0)) entry.reject(signal.reason);
  }, { once: true });
  return (load, priority = false) => new Promise((resolve, reject) => {
    if (signal?.aborted) { reject(signal.reason); return; }
    const entry = { load, resolve, reject };
    if (priority) pending.unshift(entry);
    else pending.push(entry);
    pump();
  });
}

export async function runLoadersWithConcurrency(loaders, concurrency, onResult, enqueue = createSecondaryQueue(concurrency)) {
  await Promise.all(Object.entries(loaders).map(async ([section, load]) => {
    let payload = null;
    let error = null;
    try {
      payload = await enqueue(load);
    } catch (failure) {
      error = failure;
    }
    await onResult(section, payload, error);
  }));
}

export function createDashboardLoadState(generation = 0, startedAtMs = Date.now()) {
  return {
    phase: 'core_pending',
    startedAtMs,
    slow: false,
    generation,
    plannedSections: [],
    secondaryTotal: 0,
    secondarySettled: 0,
    secondaryDegraded: 0,
    settledSections: [],
    degradedSections: [],
    errorKind: null,
    errorMessage: null,
  };
}

export function reduceDashboardLoadState(state, event) {
  if (!state || event?.type === 'retry') {
    return createDashboardLoadState(event?.generation ?? ((state?.generation || 0) + 1), event?.startedAtMs);
  }
  if (event?.generation !== undefined && event.generation !== state.generation) return state;

  switch (event?.type) {
    case 'slow':
      return state.phase === 'core_pending' ? { ...state, slow: true } : state;
    case 'core_succeeded': {
      const plannedSections = event.sections ?? SECONDARY_SECTIONS;
      return {
        ...state,
        plannedSections,
        secondaryTotal: plannedSections.length,
        phase: plannedSections.length ? 'secondary_loading' : 'complete',
        slow: false,
        errorKind: null,
        errorMessage: null,
      };
    }
    case 'secondary_settled': {
      if (state.phase !== 'secondary_loading' || !state.plannedSections.includes(event.section)) return state;
      if (state.settledSections.includes(event.section)) return state;
      const settledSections = [...state.settledSections, event.section];
      const secondarySettled = settledSections.length;
      return {
        ...state,
        phase: secondarySettled === state.secondaryTotal ? 'complete' : 'secondary_loading',
        secondarySettled,
        secondaryDegraded: state.secondaryDegraded + (event.degraded ? 1 : 0),
        settledSections,
        degradedSections: event.degraded ? [...state.degradedSections, event.section] : state.degradedSections,
      };
    }
    case 'failed':
      return {
        ...state,
        phase: 'error',
        slow: false,
        errorKind: event.errorKind || 'network',
        errorMessage: event.message || null,
      };
    default:
      return state;
  }
}

export function classifyDashboardError(error, timedOut = false) {
  if (timedOut) return 'timeout';
  if (error?.name === 'AbortError') return 'cancelled';
  if (Number.isInteger(error?.status)) return 'http';
  if (error instanceof SyntaxError) return 'parse';
  return 'network';
}

export function isDegradedSectionPayload(payload) {
  return payload?.support?.level === 'degraded';
}

export function dashboardLocaleRenderMode(state) {
  if (state?.loadState?.phase === 'error') return 'error';
  if (state?.rawData) return 'data';
  return 'loading';
}

// Run and job timestamps have one-second precision.
export function isNewerSyncRun(run, job) {
  if (!run || !job?.finished_at) return false;
  const localFinish = Date.parse(job.finished_at);
  const start = Date.parse(run.started_at);
  return start > localFinish || (start === localFinish && Date.parse(run.finished_at) > localFinish);
}
