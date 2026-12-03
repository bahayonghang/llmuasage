import { escapeHtml, formatNumber } from '../data/format.js';

const text = {
  en: {
    sessions: 'Distinct sessions', tokens: 'Total tokens', cost: 'Estimated cost', read: 'Cache read tokens',
    coverage: 'records priced', reported: 'source-reported', catalog: 'catalog', unpriced: 'No pricing',
    activity: 'Daily activity', dayNote: 'Each active day counts a session once. A session spanning several days counts once for the entire range.',
    daysShown: 'Most recent active days shown', projects: 'Projects', models: 'Models', records: 'Records',
    daySessions: 'Sessions', unknown: 'Unknown', unnamed: 'Unlabeled project', other: 'Other',
    empty: 'No usage records in the selected range.', loading: 'Loading session activity…', error: 'Could not load session activity.',
    retry: 'Retry', snapshot: 'Daily session activity and project/model distributions are available in the local dashboard.',
  },
  zh: {
    sessions: '去重会话', tokens: 'Token 总量', cost: '估算费用', read: '缓存读 Token',
    coverage: '条记录已定价', reported: '来源报告', catalog: '目录估算', unpriced: '无定价依据',
    activity: '每日活动', dayNote: '每日分别去重。跨日会话可出现在多天，整个选区只计一次。',
    daysShown: '显示最近活跃日', projects: '项目', models: '模型', records: '记录数',
    daySessions: '会话数', unknown: '未知', unnamed: '无标签项目', other: '其他',
    empty: '当前范围没有用量记录。', loading: '正在读取会话活动…', error: '无法读取会话活动。',
    retry: '重试', snapshot: '每日会话活动和项目、模型分布可在本地看板查看。',
  },
};
const amounts = new Intl.NumberFormat('en-US', {style:'currency', currency:'USD', maximumFractionDigits:8});
export function sessionCost(row) {
  if (row.priced_records === 0 || (row.priced_records == null && !row.cost_usd)) return '—';
  const amount = amounts.format(row.cost_usd);
  return row.priced_records > 0 && row.priced_records < row.event_count ? `${amount} (${row.priced_records}/${row.event_count})` : amount;
}

export function readableSessionLabel(row) {
  const label = row.session_label?.trim();
  if (!label || label === row.session_id || row.session_id?.endsWith(':' + label)) return '';
  return label;
}

const metrics = {total_tokens: 'tokens', event_count: 'records', session_count: 'daySessions'};

function groupsMarkup(groups, title, w) {
  const rows = groups.map(group => {
    const label = group.other ? w.other : group.name || (group.key ? w.unnamed : w.unknown);
    return `<li><span>${escapeHtml(label)}</span><b>${formatNumber(group.total_tokens)}</b><small>${formatNumber(group.event_count)}</small></li>`;
  }).join('');
  return `<section><h3>${title}</h3><div class="session-group-head"><span></span><b>Token</b><small>${w.records}</small></div><ul>${rows}</ul></section>`;
}

export function renderSessionAnalysis(root, {data, status, locale, timezone, scope, onRetry}) {
  const w = text[locale === 'en' ? 'en' : 'zh'];
  if (!data?.summary || status !== 'ready') {
    const reason = status === 'error' ? w.error : status === 'snapshot' ? w.snapshot : w.loading;
    root.innerHTML = `<p role="status">${reason} ${status === 'error' ? `<button type="button" class="btn" data-session-retry>${w.retry}</button>` : ''}</p>`;
    const retry = root.querySelector('[data-session-retry]');
    if (retry) retry.onclick = onRetry;
    return;
  }

  const s = data.summary;
  const measures = [['sessions',s.session_count], ['tokens',s.total_tokens], ['cost',s.priced_records ? amounts.format(s.cost_usd) : '—'], ['read',s.cache_read_tokens]];
  const headline = `<dl class="record-subtotals">${measures.map(([key,val]) => `<div data-session-kpi="${key}"><dt>${w[key]}</dt><dd>${key === 'cost' ? val : formatNumber(val)}</dd></div>`).join('')}</dl>`;
  const coverage = `${s.priced_records} / ${s.event_count} ${w.coverage} · ${s.source_reported_records} ${w.reported} · ${s.priced_records - s.source_reported_records} ${w.catalog}`;
  const meta = `<p class="record-coverage">${escapeHtml([scope, timezone].filter(Boolean).join(' · '))}</p>`;
  const header = meta + headline + `<p class="record-coverage">${s.priced_records ? '' : w.unpriced + ' · '}${coverage} · USD</p>`;
  if (!data.days.length) { root.innerHTML = header + `<p role="status">${w.empty}</p>`; return; }

  const previousFocus = root.contains(document.activeElement) ? document.activeElement.dataset : {};
  const metric = Object.hasOwn(metrics, root.dataset.metric || '') ? root.dataset.metric : 'total_tokens';
  const max = Math.max(1,...data.days.map(day => day[metric]));
  const latest = data.days.at(-1);
  const choices = Object.entries(metrics).map(([key,label]) => `<button type="button" data-session-metric="${key}" aria-pressed="${key === metric}">${w[label]}</button>`).join('');
  const readout = day => `${day.day} · ${formatNumber(day[metric])} ${w[metrics[metric]]}`;
  const bars = data.days.map((day,idx) => `<button type="button" data-session-day="${idx}" aria-label="${escapeHtml(readout(day))}" title="${escapeHtml(readout(day))}"><i style="height:${100*day[metric]/max}%"></i></button>`).join('');
  root.innerHTML = header + `<section class="session-daily"><div class="record-controls"><h3>${w.activity}</h3><div class="record-choices" role="group" aria-label="${w.activity}">${choices}</div></div>
    <div class="session-bars">${bars}</div><div class="record-axis"><span>${data.days[0].day}</span><span>${latest.day}</span></div>
    <p class="record-readout" data-day-readout aria-live="polite">${readout(latest)}</p>
    <p class="record-coverage">${w.dayNote} ${w.daysShown} · ${data.days.length} / ${s.active_days}</p></section>
    <div class="session-groups">${groupsMarkup(data.projects,w.projects,w)}${groupsMarkup(data.models,w.models,w)}</div>`;

  root.querySelectorAll('[data-session-metric]').forEach(button => {
    button.onclick = () => {
      root.dataset.metric = button.dataset.sessionMetric;
      renderSessionAnalysis(root,{data,status,locale,timezone,scope,onRetry});
    };
  });
  root.querySelectorAll('[data-session-day]').forEach(button => {
    button.onfocus = button.onmouseenter = button.onclick = () => {
      root.querySelector('[data-day-readout]').textContent = readout(data.days[Number(button.dataset.sessionDay)]);
    };
  });
  if (previousFocus.sessionMetric) root.querySelector(`[data-session-metric="${previousFocus.sessionMetric}"]`)?.focus({preventScroll:true});
  if (previousFocus.sessionDay) root.querySelector(`[data-session-day="${previousFocus.sessionDay}"]`)?.focus({preventScroll:true});
}
