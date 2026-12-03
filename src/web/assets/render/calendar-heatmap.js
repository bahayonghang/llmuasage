import { isSingleDayRange } from '../load-state.js';
import { UI_COPY } from '../copy.js';
import { escapeHtml, formatNumber } from '../data.js';
import { heatmapLevels } from '../data/derive.js';

const CELL_SIZE = 16;
const CELL_GAP = 2;
const STEP = CELL_SIZE + CELL_GAP;
const LABEL_WIDTH = 36;
const HEADER_HEIGHT = 16;
const STRIP_MAX_DAYS = 31;
let metric = 'tokens';


function activeMetricValue(row) {
  return metric === 'events' ? Number(row?.event_count || 0) : Number(row?.total_tokens || 0);
}

function setDateInputs(since, until) {
  const sinceInput = document.getElementById('filter-since');
  const untilInput = document.getElementById('filter-until');
  if (sinceInput) sinceInput.value = since || '';
  if (untilInput) untilInput.value = until || '';
}

function restoreDateFocus(container, state) {
  if (!state.heatmapFocusDate) return;
  const active = document.activeElement;
  if (active === document.body || container.contains(active)) {
    const button = [...container.querySelectorAll('[data-date]')].find((cell) => cell.dataset.date === state.heatmapFocusDate);
    if (!button) return;
    button.focus({ preventScroll: true });
  }
  state.heatmapFocusDate = null;
}

function applyDate(date, state) {
  if (state.mode === 'snapshot') return;
  if (state.onRecordDrill && !state.rawData?.heatmap?.some(row => row.date === date && row.event_count > 0)) return;
  if (state.onRecordDrill) {
    if (state.recordTrail?.at(-1)?.calendar === date) state.undoRecordDrill();
    else state.onRecordDrill({filter: {since: date, until: date}, label: date, calendar: date});
    return;
  }
  const active = document.activeElement;
  if (active?.dataset?.date === date && active.matches(':focus-visible')) state.heatmapFocusDate = date;
  state.filters ||= {};
  const previousRange = state.heatmapDrill;
  const parent = previousRange || state.filters;
  if ((parent.since && date < parent.since) || (parent.until && date > parent.until)) return;
  const selected = state.filters.since === date && state.filters.until === date;
  if (selected && previousRange) {
    setDateInputs(previousRange.since, previousRange.until);
    state.filters.since = previousRange.since;
    state.filters.until = previousRange.until;
    state.rangePreset = previousRange.rangePreset;
    state.trendWindow = previousRange.trendWindow;
    state.heatmapDrill = null;
  } else {
    state.heatmapDrill = previousRange || {
      date,
      since: state.filters.since || '',
      until: state.filters.until || '',
      rangePreset: state.rangePreset || 'all',
      trendWindow: state.trendWindow,
    };
    setDateInputs(date, date);
    state.filters.since = date;
    state.filters.until = date;
    state.rangePreset = 'custom';
  }
  state.onHeatmapDateChange?.();
}

export function bindTooltip(container) {
  const tooltip = container.querySelector('.chart-tooltip');
  container.querySelectorAll('[data-tooltip]').forEach((cell) => {
    cell.addEventListener('mousemove', (event) => {
      tooltip.textContent = cell.dataset.tooltip;
      tooltip.hidden = false;
      tooltip.style.left = `${event.clientX}px`;
      tooltip.style.top = `${event.clientY - 8}px`;
    });
    cell.addEventListener('focus', () => {
      const bounds = cell.getBoundingClientRect();
      tooltip.textContent = cell.dataset.tooltip;
      tooltip.hidden = false;
      tooltip.style.left = `${bounds.left + bounds.width / 2}px`;
      tooltip.style.top = `${bounds.top - 4}px`;
    });
    for (const event of ['mouseleave', 'blur']) cell.addEventListener(event, () => { tooltip.hidden = true; });
  });
}

function rowTooltip(row, copy) {
  return `${row.date} · ${formatNumber(row.event_count || 0)} ${copy.eventCount} · ${formatNumber(row.total_tokens || 0)} ${copy.tokenCount}`;
}

function weekdayFull(date, copy) {
  const labels = copy.weekdaysFull || [];
  const day = new Date(`${date}T00:00:00Z`).getUTCDay();
  return labels[day] || '';
}

function widgetHead(copy, rangeNote) {
  return `
    <div class="ready-widget-head">
      <div><h3>${escapeHtml(copy.title)}</h3><p>${escapeHtml(copy.sub)} ${rangeNote}</p></div>
      <div class="seg heatmap-metric" role="group" aria-label="${escapeHtml(copy.metricAria)}">
        <button type="button" data-heatmap-metric="tokens" class="${metric === 'tokens' ? 'active' : ''}" aria-pressed="${metric === 'tokens'}">${escapeHtml(copy.tokens)}</button>
        <button type="button" data-heatmap-metric="events" class="${metric === 'events' ? 'active' : ''}" aria-pressed="${metric === 'events'}">${escapeHtml(copy.events)}</button>
      </div>
    </div>`;
}

export function scaleHtml(copy) {
  return `<div class="heatmap-scale"><span>${escapeHtml(copy.less)}</span>${[0, 1, 2, 3, 4].map((level) => `<span class="hm-key hm-l${level}"></span>`).join('')}<span>${escapeHtml(copy.more)}</span></div>`;
}

function bindHeatmap(container, context, state) {
  container.querySelectorAll('[data-heatmap-metric]').forEach((button) => {
    button.addEventListener('click', () => {
      metric = button.dataset.heatmapMetric;
      renderCalendarHeatmap(context, state);
      container.querySelector(`[data-heatmap-metric="${metric}"]`)?.focus();
    });
  });
  container.querySelectorAll('[data-date]').forEach((cell) => {
    cell.addEventListener('click', () => applyDate(cell.dataset.date, state));
    if (cell.tagName !== 'BUTTON') {
      cell.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          applyDate(cell.dataset.date, state);
        }
      });
    }
  });
  bindTooltip(container);
}

function renderDayStrip(rows, levels, copy, selectedDate) {
  const cells = rows.map((row, index) => {
    const date = String(row.date || '');
    const tooltip = rowTooltip(row, copy);
    const selected = selectedDate === date;
    return `<button type="button" class="heatmap-day-cell${selected ? ' selected' : ''}" data-date="${escapeHtml(date)}" data-tooltip="${escapeHtml(tooltip)}" aria-label="${escapeHtml(tooltip)}" aria-pressed="${selected ? 'true' : 'false'}"><span class="heatmap-day-dow">${escapeHtml(weekdayFull(date, copy))}</span><span class="heatmap-day-date">${escapeHtml(date.slice(5))}</span><span class="heatmap-day-swatch hm-l${levels[index]}"></span></button>`;
  }).join('');
  return `<div class="heatmap-day-strip">${cells}</div>`;
}

function renderWeekCalendar(rows, levels, copy, selectedDate) {
  const firstDow = new Date(`${rows[0].date}T00:00:00Z`).getUTCDay();
  const weekCount = Math.floor((rows.length - 1 + firstDow) / 7) + 1;
  const width = LABEL_WIDTH + weekCount * STEP;
  const rangeClass = weekCount >= 40 ? ' is-long-range' : '';
  const weekdays = copy.weekdays;
  const weekdayLabels = weekdays.map((label, index) => label
    ? `<text class="heatmap-axis" x="0" y="${HEADER_HEIGHT + index * STEP + 12}">${label}</text>`
    : '').join('');
  let previousMonth = '';
  let monthLabels = '';
  const cells = rows.map((row, index) => {
    const date = String(row.date || '');
    const day = new Date(`${date}T00:00:00Z`).getUTCDay();
    const week = Math.floor((index + firstDow) / 7);
    const month = date.slice(0, 7);
    if (month !== previousMonth && day <= 3) {
      monthLabels += `<text class="heatmap-axis" x="${LABEL_WIDTH + week * STEP}" y="10">${escapeHtml(date.slice(5, 7))}</text>`;
    }
    previousMonth = month;
    const tooltip = rowTooltip(row, copy);
    return `<rect class="hm-cell hm-l${levels[index]}${selectedDate === date ? ' selected' : ''}" data-date="${escapeHtml(date)}" data-tooltip="${escapeHtml(tooltip)}" role="button" tabindex="0" aria-label="${escapeHtml(tooltip)}" x="${LABEL_WIDTH + week * STEP}" y="${HEADER_HEIGHT + day * STEP}" width="${CELL_SIZE}" height="${CELL_SIZE}" rx="2"><title>${escapeHtml(tooltip)}</title></rect>`;
  }).join('');
  return `<div class="heatmap-scroll"><svg class="calendar-heatmap-svg${rangeClass}" viewBox="0 0 ${width} 146" width="${width}" height="146" role="group" aria-label="${escapeHtml(copy.title)}">${monthLabels}${weekdayLabels}${cells}</svg></div>`;
}

export function renderCalendarHeatmap(context, state = {}) {
  const container = document.getElementById('calendar-heatmap');
  if (!container) return;
  const copy = UI_COPY.readyWidgets.heatmap;
  const support = context.panels.heatmap_support;
  const active = document.activeElement;
  if (active?.dataset?.date && container.contains(active) && active.matches(':focus-visible')) {
    state.heatmapFocusDate = active.dataset.date;
  }

  if (isSingleDayRange(state) && !state.onRecordDrill) {
    const date = state.filters?.since;
    const drilled = Boolean(date && state.heatmapDrill?.date === date);
    container.hidden = !drilled;
    container.innerHTML = drilled ? `<div class="ready-widget-head"><h3>${escapeHtml(copy.title)}</h3></div>
      <button type="button" class="btn heatmap-restore" data-date="${escapeHtml(date)}" aria-pressed="true">${escapeHtml(date)} · ${escapeHtml(UI_COPY.statistics.restore)}</button>` : '';
    if (drilled) {
      container.querySelector('[data-date]').addEventListener('click', () => applyDate(date, state));
      restoreDateFocus(container, state);
    }
    return;
  }
  state.heatmapDrill = null;

  container.hidden = false;
  const rows = [...(context.panels.heatmap || [])].sort((a, b) => String(a.date).localeCompare(String(b.date)));
  if (support?.level === 'loading') {
    container.innerHTML = `<div class="ready-widget-head"><div><h3>${escapeHtml(copy.title)}</h3><p>${escapeHtml(copy.sub)}</p></div></div><div class="empty-state compact">${escapeHtml(copy.loading)}</div>`;
    return;
  }
  if (!rows.some((row) => Number(row.event_count || 0) > 0)) {
    const message = support?.reason || copy.empty;
    container.innerHTML = `<div class="ready-widget-head"><div><h3>${escapeHtml(copy.title)}</h3><p>${escapeHtml(copy.sub)}</p></div></div><div class="empty-state compact">${escapeHtml(message)} ${rows.length ? escapeHtml(rows[0].date + ' – ' + rows.at(-1).date) : ''}</div>`;
    return;
  }

  const values = rows.map(activeMetricValue);
  const levels = heatmapLevels(values);
  const selectedDate = state.recordTrail?.at(-1)?.calendar || (state?.filters?.since === state?.filters?.until ? state.filters.since : null);
  const rangeNote = `<span>${escapeHtml(rows[0].date)} – ${escapeHtml(rows.at(-1).date)}</span>`;
  const chart = rows.length <= STRIP_MAX_DAYS
    ? renderDayStrip(rows, levels, copy, selectedDate)
    : renderWeekCalendar(rows, levels, copy, selectedDate);

  const zero = rows.every((row) => Number(row.total_tokens) === 0)
    ? `<p class="statistics-note">${escapeHtml(UI_COPY.hero.recordedZero)}</p>` : '';
  container.innerHTML = `${widgetHead(copy, rangeNote)}${zero}${chart}${scaleHtml(copy)}<div class="chart-tooltip" hidden></div>`;
  if (state.mode === 'snapshot') {
    container.querySelectorAll('[data-date]').forEach((cell) => cell.setAttribute('aria-disabled', 'true'));
  }
  bindHeatmap(container, context, state);
  restoreDateFocus(container, state);
}
