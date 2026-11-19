import { UI_COPY, getShellCopy } from '../copy.js';
import { escapeHtml, formatDateTime } from '../data.js';
import { readSourceBadgeCatalog } from '../data/source-catalog.js';

export { parseSourceBadgeCatalog, supportedSourceIds } from '../data/source-catalog.js';

const STATUS_PANEL_MOBILE_QUERY = '(max-width: 720px)';
let statusPanelMediaQuery = null;

function syncStatusPanelDisclosure() {
  const details = document.querySelector('.status-panel-details');
  if (details && statusPanelMediaQuery) details.open = !statusPanelMediaQuery.matches;
}

function bindStatusPanelMedia() {
  if (statusPanelMediaQuery || !window.matchMedia) return;
  statusPanelMediaQuery = window.matchMedia(STATUS_PANEL_MOBILE_QUERY);
  if (statusPanelMediaQuery.addEventListener) {
    statusPanelMediaQuery.addEventListener('change', syncStatusPanelDisclosure);
  } else {
    statusPanelMediaQuery.addListener(syncStatusPanelDisclosure);
  }
}

export function latestEvent(rows) {
  return (rows || []).reduce((latest, row) => {
    const value = row.last_event_at;
    return Date.parse(value) > (latest ? Date.parse(latest) : -Infinity) ? value : latest;
  }, null);
}

export function evidencedSources(catalog, currentRows, evidence) {
  const current = new Set(currentRows.filter((row) => row.event_count > 0 || (row.event_count == null && row.total_tokens > 0)).map((row) => row.source));
  const known = new Map((evidence || []).map((row) => [row.source, row]));
  const result = [];
  for (const entry of catalog) {
    const row = known.get(entry.id);
    const date = row?.last_event_at || currentRows.find((item) => item.source === entry.id)?.last_event_at;
    const local = ['installed', 'detected'].includes(row?.local_evidence) ? row.local_evidence : null;
    const kinds = [current.has(entry.id) && 'current', date && 'history', local].filter(Boolean);
    if (kinds.length) result.push({ ...entry, kinds, date });
  }
  const order = ['current', 'history', 'installed', 'detected'];
  return result.sort((a, b) => order.indexOf(a.kinds[0]) - order.indexOf(b.kinds[0]));
}

export function renderSourceBadgeList(catalog, timezone) {
  const copy = UI_COPY.hero;
  const items = catalog.map((entry) => {
    const kinds = entry.kinds || [];
    const primary = kinds[0];
    const date = entry.date ? formatDateTime(entry.date, timezone) : '';
    const evidence = [...kinds.map((kind) => copy[kind]), date].filter(Boolean).join(' · ');
    const label = [entry.display_name, evidence].filter(Boolean).join(' · ');
    return `
      <li class="agent-badge" data-source="${escapeHtml(entry.id)}" data-evidence="${escapeHtml(primary)}" aria-label="${escapeHtml(label)}" title="${escapeHtml(label)}">
        <span class="agent-badge-logo-frame" aria-hidden="true">
          <img class="agent-badge-logo" src="${escapeHtml(entry.logo_url)}" alt="" aria-hidden="true" />
        </span>
        <span class="agent-badge-name">${escapeHtml(entry.display_name)}</span>
        ${primary ? `<span class="agent-badge-state">${escapeHtml(copy[primary])}${primary === 'history' && date ? ' · ' + escapeHtml(date.slice(0, 10)) : ''}</span>` : ''}
      </li>`;
  }).join('');
  return `<ul class="agent-badge-list" role="list">${items}</ul>`;
}

function timeLabel(value, fallback, timezone) {
  if (!value) return escapeHtml(fallback);
  return `<time datetime="${escapeHtml(value)}">${escapeHtml(formatDateTime(value, timezone))}</time>`;
}

export function renderHero(context, state = {}) {
  const copy = UI_COPY.hero;
  const timezone = state.filters?.timezone;
  const publicView = context.access?.mode === 'public_read_only';
  const readonly = publicView || state.mode === 'snapshot';
  const missing = publicView ? copy.unavailable : copy.snapshotMissing;
  const evidence = publicView ? null : context.sourceSummary;
  const sources = evidencedSources(readSourceBadgeCatalog(), context.panels.sources, evidence);
  document.getElementById('hero-meta').innerHTML = `<div class="hero-meta-item hero-meta-sources">
    <div class="hero-source-heading"><span class="hero-source-label">${escapeHtml(copy.knownSources)}</span></div>
    ${sources.length ? renderSourceBadgeList(sources, timezone) : `<span>${escapeHtml(readonly ? missing : copy.noSources)}</span>`}
  </div>`;

  const center = context.syncCommandCenter;
  const job = state.activeJobSnapshot || center?.current_job;
  const latest = job || center?.last_run;
  const busy = center?.safety?.worker_lock === 'busy' && !job;
  const exceptional = busy || ['running', 'cancelling'].includes(latest?.status) ? 'running'
    : ['failed', 'error'].includes(latest?.status) ? 'failed'
    : latest?.status === 'cancelled' ? 'cancelled' : null;
  const when = exceptional === 'running' ? job?.started_at : latest?.finished_at || latest?.started_at;
  const lastSync = context.overview.last_sync_at;
  const lastUsage = latestEvent(evidence || context.panels.sources);
  const syncText = timeLabel(lastSync, readonly ? missing : copy.noSync, timezone);
  const usageText = timeLabel(lastUsage, readonly ? missing : copy.noUsage, timezone);
  const panel = document.getElementById('status-panel');
  bindStatusPanelMedia();
  // Retain the actual disclosure and its focus as polling and locale changes arrive.
  let details = panel.querySelector('.status-panel-details');
  if (!details) {
    panel.innerHTML = `<details class="status-panel-details"${statusPanelMediaQuery?.matches ? '' : ' open'}>
      <summary class="status-panel-summary"></summary><div class="status-panel-body"></div></details>`;
    details = panel.querySelector('.status-panel-details');
  }
  if (details) {
    details.querySelector('summary').textContent = exceptional ? `${copy.activityTitle} · ${copy[exceptional]}` : copy.activityTitle;
    details.querySelector('.status-panel-body').innerHTML = `
      <dl class="status-times">
        <div><dt>${escapeHtml(copy.rows.last_sync_at)}</dt><dd>${syncText}</dd></div>
        <div><dt>${escapeHtml(copy.latestUsage)}</dt><dd>${usageText}</dd></div>
      </dl>
      ${exceptional && !publicView ? `<div class="sync-exception"><span>${escapeHtml(copy[exceptional])} ${timeLabel(when, '', timezone)}</span>
        ${readonly ? '' : `<a href="#sync-command-center">${escapeHtml(copy.syncDetails)}</a>`}</div>` : ''}`;
  }
  const endpointHost = document.getElementById('endpoint-host');
  if (endpointHost) endpointHost.textContent = window.location.host || getShellCopy('shell.endpoint.localFile');
  const endpointSync = document.getElementById('endpoint-sync');
  if (endpointSync) endpointSync.textContent = lastSync ? formatDateTime(lastSync, timezone) : (readonly ? missing : copy.noSync);
  if (publicView) {
    for (const selector of ['.endpoint-label', '.tag.local [data-i18n]', '.crumbs strong']) {
      const label = document.querySelector(selector);
      if (label) label.textContent = copy.readonly;
    }
    const title = document.querySelector('.hero-title');
    if (title) title.textContent = copy.publicTitle;
    const description = document.querySelector('.hero-desc');
    if (description) description.hidden = true;
  }
}
