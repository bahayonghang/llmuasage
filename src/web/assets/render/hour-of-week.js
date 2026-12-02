import { UI_COPY } from '../copy.js';
import { escapeHtml, formatNumber } from '../data.js';
import { bindTooltip, scaleHtml } from './calendar-heatmap.js';

const CELL = 17, STEP = 19, LEFT = 29, TOP = 18;
const DOW_ORDER = [6, 0, 1, 2, 3, 4, 5];

function level(value, max) {
  if (!value || !max) return 0;
  return Math.min(4, Math.ceil(value / max * 4));
}

export function renderHourOfWeek(context, state = {}) {
  const root = document.getElementById('hour-of-week');
  if (!root) return;
  const copy = UI_COPY.sessionAnalytics.hourOfWeek;
  const payload = context?.panels?.hour_of_week;
  const rows = Array.isArray(payload) ? payload : (payload?.rows || []);
  const max = Math.max(0, ...rows.map((row) => Number(row.total_tokens || 0)));
  const snapshot = state.mode === 'snapshot';
  const timezone = snapshot ? copy.exportZone : state.filters?.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone || 'local';
  const head = `<div class="ready-widget-head"><div><h3>${escapeHtml(copy.title)} <span class="timezone-note">${escapeHtml(timezone)}</span></h3><p>${escapeHtml(snapshot ? copy.exportSub : copy.sub)}</p></div></div>`;
  const active = rows.filter((row) => row.event_count > 0 || row.total_tokens > 0);
  if (payload?.support?.level === 'loading' || !active.length) {
    const message = payload?.support?.level === 'loading' ? copy.loading : payload?.support?.reason || copy.empty;
    root.innerHTML = `${head}<div class="empty-state compact">${escapeHtml(message)}</div>`;
    return;
  }

  const time = (hour) => `${String(hour).padStart(2, '0')}:00`;
  const byCell = new Map(rows.map((row) => [`${row.dow}:${row.hour}`, row]));
  const hours = Array.from({ length: 24 }, (_, hour) => hour % 3 === 0
    ? `<text class="heatmap-axis" x="${LEFT + hour * STEP + 2}" y="12">${hour}</text>` : '').join('');
  const days = DOW_ORDER.map((dow, row) =>
    `<text class="heatmap-axis" x="0" y="${TOP + row * STEP + 12}">${escapeHtml(copy.weekdays[dow])}</text>`).join('');
  const cells = DOW_ORDER.flatMap((dow, index) => Array.from({ length: 24 }, (_, hour) => {
    const row = byCell.get(`${dow}:${hour}`);
    const tokens = row?.total_tokens || 0;
    const tip = `${copy.weekdays[dow]} ${time(hour)} · ${formatNumber(tokens)} ${copy.tokens} · ${formatNumber(row?.event_count || 0)} ${copy.events}`;
    return `<rect class="hm-cell hm-l${level(tokens, max)}" x="${LEFT + hour * STEP}" y="${TOP + index * STEP}" width="${CELL}" height="${CELL}" rx="2" data-tooltip="${escapeHtml(tip)}"><title>${escapeHtml(tip)}</title></rect>`;
  })).join('');
  const values = active.map((row) => `<tr><th scope="row">${escapeHtml(copy.weekdays[row.dow])} ${time(row.hour)}</th><td class="r">${formatNumber(row.total_tokens)}</td><td class="r">${formatNumber(row.event_count)}</td></tr>`).join('');
  root.innerHTML = `${head}
    ${max ? '' : `<p class="statistics-note">${escapeHtml(UI_COPY.hero.recordedZero)}</p>`}
    <div class="heatmap-scroll"><svg class="hour-week-svg" viewBox="0 0 489 155" width="489" height="155" role="img" aria-label="${escapeHtml(copy.title)}">${hours}${days}${cells}</svg></div>
    ${scaleHtml(UI_COPY.readyWidgets.heatmap)}
    <details class="hour-values"><summary>${escapeHtml(UI_COPY.statistics.exactHours)}</summary>
      <table class="panel-table"><thead><tr><th>${escapeHtml(UI_COPY.sections.trend.tableTime)}</th><th class="r">${escapeHtml(copy.tokens)}</th><th class="r">${escapeHtml(copy.events)}</th></tr></thead><tbody>${values}</tbody></table>
      <p class="statistics-note">${escapeHtml(UI_COPY.statistics.noOtherActivity)}</p>
    </details><div class="chart-tooltip" hidden></div>`;
  bindTooltip(root);
}
