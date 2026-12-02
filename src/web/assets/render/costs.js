import { UI_COPY } from '../copy.js';
import { escapeHtml, formatNumber, formatUsd, formatTokenAmount, ratio, statusTone } from '../data.js';
import { buildCostStats } from '../data/derive.js';

const logger = window.console;

/*
 * ========================================================================
 * 步骤1：渲染成本估算区
 * ========================================================================
 * 目标：
 * 1) 填充成本条形图（前 5 个）
 * 2) 填充成本表格
 * 3) 填充 4 个成本统计卡
 * 4) 填充失败记录
 */
export function renderCosts(context, state = {}) {
  logger.info('开始渲染成本估算区');

  const { panels, health } = context;
  const copy = UI_COPY.sections.costs;
  const costRows = panels.costs || [];
  const expanded = Boolean(state?.expanded?.costs);
  const visibleCostRows = expanded ? costRows : costRows.slice(0, 5);
  const max = Number(costRows[0]?.estimated_cost_usd || 1);

  // 1.1 填充成本条形图
  const barHtml = visibleCostRows.length
    ? visibleCostRows
        .map((row) => {
          const cost = Number(row.estimated_cost_usd || 0);
          const widthPct = ratio(cost, max);
          const label = `${row.source || '--'} · ${row.model || '--'}`;
          const value = formatUsd(cost);

          return `
            <div class="bar-row">
              <div class="name">${escapeHtml(label)}</div>
              <div class="bar-track"><div class="bar-fill" style="width: ${widthPct}%"></div></div>
              <div class="num">${escapeHtml(value)}</div>
            </div>
          `;
        })
        .join('')
    : `<div class="empty-state compact">${escapeHtml(copy.emptyChart)}</div>`;

  document.getElementById('costs-bars').innerHTML = barHtml;

  // 1.2 填充成本表格
  const tableHtml = visibleCostRows
    .map((row) => {
      const total_tokens = Number(row.total_tokens || 0);
      const cost = Number(row.estimated_cost_usd || 0);

      return `
        <tr>
          <td class="name-cell">${escapeHtml(row.model || '--')}</td>
          <td>${escapeHtml(row.source || '--')}</td>
          <td class="r" title="${escapeHtml(`${formatNumber(total_tokens)} Token`)}">${escapeHtml(formatTokenAmount(total_tokens))}</td>
          <td class="r">${formatUsd(cost)}</td>
        </tr>
      `;
    })
    .join('');

  document.getElementById('costs-table').innerHTML = visibleCostRows.length
    ? `
      <table class="panel-table">
        <thead>
          <tr>
            <th>${escapeHtml(copy.headers.model)}</th>
            <th>${escapeHtml(copy.headers.source)}</th>
            <th class="r">Token</th>
            <th class="r">${escapeHtml(copy.headers.estimated_cost_usd)} (USD)</th>
          </tr>
        </thead>
        <tbody>
          ${tableHtml}
        </tbody>
      </table>
      <p class="statistics-note">${escapeHtml(UI_COPY.statistics.costBasis)}</p>
    `
    : '';

  // 1.3 填充 4 个成本统计卡
  const stats = buildCostStats(context);

  document.getElementById('costs-stats').innerHTML = stats
    .map(
      (stat) => `
      <div class="cost-stat">
        <div class="cost-stat-label">${escapeHtml(stat.label)}</div>
        <div class="cost-stat-value">${escapeHtml(stat.value)}</div>
        <div class="cost-stat-foot">${escapeHtml(stat.foot)}</div>
      </div>
    `,
    )
    .join('');

  // 1.4 填充失败记录
  const failureRows = health.failures || [];

  if (failureRows.length === 0) {
    document.getElementById('failures-card').innerHTML = `
      <div class="failure-empty">
        <svg class="i" viewBox="0 0 24 24"><polyline points="20 6 9 17 4 12"/></svg>
        <div>${escapeHtml(UI_COPY.sections.health.failuresEmpty)}</div>
      </div>
    `;
  } else {
    const failureHtml = failureRows
      .slice(0, 5)
      .map((row) => {
        const label = row.command || '--';
        const detail = row.error || row.summary || row.started_at || '--';
        const tone = statusTone(row.status);
        const statusLabel = tone === 'good' ? '成功' : row.status || '异常';
        return `
        <div class="failure-card">
          <div class="failure-card-head">
            <div class="failure-card-name">${escapeHtml(label)}</div>
            <div class="failure-card-status">${escapeHtml(statusLabel)}</div>
          </div>
          <div class="failure-card-detail">${escapeHtml(detail)}</div>
        </div>
      `;
      })
      .join('');

    document.getElementById('failures-card').innerHTML = `
      <div class="failure-list">
        ${failureHtml}
      </div>
    `;
  }

  logger.info('完成成本估算区渲染');
}
