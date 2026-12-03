import assert from 'node:assert/strict';
import test from 'node:test';

import {
  SECONDARY_SECTIONS,
  createSecondaryQueue,
  secondaryPlan,
  armDashboardCoreDeadline,
  classifyDashboardError,
  createDashboardLoadState,
  dashboardLocaleRenderMode,
  isDegradedSectionPayload,
  reduceDashboardLoadState,
  runLoadersWithConcurrency,
} from '../../src/web/assets/load-state.js';

test('core deadline enters slow at 2s and aborts at 6s', () => {
  const timers = [];
  const events = [];
  const cancel = armDashboardCoreDeadline({
    setTimer(callback, delay) {
      const timer = { callback, delay, cleared: false };
      timers.push(timer);
      return timer;
    },
    clearTimer(timer) { timer.cleared = true; },
    onSlow() { events.push('slow'); },
    onTimeout() { events.push('timeout'); },
  });
  assert.deepEqual(timers.map((timer) => timer.delay), [2000, 6000]);
  timers[0].callback();
  assert.deepEqual(events, ['slow']);
  timers[1].callback();
  assert.deepEqual(events, ['slow', 'timeout']);
  cancel();
  assert.ok(timers.every((timer) => timer.cleared));
});

test('dashboard load reducer tracks slow core and exact secondary progress', () => {
  let state = createDashboardLoadState(7, 100);
  state = reduceDashboardLoadState(state, { type: 'slow', generation: 7 });
  assert.equal(state.phase, 'core_pending');
  assert.equal(state.slow, true);

  state = reduceDashboardLoadState(state, { type: 'core_succeeded', generation: 7 });
  assert.equal(state.phase, 'secondary_loading');
  assert.equal(state.secondarySettled, 0);

  for (const [index, section] of SECONDARY_SECTIONS.entries()) {
    state = reduceDashboardLoadState(state, {
      type: 'secondary_settled',
      generation: 7,
      section,
      degraded: section === 'optimize',
    });
    assert.equal(state.secondarySettled, index + 1);
  }
  assert.equal(state.phase, 'complete');
  assert.equal(state.secondaryDegraded, 1);
  assert.deepEqual(state.degradedSections, ['optimize']);

  const duplicate = reduceDashboardLoadState(state, {
    type: 'secondary_settled',
    generation: 7,
    section: 'optimize',
    degraded: true,
  });
  assert.equal(duplicate, state, 'a section settles at most once');
});

test('all secondary loaders use concurrency two and all settle after one rejects', async () => {
  let active = 0;
  let maxActive = 0;
  const seen = [];
  const loaders = Object.fromEntries(SECONDARY_SECTIONS.map((section) => [section, async () => {
    active += 1;
    maxActive = Math.max(maxActive, active);
    await new Promise((resolve) => setImmediate(resolve));
    active -= 1;
    if (section === 'tools') throw new Error('tools failed');
    return { section };
  }]));

  await runLoadersWithConcurrency(loaders, 2, (section, payload, error) => {
    seen.push({ section, payload, error });
  });
  assert.equal(maxActive, 2);
  assert.deepEqual(seen.map((entry) => entry.section).sort(), [...SECONDARY_SECTIONS].sort());
  assert.equal(seen.find((entry) => entry.section === 'tools').error.message, 'tools failed');
});

test('each ready widget can be the last response and rejects stale generations independently', () => {
  const readySections = ['home_overview', 'heatmap', 'trends_daily'];
  assert.equal(SECONDARY_SECTIONS.length, 10);
  for (const target of readySections) {
    let state = reduceDashboardLoadState(createDashboardLoadState(12), {
      type: 'core_succeeded',
      generation: 12,
    });
    for (const section of SECONDARY_SECTIONS.filter((section) => section !== target)) {
      state = reduceDashboardLoadState(state, {
        type: 'secondary_settled',
        generation: 12,
        section,
        degraded: false,
      });
    }
    assert.equal(state.phase, 'secondary_loading', `${target} must keep progress open`);
    const stale = reduceDashboardLoadState(state, {
      type: 'secondary_settled',
      generation: 11,
      section: target,
      degraded: false,
    });
    assert.equal(stale, state, `${target} stale result must be discarded`);
    state = reduceDashboardLoadState(state, {
      type: 'secondary_settled',
      generation: 12,
      section: target,
      degraded: false,
    });
    assert.equal(state.phase, 'complete', `${target} current result completes progress`);
  }
});

test('secondary result callback failures are not retried as loader failures', async () => {
  let callbackCalls = 0;
  await assert.rejects(
    runLoadersWithConcurrency(
      { activity: async () => ({ support: { level: 'ready' } }) },
      2,
      async () => {
        callbackCalls += 1;
        throw new Error('render failed');
      },
    ),
    /render failed/,
  );
  assert.equal(callbackCalls, 1);
});

test('stale generations cannot overwrite a retry', () => {
  const initial = createDashboardLoadState(1);
  const retry = reduceDashboardLoadState(initial, { type: 'retry', generation: 2 });
  const stale = reduceDashboardLoadState(retry, { type: 'failed', generation: 1, errorKind: 'http' });
  assert.equal(stale, retry);
  assert.equal(stale.phase, 'core_pending');
});

test('locale rendering follows current retry state instead of a captured initial error', () => {
  const state = {
    rawData: null,
    loadState: reduceDashboardLoadState(createDashboardLoadState(1), {
      type: 'failed',
      generation: 1,
      errorKind: 'network',
    }),
  };
  assert.equal(dashboardLocaleRenderMode(state), 'error');

  state.loadState = reduceDashboardLoadState(state.loadState, { type: 'retry', generation: 2 });
  state.loadState = reduceDashboardLoadState(state.loadState, { type: 'core_succeeded', generation: 2 });
  state.rawData = { overview: {} };
  assert.equal(dashboardLocaleRenderMode(state), 'data');
});

test('error classification and degraded detection are explicit', () => {
  assert.equal(classifyDashboardError(new Error('offline')), 'network');
  assert.equal(classifyDashboardError(Object.assign(new Error('bad'), { status: 503 })), 'http');
  assert.equal(classifyDashboardError(new SyntaxError('json')), 'parse');
  assert.equal(classifyDashboardError(new DOMException('aborted', 'AbortError')), 'cancelled');
  assert.equal(classifyDashboardError(new Error('late'), true), 'timeout');
  assert.equal(isDegradedSectionPayload({ support: { level: 'degraded' } }), true);
  assert.equal(isDegradedSectionPayload({ support: { level: 'no_data', supported: false } }), false);
});

test('duplicate reload reuses the active promise without aborting its controller', async () => {
  globalThis.window = {
    console: { info() {}, warn() {}, error() {} },
    location: { origin: 'http://127.0.0.1', search: '', pathname: '/', hash: '' },
    localStorage: null,
    matchMedia: () => ({ matches: false }),
    __LLMUSAGE_BOOTSTRAP__: { claim() {} },
  };
  globalThis.document = {
    readyState: 'loading',
    body: { dataset: { mode: 'live', appVersion: 'test' } },
    documentElement: {
      lang: 'en',
      dataset: { locale: 'en' },
      getAttribute() { return 'light'; },
      setAttribute() {},
    },
    addEventListener() {},
    getElementById() { return null; },
    querySelectorAll() { return []; },
  };

  const app = await import(`../../src/web/assets/app.js?reload-race=${Date.now()}`);
  let aborts = 0;
  const state = {
    reloadKey: (await import('../../src/web/assets/data/fetch.js')).buildFilterQuery({}),
    reloadPromise: Promise.resolve('existing'),
    rangeReloadController: { abort() { aborts += 1; } },
  };
  assert.equal(await app.reloadDashboard(state), 'existing');
  assert.equal(aborts, 0);
});


test('requested destination and calendar visibility determine the exact live plan', () => {
  const multi = { rangePreset: 'all' };
  assert.deepEqual(secondaryPlan(multi), ['statistics_distribution']);
  assert.deepEqual(secondaryPlan(multi, '#sessions'), ['session_analysis', 'top_sessions', 'hour_of_week', 'recent_sessions']);
  assert.deepEqual(secondaryPlan(multi, '#top-sessions'), ['top_sessions', 'session_analysis', 'hour_of_week', 'recent_sessions']);
  assert.deepEqual(secondaryPlan(multi, '#logs'), ['logs', 'record_distribution', 'heatmap']);
  assert.deepEqual(secondaryPlan({ rangePreset: '1d' }, '#records'), ['record_distribution','logs','heatmap']);
  assert.deepEqual(secondaryPlan(multi, '#status'), []);
  assert.deepEqual(secondaryPlan(multi, '#explorer'), ['explorer']);
  assert.equal(secondaryPlan(multi, '#tools-table')[0], 'tools');
  assert.deepEqual(secondaryPlan(multi, '#constructor'), ['statistics_distribution']);
  const readonly = reduceDashboardLoadState(createDashboardLoadState(1), { type: 'core_succeeded', sections: [] });
  assert.equal(readonly.phase, 'complete');
  assert.equal(readonly.secondaryTotal, 0);
});

test('manual requests share free slots and cancellation never starts queued work', async () => {
  const controller = new AbortController();
  const enqueue = createSecondaryQueue(1, controller.signal);
  const started = [];
  let release;
  const active = enqueue(() => new Promise((resolve) => { started.push('first'); release = resolve; }));
  const waiting = enqueue(() => started.push('background'));
  const urgent = enqueue(() => { started.push('retry'); controller.abort(); }, true);
  await Promise.resolve();
  assert.deepEqual(started, ['first']);
  const rejection = assert.rejects(waiting, { name: 'AbortError' });
  release();
  await Promise.all([active, urgent, rejection]);
  assert.deepEqual(started, ['first','retry']);
});

test('history restores the selected rolling cutoff once for same-page and cross-page traversal', async () => {
  const t0 = '2026-12-03T12:00:00Z';
  const t1 = '2026-12-03T13:03:00Z';
  const location = new URL('http://localhost/?range=rolling24h&timezone=UTC&as_of=' + t1 + '#overview');
  const events = new EventTarget();
  globalThis.window = { console, location, addEventListener: events.addEventListener.bind(events) };
  globalThis.document = {
    readyState: 'loading', addEventListener() {}, body: { dataset: { mode: 'live' } },
    querySelector() { return null; }, querySelectorAll() { return []; }, getElementById() { return null; },
  };
  const { setupNavigation } = await import('../../src/web/assets/app.js?navigation');
  const { buildFilterQuery } = await import('../../src/web/assets/data/fetch.js');
  const state = { mode: 'live', rangePreset: 'rolling24h', asOf: t1, trendWindow: 'day', filters: { timezone: 'UTC' } };
  const calls = [];
  setupNavigation(state, async (current) => {
    calls.push([current.page, new URLSearchParams(buildFilterQuery(current)).get('as_of')]);
  });

  location.searchParams.set('as_of', t0);
  events.dispatchEvent(new Event('popstate'));
  assert.deepEqual(calls, [['overview', t0]]);
  location.searchParams.set('as_of', t1);
  location.hash = 'records';
  events.dispatchEvent(new Event('popstate'));
  events.dispatchEvent(new Event('hashchange'));
  assert.deepEqual(calls, [['overview', t0], ['records', t1]]);
});
