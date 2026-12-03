import { escapeHtml as esc, formatNumber as number, formatDateTime } from '../data/format.js';

const en = {
  total: 'Total usage', input: 'Non-cached input', output: 'Output', read: 'Cache read', write: 'Cache write',
  records: 'Records', sessions: 'Sessions', days: 'Active days', cost: 'Estimated cost', coverage: 'priced',
  reported: 'source-reported', catalog: 'catalog', noPrice: 'No pricing', allPrice: 'Fully priced', partial: 'Partially priced',
  share: 'Cache read share', noInput: 'No input to calculate', diagnostics: 'Token details', reasoning: 'Reasoning (diagnostic)',
  remainder: 'Unclassified', excess: 'Data anomaly · excess components', trend: 'Token trend', sources: 'Sources', models: 'Models',
  latest: 'Latest matching record', separateReasoning: 'Reasoning outside visible output', gaps: 'No records between plotted periods', allTime: 'View all time',
  other: 'Other', undo: 'Clear', empty: 'No usage records in this range.', retry: 'Retry', failed: 'Could not load the trend and rankings.',
  loading: 'Loading trend and rankings…', period: 'Period', tokens: 'Total', hour: 'Hourly', day: 'Daily', month: 'Monthly', year: 'Yearly', years: 'Multi-year',
};
const zh = {
  total: '总用量', input: '非缓存输入', output: '输出', read: '缓存读', write: '缓存写',
  records: '记录', sessions: '会话', days: '活跃日', cost: '估算费用', coverage: '条已定价',
  reported: '来源报告', catalog: '目录估算', noPrice: '无定价依据', allPrice: '全部已定价', partial: '部分已定价',
  share: '缓存读取占比', noInput: '无可计算输入', diagnostics: 'Token 明细', reasoning: '推理（诊断）',
  remainder: '未分类', excess: '数据异常 · 构成超出总量', trend: 'Token 趋势', sources: '来源', models: '模型',
  latest: '最近一条匹配记录', separateReasoning: '可见输出之外的推理', gaps: '断线处的时段没有记录', allTime: '查看所有时间',
  other: '其余', undo: '清除', empty: '当前范围没有用量记录。', retry: '重试', failed: '趋势和排行加载失败。',
  loading: '正在加载趋势和排行…', period: '时段', tokens: '总量', hour: '按小时', day: '按日', month: '按月', year: '按年', years: '按多年',
};
const copy = (locale) => String(locale).startsWith('zh') ? zh : en;

function usd(value) {
  if (value === null) return '—';
  if (value > 0 && value < 0.000001) return '<0.000001';
  return new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 6 }).format(value);
}

export function summaryMarkup(s, locale, timezone) {
  const c = copy(locale);
  const metric = (key, title, value, unit = '') => `<div class="stat-metric" data-stat-metric="${key}"><dt>${title}</dt>
    <dd class="num"><b${key === 'total_tokens' ? ' id="overview-total" class="kpi-value"' : ''}>${esc(value)}</b> <small>${unit}</small></dd></div>`;
  const coverage = s.priced_records === 0 ? c.noPrice : s.priced_records === s.event_count ? c.allPrice : c.partial;
  const counts = `${number(s.priced_records)} / ${number(s.event_count)} ${c.coverage}`;
  const percent = s.cache_read_share === null ? c.noInput : new Intl.NumberFormat(locale, {style:'percent',maximumFractionDigits:2}).format(s.cache_read_share);
  return `<dl class="stat-headline">
    ${metric('total_tokens', c.total, number(s.total_tokens), 'Token')}
    ${metric('event_count', c.records, number(s.event_count))}
    ${metric('session_count', c.sessions, number(s.session_count))}
    ${metric('active_days', c.days, number(s.active_days))}
    <div class="stat-metric" data-stat-metric="cost_usd"><dt>${c.cost}</dt><dd class="num"><b>${esc(usd(s.cost_usd))}</b> <small>USD</small></dd>
      <div class="stat-note">${coverage} · ${counts}</div></div>
    </dl>
    <dl class="stat-channels">
      ${metric('input_tokens', c.input, number(s.input_tokens), 'Token')}
      ${metric('output_tokens', c.output, number(s.output_tokens), 'Token')}
      ${metric('cache_read_tokens', c.read, number(s.cache_read_tokens), 'Token')}
      ${metric('cache_creation_tokens', c.write, number(s.cache_creation_tokens), 'Token')}
      ${metric('cache_read_share', c.share, percent)}
    </dl>
    <details class="stat-details"><summary>${c.diagnostics}${s.excess_tokens ? ' · '+c.excess+' '+number(s.excess_tokens)+' Token' : ''}</summary>
      <dl class="stat-channels">
        ${metric('reasoning_output_tokens', c.reasoning, number(s.reasoning_output_tokens), 'Token')}
        ${s.separate_reasoning_tokens ? metric('separate_reasoning_tokens', c.separateReasoning, number(s.separate_reasoning_tokens), 'Token') : ''}
        ${metric('unclassified_tokens', c.remainder, number(s.unclassified_tokens), 'Token')}
        ${metric('excess_tokens', c.excess, number(s.excess_tokens), 'Token')}
      </dl><p>${c.reported} ${number(s.source_reported_records)} · ${c.catalog} ${number(s.priced_records-s.source_reported_records)}</p>
    </details>${s.latest_matching_event_at ? `<p class="stat-note">${c.latest} · ${esc(formatDateTime(s.latest_matching_event_at, timezone))}</p>` : ''}`;
}

export function periodReadout(p, locale) {
  const c = copy(locale);
  return `${p.label} · ${c.tokens} ${number(p.total_tokens)} · ${c.input} ${number(p.input_tokens)} · ${c.output} ${number(p.output_tokens)} Token`;
}

function trendMarkup(periods, c, locale, index) {
  const highest = Math.max(1, ...periods.flatMap(p => [p.total_tokens, p.input_tokens, p.output_tokens]));
  const first = Date.parse(periods[0].start_at);
  const span = Date.parse(periods.at(-1).start_at) - first;
  const x = p => span > 0 ? 3 + 294 * (Date.parse(p.start_at) - first) / span : 150;
  const runs = [];
  for (const p of periods) {
    const last = runs.at(-1);
    if (last && last.at(-1).end_at === p.start_at) last.push(p);
    else runs.push([p]);
  }
  const y = value => 72 - (68 * value / highest);
  const series = [['total_tokens','total'], ['input_tokens','input'], ['output_tokens','output']];
  const lines = series.flatMap(([key, kind]) => runs.map(run => run.length === 1
    ? `<circle class="stat-line ${kind}" cx="${x(run[0]).toFixed(2)}" cy="${y(run[0][key]).toFixed(2)}" r="2"/>`
    : `<polyline class="stat-line ${kind}" points="${run.map(p => `${x(p).toFixed(2)},${y(p[key]).toFixed(2)}`).join(' ')}"/>`)).join('');
  const label = p => p.unit === 'hour' ? p.label.slice(11,16)+' '+p.label.slice(19) : p.label;
  return `<section class="stat-trend" data-stat-trend>
    <h2>${c.trend} <small>${c[periods[0].unit] || ''} · Token</small></h2>
    <div class="stat-legend"><span>━ ${c.tokens}</span><span>┄ ${c.input}</span><span>··· ${c.output}</span></div>
    <div class="stat-axis">${number(highest)}</div>
    <svg class="stat-plot" viewBox="0 0 300 76" preserveAspectRatio="none" aria-hidden="true">
      <path class="stat-gridline" d="M0 4H300 M0 38H300 M0 72H300"/>${lines}</svg>
    <div class="stat-axis">0</div><div class="stat-dates"><span>${esc(label(periods[0]))}</span>${periods.length > 1 ? '<span>'+esc(label(periods.at(-1)))+'</span>' : ''}</div>
    ${periods.length > 1 ? `<input aria-label="${c.period}" data-stat-period type="range" min="0" max="${periods.length-1}" value="${index}" aria-valuetext="${esc(periods[index].label)}">` : ''}
    ${runs.length > 1 ? `<small class="stat-note">${c.gaps}</small>` : ''}
    <output data-stat-readout>${esc(periodReadout(periods[index],locale))}</output></section>`;
}

export function distributionMarkup(data, status, locale, filters = {}, index = 0) {
  const c = copy(locale);
  if (status === 'degraded') return `<p role="status">${c.failed} <button class="btn" type="button" data-stat-retry>${c.retry}</button></p>`;
  if (!data || status === 'loading') return `<p role="status">${c.loading}</p>`;
  if (!data.periods.length) {
    const dated = filters.since || filters.until || (filters.range && filters.range !== 'all');
    return `<p role="status">${c.empty} ${dated ? `<button type="button" class="btn" data-view-all>${c.allTime}</button>` : ''}</p>`;
  }
  const rankings = (dimension, rows, title) => `<div class="stat-rank"><h3>${title} <small>Token</small></h3>${rows.map(row => {
    if (row.name === null) return `<div class="stat-tail"><span>${c.other}</span><b>${number(row.total_tokens)}</b></div>`;
    return `<button type="button" data-stat-filter="${dimension}" data-value="${esc(row.name)}" aria-pressed="${row.name === filters[dimension]}"><span>${esc(row.name)}</span><b>${number(row.total_tokens)}</b></button>`;
  }).join('')}</div>`;
  return `<div class="stat-distribution">${trendMarkup(data.periods,c,locale,Math.min(index,data.periods.length-1))}
    <section class="stat-rankings">${rankings('source',data.sources,c.sources)}${rankings('model',data.models,c.models)}</section></div>`;
}

export function clearMarkup(filters, locale) {
  const c = copy(locale);
  return ['source','model'].filter(key => filters[key]).map(key =>
    `<button type="button" class="btn stat-clear" data-stat-filter="${key}" data-value="">${c.undo} ${key === 'source' ? c.sources : c.models} · ${esc(filters[key])} ×</button>`).join('');
}

// The CSV schema predates the statistics views. Its summary retains the original column names.
export function csvSummary(s) {
  return {total_sessions:s.session_count,total_requests:s.event_count,total_tokens:s.total_tokens,
    total_cost_usd:s.cost_usd ?? 0, active_days:s.active_days,cache_efficiency:s.cache_read_share ?? 0};
}
