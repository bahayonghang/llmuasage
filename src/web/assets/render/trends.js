import { UI_COPY, getLocale } from '../copy.js';
import { escapeHtml, formatClock, formatDateTime, formatNumber, formatTokenAmount, PANEL_LIMITS } from '../data.js';
import { buildTrendStats } from '../data/derive.js';

const logger = window.console;

function compactTrendLabel(label, timeZone) {
  const raw = String(label || '--');
  if (raw.includes('T')) {
    return formatClock(raw, timeZone);
  }
  if (/^\d{4}-\d{2}-\d{2}$/.test(raw)) {
    return raw.slice(5);
  }
  return raw;
}

function readableBucket(label, timeZone) {
  if (/^\d{4}(?:-\d{2}){0,2}$/.test(label)) return label;
  const offset = String(label || '').match(/[+-]\d{2}:\d{2}$/)?.[0];
  const time = formatDateTime(label, timeZone);
  return offset ? time + ' UTC' + offset : time;
}

let lastChartData = { rows: [], timeZone: undefined };
let trendResizeObserver = null;

/*
 * ========================================================================
 * 步骤0：按容器实测宽度布局趋势条形图
 * ========================================================================
 * 目标：
 * 1) viewBox 宽度跟随 SVG 像素宽度（1:1 映射），移除 preserveAspectRatio="none"
 *    后宽屏下轴标签/描边不再被横向拉伸
 * 2) 栅格线与基线用 x2="100%" 自适应，无需随 W 重算
 * 3) ResizeObserver 在容器变宽/变窄后重排，保持无变形
 */
function layoutTrendChart(chart, spotlightRows, timeZone) {
  if (!chart) return;
  const copy = UI_COPY.sections.trend;
  chart.setAttribute('aria-label', copy.chartAria);
  const measured = Math.round(chart.getBoundingClientRect().width);
  const W = measured > 1 ? measured : 720;
  const baseline = 200;
  const top = 40;
  const left = 44;
  chart.setAttribute('viewBox', `0 0 ${W} 220`);

  const max = Math.max(1, ...spotlightRows.map((row) => Number(row.total_tokens || 0)));
  const skipLabels = Math.max(1, Math.ceil(48 * spotlightRows.length / (W - left)));
  const colW = spotlightRows.length ? (W - left) / spotlightRows.length : W;
  const barW = Math.min(46, Math.max(14, colW * 0.58));

  let bars = '';
  let labels = '';

  if (!spotlightRows.length) {
    bars = `
      <text class="trend-empty-title" x="${W / 2}" y="96" text-anchor="middle">${escapeHtml(copy.emptyChart)}</text>
    `;
  } else {
    labels = [0, max].map((value) => `<text class="trend-axis-label" x="${left - 5}" y="${value === 0 ? baseline : top}" text-anchor="end">${escapeHtml(formatTokenAmount(value))}</text>`).join('');
    spotlightRows.forEach((row, i) => {
      const value = Number(row.total_tokens || 0);
      const h = (value / max) * (baseline - top);
      const x = left + i * colW + (colW - barW) / 2;
      const y = baseline - h;
      const isMax = value === max;
      const valueLabel = formatTokenAmount(value);
      const timeLabel = compactTrendLabel(row.label, timeZone);
      const displayTime = readableBucket(row.label, timeZone);
      const exact = `${displayTime} · ${formatNumber(value)} Token`;

      bars += `
        <g class="trend-bar-group" role="img" tabindex="0" aria-label="${escapeHtml(exact)}">
          <rect class="trend-bar-hit" x="${x - 4}" y="${top}" width="${barW + 8}" height="${baseline - top}" rx="8"></rect>
          <rect class="trend-bar ${isMax ? 'is-peak' : ''}" x="${x}" y="${y}" width="${barW}" height="${h}" rx="5"></rect>
          <title>${escapeHtml(exact)}</title>
        </g>
      `;

      if (isMax) {
        bars += `<text class="trend-peak-label" x="${x + barW / 2}" y="${Math.max(18, y - 7)}" text-anchor="middle">${escapeHtml(valueLabel)}</text>`;
      }

      if (i % skipLabels === 0) labels += `<text class="trend-axis-label" x="${x + barW / 2}" y="216" text-anchor="middle">${escapeHtml(timeLabel)}</text>`;
    });
  }

  document.getElementById('trends-bars').innerHTML = bars;
  document.getElementById('trends-labels').innerHTML = labels;
  const readout = document.getElementById('trend-readout');
  const groups = chart.querySelectorAll('.trend-bar-group');
  readout.textContent = groups[groups.length - 1]?.getAttribute('aria-label') || '';
  for (const group of groups) {
    const show = () => { readout.textContent = group.getAttribute('aria-label'); };
    group.addEventListener('focus', show);
    group.addEventListener('mouseenter', show);
  }
}

function ensureTrendResizeObserver(chart) {
  if (trendResizeObserver || typeof ResizeObserver === 'undefined' || !chart) return;
  let raf = 0;
  trendResizeObserver = new ResizeObserver(() => {
    if (raf) cancelAnimationFrame(raf);
    raf = requestAnimationFrame(() => layoutTrendChart(chart, lastChartData.rows, lastChartData.timeZone));
  });
  trendResizeObserver.observe(chart);
}

/*
 * ========================================================================
 * 步骤1：渲染趋势区
 * ========================================================================
 * 目标：
 * 1) 填充 3 个趋势统计卡
 * 2) 绘制趋势图表（最近 10 个时段）
 * 3) 填充趋势表格和来源分布
 */
export function renderTrends(context, timeZone) {
  logger.info('开始渲染趋势区');

  const copy = UI_COPY.sections.trend;
  const stats = buildTrendStats(context, timeZone);
  document.getElementById('trends-stats').innerHTML = stats
    .map(
      (stat) => `
      <div class="trends-stat">
        <div class="trends-stat-label">${escapeHtml(stat.label)}</div>
        <div class="trends-stat-value">${escapeHtml(stat.value)} Token</div>
        <div class="trends-stat-foot">${escapeHtml(stat.foot)}</div>
      </div>
    `,
    )
    .join('');

  const spotlightRows = context.trend.spotlightRows || [];
  lastChartData = { rows: spotlightRows, timeZone };
  const chart = document.getElementById('trends-chart');
  layoutTrendChart(chart, spotlightRows, timeZone);
  ensureTrendResizeObserver(chart);

  const tableRows = (context.trend.tableRows || [])
    .map(
      (row) => `
      <tr>
        <td title="${escapeHtml(readableBucket(row.label, timeZone))}">${escapeHtml(readableBucket(row.label, timeZone))}</td>
        <td class="r" title="${escapeHtml(`${formatNumber(row.total_tokens || 0)} Token`)}">${escapeHtml(formatNumber(row.total_tokens || 0))}</td>
      </tr>
    `,
    )
    .join('');

  const first = context.trend.tableRows?.[0]?.label || '';
  const unit = first.includes('–') || first.length === 4 ? ['年','Year'] : first.includes('T') ? ['小时','Hour'] : first.length === 10 ? ['日','Day'] : ['月','Month'];
  const heading = first ? [unit[getLocale() === 'en' ? 1 : 0], timeZone || Intl.DateTimeFormat().resolvedOptions().timeZone].join(' · ') : copy.tableTime;
  document.getElementById('trends-table').innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>${escapeHtml(heading)}</th>
          <th class="r">Token</th>
        </tr>
      </thead>
      <tbody>
        ${tableRows}
      </tbody>
    </table>
  `;

  const sourceCopy = (UI_COPY.sections && UI_COPY.sections.trend) || {};
  const sources = context.panels.sources || [];
  const windowTotal = Number(context.totals.total_tokens || 0);
  const visible = sources.slice(0, PANEL_LIMITS.sources);
  const visibleTotal = visible.reduce(
    (sum, row) => sum + Number(row.total_tokens || 0),
    0,
  );
  const rest = windowTotal - visibleTotal;
  const sourceTableRows =
    rest > 0 && sources.length > visible.length
      ? visible.concat({
          source: sourceCopy.otherSources || '其他',
          total_tokens: rest,
        })
      : visible;
  const sourceRows = sourceTableRows
    .map((row) => {
      const total_tokens = Number(row.total_tokens || 0);
      const sharePct = windowTotal
        ? ((total_tokens / windowTotal) * 100).toFixed(1)
        : '0.0';

      return `
        <tr>
          <td>${escapeHtml(row.source || '--')}</td>
          <td class="r" title="${escapeHtml(`${formatNumber(total_tokens)} Token`)}">${escapeHtml(formatTokenAmount(total_tokens))}</td>
          <td class="r">${sharePct}%</td>
        </tr>
      `;
    })
    .join('');

  document.getElementById('trends-sources').innerHTML = `
    <table class="data-table">
      <thead>
        <tr><th>${escapeHtml(UI_COPY.sections.sources.headers.source)}</th><th class="r">Token</th><th class="r">${escapeHtml(UI_COPY.statistics.share)}</th></tr>
      </thead>
      <tbody>
        ${sourceRows}
      </tbody>
    </table>
    ${context.trend.peak ? `<div class="trend-observation">
      <div class="trend-observation-label">${escapeHtml(copy.peakLabel)}</div>
      <div class="trend-observation-body">${escapeHtml(formatDateTime(context.trend.peak.label, timeZone))} · ${escapeHtml(formatNumber(context.trend.peak.total_tokens))} Token · ${escapeHtml(UI_COPY.hero.metrics.sources.footPrimaryLabel)} ${escapeHtml(context.leaders.source?.source || '--')}</div>
    </div>` : ''}
  `;

  logger.info('完成趋势区渲染');
}
