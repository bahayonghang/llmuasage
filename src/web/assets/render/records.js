import { escapeHtml } from '../data/format.js';

const WORDS = {
  zh: { tokens: 'Token', records: '记录数', cost: '估算费用', model: '模型', source: '来源', group: '分组', metric: '指标',
    trend: '用量趋势', ranking: '排行', priced: '已定价记录', missing: '未定价', other: '其他', empty: '当前范围没有用量记录。',
    restore: '撤销下钻', loading: '正在读取用量分布…', retry: '重试', snapshot: '此快照不含可下钻的本地记录分布。', scope: '选区小计' },
  en: { tokens: 'Tokens', records: 'Records', cost: 'Estimated cost', model: 'Model', source: 'Source', group: 'Group by', metric: 'Metric',
    trend: 'Usage trend', ranking: 'ranking', priced: 'priced records', missing: 'Unpriced', other: 'Other', empty: 'No usage records in this range.',
    restore: 'Undo drill-down', loading: 'Reading usage distribution…', retry: 'Retry', snapshot: 'This snapshot does not contain a local record distribution.', scope: 'Selection subtotal' },
};

export function applyRecordDrills(base, trail = []) {
  const result = { ...base };
  for (const {filter} of trail) {
    for (const [key, value] of Object.entries(filter)) {
      if (!value) continue;
      if (result[key]) {
        if (key === 'since' && value < result.since || key === 'until' && value > result.until) continue;
        if (key === 'start_at' && Date.parse(value) < Date.parse(result.start_at)) continue;
        if (key === 'end_at' && Date.parse(value) > Date.parse(result.end_at)) continue;
      }
      result[key] = value;
    }
  }
  return result;
}

const number = new Intl.NumberFormat('en-US');
const usd = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 8 });
const columns = { tokens: 'total_tokens', records: 'event_count', cost: 'cost_usd' };
function formatted(value, metric, words) {
  if (value == null) return words.missing;
  return metric === 'cost' ? usd.format(value) : number.format(value);
}

export function recordPeriodLabel(period) {
  // The query has already resolved local time, including fixed offsets and both DST hours.
  if (period.unit === 'hour') return period.label.replace('T', ' ').replace(/:00(?=[+-])/, ' ');
  return period.label || (period.since === period.until ? period.since : period.since + ' – ' + period.until);
}

function choices(name, values, selected, words) {
  const label = name === 'split' ? words.group : words.metric;
  return `<fieldset class="record-choices"><legend>${label}</legend>${values.map(value =>
    `<button type="button" data-${name}="${value}" aria-pressed="${value === selected}">${words[value]}</button>`).join('')}</fieldset>`;
}

export function renderRecordChart(root, options) {
  const {data, metric, split, trail = [], status, error, onChange, onDrill, onUndo, onRetry} = options;
  const locale = options.locale === 'en' ? 'en' : 'zh';
  const words = WORDS[locale];
  const active = root.contains(document.activeElement) ? document.activeElement : null;
  const focusKey = active && ['metric', 'split', 'period', 'rank', 'undo'].find(k => active.hasAttribute('data-' + k));
  const focusValue = focusKey ? active.dataset[focusKey] : null;
  const labels = trail.map(item => escapeHtml(item.label)).join(' › ');
  const undo = trail.length ? `<div class="record-drill"><strong>${labels}</strong> <button type="button" class="btn" data-undo="">${words.restore}</button></div>` : '';
  const controls = choices('metric', ['tokens','records','cost'], metric, words) + choices('split', ['model','source'], split, words);
  let body = '';
  let subtotal = '';
  const rows = data?.periods || [];
  const ranks = (split === 'model' ? data?.models : data?.sources) || [];
  const key = columns[metric];
  const name = row => row.name ?? words.other;
  const periods = rows.map(recordPeriodLabel);
  const series = data?.series || [];
  if (status === 'snapshot' || status === 'loading' || status === 'error' || !rows.length) {
    const message = {snapshot: words.snapshot, loading: words.loading, error}[status] || words.empty;
    body = `<p role="status">${escapeHtml(message)} ${status === 'error' ? `<button type="button" class="btn" data-retry>${words.retry}</button>` : ''}</p>`;
  } else {
    const sum = field => rows.reduce((total, row) => total + (row[field] || 0), 0);
    const priced = sum('priced_records');
    const stats = [['tokens', sum('total_tokens')], ['records', sum('event_count')], ['cost', priced ? sum('cost_usd') : null]];
    const max = Math.max(1e-15, ...rows.map(row => row[key] || 0));
    const start = Date.parse(rows[0].start_at);
    const span = Date.parse(rows.at(-1).end_at) - start;
    const shortest = Math.min(...rows.map(row => Date.parse(row.end_at) - Date.parse(row.start_at)));
    const slots = span > 0 ? Math.ceil(span / shortest) : rows.length;
    // A clipped period can be shorter than one millisecond. Keep the time axis
    // proportional and provide independent touch controls when spacing would dominate it.
    const separateTargets = slots > Math.min(120, Math.max(24, 2 * rows.length));
    const targets = [];
    const bars = rows.map((row, index) => {
      const position = span > 0 ? (Date.parse(row.start_at) - start) / span : index / rows.length;
      const width = span > 0 ? (Date.parse(row.end_at) - Date.parse(row.start_at)) / span : 1 / rows.length;
      const parts = series.filter(point => point.period === index);
      const amount = formatted(row[key], metric, words);
      const description = [periods[index], words[metric] + ' ' + amount, ...parts.map(point => name(ranks[point.rank]) + ' ' + formatted(point[key], metric, words))].join(' · ');
      const segments = parts.map(point => `<i class="record-s${point.rank}" style="flex-grow:${Math.max(0,point[key] || 0)}"></i>`).join('');
      const placement = `class="record-bar" style="left:min(${100*position}%, calc(100% - 1px));width:${100*width}%"`;
      const action = `type="button" data-period="${index}" aria-label="${escapeHtml(description)}" title="${escapeHtml(description)}"`;
      const column = `<span style="height:${Math.max(1,100*(row[key] || 0)/max)}%">${segments}</span>`;
      if (separateTargets) {
        targets.push(`<button ${action}>${escapeHtml(periods[index])}</button>`);
        return `<div ${placement} aria-hidden="true">${column}</div>`;
      }
      return `<button ${placement} ${action}>${column}</button>`;
    }).join('');
    const ranking = ranks.map((row,index) => {
      const label = `<i class="record-key record-s${index}"></i><span>${escapeHtml(name(row))}</span><b>${formatted(row[key], metric, words)}</b>`;
      return `<li>${row.name == null ? `<div>${label}</div>` : `<button type="button" data-rank="${index}">${label}</button>`}</li>`;
    }).join('');
    subtotal = `<dl class="record-subtotals" aria-label="${words.scope}">${stats.map(([field,value]) => `<div><dt>${words[field]}</dt><dd>${formatted(value,field,words)}</dd></div>`).join('')}</dl>
      <p class="record-coverage">${priced} / ${sum('event_count')} ${words.priced} · USD · ${escapeHtml(options.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone)}</p>`;
    body = `<div class="record-compare"><section><h3>${words.trend} · ${words[metric]}</h3>
      <div class="record-timeline"><div class="record-timeline-inner" style="--record-slots:${separateTargets ? 1 : slots}">
      <div class="record-plot" role="group" aria-label="${words.trend}">${bars}</div><div class="record-axis"><span>${escapeHtml(periods[0])}</span><span>${escapeHtml(periods.at(-1))}</span></div></div></div>
      ${separateTargets ? `<div class="record-periods record-choices" role="group" aria-label="${words.trend}">${targets.join('')}</div>` : ''}
      <p class="record-readout" aria-live="polite"></p></section><section><h3>${words[split]} · ${words.ranking}</h3><ul class="record-ranks">${ranking}</ul></section></div>`;
  }
  root.innerHTML = `${undo}${subtotal}<div class="record-controls">${controls}</div>${body}`;
  root.querySelectorAll('[data-metric], [data-split]').forEach(el => el.onclick = () => {
    const name = el.dataset.metric ? 'metric' : 'split';
    if (el.dataset[name] !== options[name]) onChange(name, el.dataset[name]);
  });
  root.querySelectorAll('[data-period]').forEach(el => {
    const idx = Number(el.dataset.period);
    const row = rows[idx];
    const inspect = () => { root.querySelector('.record-readout').textContent = el.getAttribute('aria-label'); };
    el.onfocus = el.onmouseenter = inspect;
    el.onclick = () => onDrill({ filter: { since: row.since, until: row.until, start_at: row.start_at, end_at: row.end_at }, label: periods[idx] });
  });
  root.querySelectorAll('[data-rank]').forEach(el => el.onclick = () => {
    const label = ranks[Number(el.dataset.rank)].name;
    onDrill({ filter: { [split]: label }, label: words[split] + ' · ' + label });
  });
  const undoButton = root.querySelector('[data-undo]');
  if (undoButton) undoButton.onclick = onUndo;
  const retry = root.querySelector('[data-retry]');
  if (retry) retry.onclick = onRetry;
  if (focusKey) root.querySelector(`[data-${focusKey}="${CSS.escape(focusValue)}"]`)?.focus({preventScroll: true});
}
