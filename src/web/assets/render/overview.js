import { normalizeIsoDateValue } from '../data/format.js';
import { isSingleDayRange } from '../load-state.js';
import { UI_COPY, getShellCopy } from '../copy.js';
import { escapeHtml, formatDateTime, formatNumber } from '../data.js';
import { latestEvent } from './hero.js';

export const HOME_PANELS = Object.freeze({
  home_overview: 'summary-cards', heatmap: 'calendar-heatmap', trends_daily: 'trends-daily',
  top_sessions: 'top-sessions', hour_of_week: 'hour-of-week',
});

function homePanelTitle(section) {
  const { readyWidgets, sessionAnalytics } = UI_COPY;
  return {
    home_overview: UI_COPY.hero.summaryKicker, heatmap: readyWidgets.heatmap.title,
    trends_daily: readyWidgets.trendsDaily.title, top_sessions: sessionAnalytics.topSessions.title,
    hour_of_week: sessionAnalytics.hourOfWeek.title,
  }[section];
}

export function renderPanelFailure(section, state, support) {
  const el = document.getElementById(HOME_PANELS[section]);
  if (!el) return;
  const copy = UI_COPY.hero;
  const message = support?.forbidden ? copy.panelForbidden : support?.timeout ? copy.panelTimeout : copy.panelFailure;
  el.innerHTML = `<div class="panel-retry" role="status"><strong>${escapeHtml(homePanelTitle(section))}</strong>
    <span>${escapeHtml(message)}</span>
    ${state?.mode === 'live' ? `<button type="button" class="btn" data-retry-section="${section}">${escapeHtml(copy.retry)}</button>` : ''}</div>`;
}

function rangeDescription(raw, state) {
  if (state.mode === 'snapshot' && !raw.resolved_range) return UI_COPY.hero.snapshotRange;
  const range = raw.resolved_range || state.filters || {};
  const since = normalizeIsoDateValue(range.since);
  const until = normalizeIsoDateValue(range.until);
  if (range.rolling || (state.rangePreset === 'rolling24h' && state.asOf)) {
    const end = range.rolling?.[1] || state.asOf;
    const start = range.rolling?.[0] || new Date(Date.parse(end) - 86400000).toISOString();
    const zone = state.filters?.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone;
    const label = [formatDateTime(start, zone), formatDateTime(end, zone)].join(' – ');
    return [getShellCopy('shell.filters.range.rolling24h'), label, zone, since === until ? since : ''].filter(Boolean).join(' · ');
  }
  if (since && until) return since === until ? since : `${since} – ${until}`;
  if (since) return `${UI_COPY.hero.from} ${since}`;
  if (until) return `${UI_COPY.hero.through} ${until}`;
  if (raw.resolved_range) return UI_COPY.hero.allTime;
  // Public responses omit resolved bounds. With no usable explicit dates the server
  // falls back to the request's range or trend window.
  const preset = state.rangePreset === 'custom' ? state.trendWindow : state.rangePreset;
  switch (preset) {
    case 'today': return getShellCopy('shell.filters.range.today');
    case '1d': case 'day': return UI_COPY.hero.yesterdayToday;
    case '7d': case 'week': return getShellCopy('shell.filters.range.7d');
    case '30d': case 'month': return getShellCopy('shell.filters.range.30d');
    default: return UI_COPY.hero.allTime;
  }
}

export function renderOverviewNotice(raw, state) {
  const notice = document.getElementById('overview-notice');
  if (!notice || !state) return;
  const copy = UI_COPY.hero;
  const publicView = raw?.access?.mode === 'public_read_only';
  const snapshot = state.mode === 'snapshot';
  const coreReady = ['secondary_loading', 'complete'].includes(state.loadState?.phase);
  if (coreReady || state.loadState?.phase === 'error') {
    const total = document.getElementById('overview-total');
    const period = document.getElementById('overview-period');
    const tokens = raw?.overview?.total?.total_tokens;
    const readable = coreReady && Number.isFinite(tokens);
    const value = readable ? formatNumber(tokens) : '—';
    const range = readable ? rangeDescription(raw, state) : copy.error.title;
    if (total && total.textContent !== value) total.textContent = value;
    if (period && period.textContent !== range) period.textContent = range;
    const scope = document.getElementById('overview-scope');
    const source = state.filters?.source || getShellCopy('shell.filters.allSources');
    const scopeLabel = readable && !snapshot ? [source, state.filters?.model].filter(Boolean).join(' · ') : '';
    if (scope && scope.textContent !== scopeLabel) scope.textContent = scopeLabel;
  }
  const singleDay = isSingleDayRange(state);
  const settled = new Set(state.loadState?.settledSections || []);
  const empty = coreReady && raw?.overview?.total_events === 0 && !Object.keys(HOME_PANELS).some((section) => {
    if (!snapshot && !settled.has(section)) return false;
    const payload = raw[section];
    if (section === 'home_overview') return payload?.summary?.total_requests > 0;
    const rows = Array.isArray(payload) ? payload : payload?.rows || [];
    return section === 'top_sessions' ? rows.length > 0 : rows.some((row) => row.event_count > 0 || row.total_tokens > 0);
  });
  const hidden = {};
  for (const [section, id] of Object.entries(HOME_PANELS)) {
    const el = document.getElementById(id);
    const level = raw?.[section]?.support?.level;
    hidden[section] = publicView || (section === 'heatmap' && singleDay && !(state.heatmapDrill && state.heatmapDrill.date === state.filters?.since)) || (empty &&
      (snapshot || settled.has(section)) && level !== 'loading' && level !== 'degraded');
    if (el) el.hidden = hidden[section];
  }
  const heatmaps = document.querySelector('.analytics-heatmaps');
  if (heatmaps) heatmaps.hidden = hidden.heatmap && hidden.hour_of_week;
  const grid = document.querySelector('.ready-widgets-grid');
  if (grid) grid.hidden = hidden.heatmap && hidden.hour_of_week && hidden.top_sessions && hidden.trends_daily;
  const center = document.getElementById('sync-command-center');
  if (center) center.hidden = coreReady && (publicView || (snapshot && !raw?.sync_command_center?.last_run));
  const show = coreReady && (empty || publicView);
  notice.hidden = !show;
  if (!show) return;
  const known = Array.isArray(raw?.source_summary);
  const history = (raw?.source_summary || []).filter((row) => row.last_event_at);
  const emptyDatabase = !snapshot && !publicView && known && !history.length;
  const filters = state.filters || {};
  const restricted = Boolean(filters.source || filters.model || filters.project_hash || filters.host || filters.host_id);
  const relevantHistory = filters.model || filters.project_hash || filters.host || filters.host_id ? [] :
    history.filter((row) => !filters.source || filters.source === row.source);
  const last = latestEvent(relevantHistory);
  const range = rangeDescription(raw, state);
  const title = !empty ? '' : emptyDatabase ? copy.emptyDatabase : copy.emptyRange;
  const hint = publicView ? copy.publicHint : snapshot ? copy.snapshotHint : emptyDatabase ? copy.emptyDatabaseHint
    : restricted ? copy.adjustFilters : '';
  const date = !publicView && !snapshot && last ? `${copy.latestKnown} · ${formatDateTime(last, filters.timezone)}` : '';
  const action = snapshot || publicView ? '' : emptyDatabase ? `<a class="btn" href="#sync-command-center">${escapeHtml(copy.syncAction)}</a>`
    : state.rangePreset !== 'all' ? `<button type="button" class="btn" data-view-all>${escapeHtml(copy.viewAll)}</button>` : '';
  const html = `<div class="overview-notice-content"><div>${title ? `<h2>${escapeHtml(title)}</h2>` : ''}
    ${[empty && range, hint, date].filter(Boolean).map((part) => `<p>${escapeHtml(part)}</p>`).join('')}</div>${action}</div>`;
  if (notice.dataset.markup !== html) {
    notice.innerHTML = html;
    notice.dataset.markup = html;
  }
}
