import { UI_COPY } from '../copy.js';
import { escapeHtml, fetchLogs, formatDateTime, formatNumber } from '../data.js';
const view = { generation: 0, signature: '', session: '', rows: [], cursor: null, loading: false, error: null, raw: new Map() };
export function logsGenerationIsCurrent(currentGeneration, requestGeneration, currentSignature, requestSignature) { return currentGeneration === requestGeneration && currentSignature === requestSignature; }
export function logsTimeContent(value, timezone) {
  const raw = String(value ?? '').trim();
  if (!raw) return { text: '--', title: '' };
  return { text: formatDateTime(raw, timezone), title: raw };
}
export function logsTextContent(value) {
  const text = String(value ?? '').trim();
  if (!text) return { text: '--', title: '' };
  return { text, title: text };
}
export function isLogsRowActivationKey(key) { return key === 'Enter' || key === ' ' || key === 'Spacebar'; }
function signature(state) { return JSON.stringify({ filters: state?.filters || {}, range: state?.rangePreset, asOf: state?.asOf, window: state?.trendWindow, drill: state.recordTrail, session: view.session }); }
function clippedCell(className, content) {
  const title = content.title ? ` title="${escapeHtml(content.title)}"` : '';
  return `<td class="${className}"><span class="logs-cell-clip"${title}>${escapeHtml(content.text)}</span></td>`;
}
const usd = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 8 });
function eventCost(row, copy) {
  if (!row.pricing_status || row.pricing_status === 'unpriced') return escapeHtml(copy.unpriced);
  return `${usd.format(row.cost_usd)} <small>${escapeHtml(row.pricing_status === 'source_reported' ? copy.reported : copy.catalog)}</small>`;
}
function eventDetails(row, copy) {
  const labels = UI_COPY.explorer.values.tokenTypes;
  const fields = [[labels.input, row.input_tokens], [labels.cache_read, row.cache_read_tokens],
    [labels.cache_creation, row.cache_creation_tokens], [labels.output, row.output_tokens],
    [labels.reasoning_output, row.reasoning_output_tokens], [UI_COPY.statistics.pricing, row.pricing_source],
    [copy.project, row.project_path]];
  return '<dl class="record-detail">' + fields.filter(([, value]) => value != null).map(([label, value]) =>
    `<div><dt>${escapeHtml(label)}</dt><dd>${escapeHtml(String(value))}</dd></div>`).join('') + '</dl>';
}
function render(state) {
  const root = document.getElementById('logs-viewer');
  if (!root) return;
  const copy = UI_COPY.sessionAnalytics.logs;
  if (state.rawData?.access?.mode === 'public_read_only') { root.textContent = UI_COPY.hero.unavailable; return; }
  if (state.mode === 'snapshot') { root.innerHTML = `<div class="empty-state">${escapeHtml(copy.liveOnly)}</div>`; return; }
  const filter = view.session ? `<div class="logs-session-filter"><span>${escapeHtml(copy.session)}: <strong>${escapeHtml(state.recordSessionLabel || view.session)}</strong></span><button type="button" class="btn" data-rank-back>${escapeHtml(state.recordSessionKind === 'recent' ? UI_COPY.sessionAnalytics.topSessions.recentBack : UI_COPY.sessionAnalytics.topSessions.back)}</button><button type="button" class="btn" data-clear-session>${escapeHtml(copy.clear)}</button></div>` : '';
  const drill = state.recordTrail?.length ? `<div class="record-drill"><strong>${state.recordTrail.map(item => escapeHtml(item.label)).join(' › ')}</strong> <button type="button" class="btn" data-clear-drill>${escapeHtml(UI_COPY.statistics.restore)}</button></div>` : '';
  const rows = view.rows.map((row) => {
    const eventKey = row.event_key;
    const rawId = `log-raw-${eventKey}`;
    const time = logsTimeContent(row.event_at, state.filters?.timezone);
    const timeTitle = time.title ? ` title="${escapeHtml(time.title)}"` : '';
    return `<tr data-log-key="${escapeHtml(eventKey)}" tabindex="0" aria-expanded="false" aria-controls="${escapeHtml(rawId)}"><td class="logs-cell-time"><span class="logs-cell-clip"${timeTitle}>${escapeHtml(time.text)}</span></td><td class="logs-cell-source"><span class="agent-tag" data-source="${escapeHtml(row.source || '')}">${escapeHtml(row.source || '--')}</span></td>${clippedCell('logs-cell-model', logsTextContent(row.model))}${clippedCell('logs-cell-session', logsTextContent(row.session_label || row.session_id))}<td class="logs-cell-tokens num">${formatNumber(row.total_tokens || 0)}</td><td class="logs-cell-cost num">${eventCost(row, copy)}</td>${clippedCell('logs-cell-project', logsTextContent(row.project_label))}</tr><tr class="log-raw-row" id="${escapeHtml(rawId)}" data-raw-for="${escapeHtml(eventKey)}" hidden><td colspan="7">${eventDetails(row, copy)}<pre>${escapeHtml(view.raw.get(eventKey) || copy.rawLoading)}</pre></td></tr>`;
  }).join('');
  const table = rows ? `<div class="logs-table-wrap"><table class="data-table logs-table"><thead><tr><th class="logs-col-time">${copy.time}</th><th class="logs-col-source">${copy.source}</th><th class="logs-col-model">${copy.model}</th><th class="logs-col-session">${copy.session}</th><th class="logs-col-tokens r">${copy.tokens}</th><th class="logs-col-cost r">${copy.cost}</th><th class="logs-col-project">${copy.project}</th></tr></thead><tbody>${rows}</tbody></table></div>` : view.error ? '' : `<div class="empty-state compact">${escapeHtml(view.loading ? copy.loading : copy.empty)}</div>`;
  root.innerHTML = `${drill}${filter}${view.error ? `<p class="logs-error" role="alert">${escapeHtml(view.error)} <button type="button" class="btn" data-log-retry>${escapeHtml(UI_COPY.hero.retry)}</button></p>` : ''}${table}${view.loading ? `<button type="button" class="btn" data-log-cancel>${escapeHtml(copy.cancel)}</button>` : ''}${!view.cursor && rows && !view.loading ? `<p role="status">${escapeHtml(copy.end)}</p>` : ''}${view.cursor && !view.error ? `<button class="btn logs-more" type="button" data-load-more ${view.loading ? 'disabled' : ''}>${copy.more}</button>` : ''}`;
  root.querySelector('[data-rank-back]')?.addEventListener('click', state.returnToRank);
  root.querySelector('[data-clear-drill]')?.addEventListener('click', state.undoRecordDrill);
  root.querySelector('[data-log-retry]')?.addEventListener('click', () => void loadPage(state, Boolean(view.cursor), false, true));
  root.querySelector('[data-log-cancel]')?.addEventListener('click', () => {
    view.generation++;
    view.controller?.abort();
    view.loading = false;
    view.error = copy.cancelled;
    render(state);
  });
  root.querySelector('[data-clear-session]')?.addEventListener('click', () => {
    view.session = '';
    state.recordSession = '';
    state.recordSessionLabel = '';
    window.history.replaceState({...window.history.state, rankedSession:null}, '');
    resetLogsViewer(state);
    if (state.reloadRecords) state.reloadRecords();
    else void loadPage(state, false, false, true);
  });
  root.querySelector('[data-load-more]')?.addEventListener('click', () => void loadPage(state, true, false, true));
  root.querySelectorAll('[data-log-key]').forEach((row) => {
    row.addEventListener('click', () => void toggleRaw(state, row.dataset.logKey));
    row.addEventListener('keydown', (event) => {
      if (!isLogsRowActivationKey(event.key)) return;
      event.preventDefault();
      void toggleRaw(state, row.dataset.logKey);
    });
  });
}
async function toggleRaw(state, eventKey) {
  const detail = document.querySelector(`[data-raw-for="${CSS.escape(eventKey)}"]`);
  if (!detail) return;
  const row = document.querySelector(`[data-log-key="${CSS.escape(eventKey)}"]`);
  detail.hidden = !detail.hidden;
  row?.setAttribute('aria-expanded', String(!detail.hidden));
  if (detail.hidden || view.raw.has(eventKey)) return;
  const generation = view.generation;
  try {
    const page = await state.enqueueSecondary(() => fetchLogs(state, {
      eventKey, session: view.session, cache: false, signal: state.rangeReloadController?.signal,
    }), true);
    if (generation !== view.generation) return;
    const raw = page?.records?.[0]?.raw_json || UI_COPY.sessionAnalytics.logs.rawUnavailable;
    view.raw.set(eventKey, raw);
    detail.querySelector('pre').textContent = raw;
  } catch (error) {
    if (generation === view.generation && error?.name !== 'AbortError') {
      detail.querySelector('pre').textContent = error.message || UI_COPY.hero.panelFailure;
    }
  }
}
async function loadPage(state, append = false, scheduled = false, focusPage = false) {
  if ((state.page && state.page !== 'records') || state.mode === 'snapshot' || !state.rawData || state.rawData.access?.mode === 'public_read_only' || view.loading) return;
  const nextSignature = signature(state);
  if (nextSignature !== view.signature) { view.signature = nextSignature; view.historical = false; view.rows = []; view.cursor = null; view.raw.clear(); }
  const firstNew = append ? view.rows.length : 0;
  if (!append && view.historical) return;
  const generation = ++view.generation;
  view.controller = new AbortController();
  const signal = state.rangeReloadController?.signal;
  const controller = view.controller;
  const abort = () => controller.abort();
  if (signal?.aborted) abort();
  else signal?.addEventListener('abort', abort, { once: true });
  view.loading = true;
  view.error = null;
  render(state);
  try {
    const options = { session: view.session, cursor: append ? view.cursor : null, cache: scheduled && !append, signal: controller.signal };
    const load = () => fetchLogs(state, options);
    const page = await (scheduled ? load() : state.enqueueSecondary(load, true));
    if (!logsGenerationIsCurrent(view.generation, generation, signature(state), nextSignature)) return;
    view.rows = append ? [...view.rows, ...(page.records || [])] : (page.records || []);
    view.cursor = page.next_cursor || null;
    if (append) view.historical = true;
  } catch (error) {
    if (generation === view.generation && error?.name !== 'AbortError') view.error = error.message || UI_COPY.hero.panelFailure;
    if (scheduled) throw error;
  } finally {
    signal?.removeEventListener('abort', abort);
    if (generation === view.generation) {
      view.loading = false;
      render(state);
      if (focusPage && document.activeElement === document.body) {
        const root = document.getElementById('logs-viewer');
        (root.querySelectorAll('[data-log-key]')[firstNew] || root.querySelector('[data-load-more]'))?.focus();
      }
    }
  }
}
export function resetLogsViewer(state) { view.session = state.recordSession || ''; view.generation += 1; view.controller?.abort(); view.signature = ''; view.historical = false; view.rows = []; view.cursor = null; view.loading = false; view.error = null; view.raw.clear(); render(state); }
export function loadInitialLogs(state) { return loadPage(state, false, true); }
export function setupLogsViewer(state) {
  render(state);
  window.addEventListener('llmusage:session-select', (event) => {
    view.session = String(event.detail?.session || '');
    state.recordSession = view.session;
    state.recordTrail = [];
    resetLogsViewer(state);
  });
}
