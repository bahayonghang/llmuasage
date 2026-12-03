import { escapeHtml, formatDateTime, formatNumber } from '../data/format.js';
import { readableSessionLabel, sessionCost } from './session-analysis.js';

const words = {
  en: { title:'Recent activity', name:'Session', time:'Last activity', records:'Records', cost:'Estimated cost',
    previous:'Previous', next:'Next', end:'End of list', page:'Page', empty:'No sessions in this selection.',
    loading:'Loading sessions…', error:'Could not load this page.', retry:'Retry', reload:'Reload first page',
    changed:'Usage data changed. Reload to browse the updated sessions.', local:'The full session list is available in the live local dashboard.' },
  zh: { title:'最近活动', name:'会话', time:'最后活动', records:'记录数', cost:'估算费用',
    previous:'上一页', next:'下一页', end:'已到末页', page:'页码', empty:'当前筛选范围没有会话。',
    loading:'正在加载会话…', error:'无法加载此页。', retry:'重试', reload:'重新加载首页',
    changed:'用量数据已变化。重新加载后可浏览更新的会话。', local:'完整会话列表可在本机实时看板查看。' },
};

// Keep only the displayed rows and the boundaries of visited pages.
export class RecentSessions {
  pages = [null];
  index = 0;
  rows = [];
  status = 'loading';
  version = 0;
  key = null;
  next = null;
  focus = null;

  reset(key) {
    this.key = key;
    this.pending = null;
    this.focusControl = null;
    this.pages = [null];
    this.index = 0;
    this.rows = [];
    this.next = null;
    this.focus = null;
    this.status = 'loading';
  }

  // A refresh revalidates the current boundary, including when returning from records.
  activate(key, read, paint) {
    if (key !== this.key) this.reset(key);
    this.read = read;
    this.paint = paint;
    if (this.status === 'stale') { this.paint(); return; }
    if (this.pending) return this.load(...this.pending);
    return this.load(this.index, this.pages[this.index]);
  }

  async load(index, cursor, moveFocus = false) {
    const version = ++this.version;
    this.pending = [index, cursor, moveFocus];
    this.status = 'loading';
    this.paint();
    try {
      const page = await this.read(cursor);
      if (version !== this.version) return;
      this.pages.length = index + 1;
      this.pages[index] = page.first_cursor ?? cursor;
      this.index = index;
      this.rows = page.rows;
      this.next = page.next_cursor;
      this.status = 'ready';
      if (moveFocus) this.focus = this.rows[0]?.session_id;
    } catch (error) {
      if (version !== this.version) return;
      this.status = error?.status === 409 || error?.code === 'stale_cursor' ? 'stale' : 'error';
      this.retry = () => this.load(index, cursor, moveFocus);
      if (moveFocus || this.focus) this.focus = 'status';
    }
    this.pending = null;
    this.paint();
  }

  position() {
    return { pages: [...this.pages], index: this.index };
  }

  restore(key, position, id) {
    this.reset(key);
    this.pages = position.pages;
    this.index = position.index;
    this.focus = id;
  }
}

export function renderRecentSessions(root, list, { locale, timezone, snapshot, onOpen }) {
  const w = words[locale === 'en' ? 'en' : 'zh'];
  const headline = '<h3>' + w.title + '</h3>';
  if (snapshot) {
    root.innerHTML = headline + '<p>' + w.local + '</p>';
    return;
  }
  const active = root.ownerDocument.activeElement;
  if (root.contains(active)) {
    list.focusControl = ['prev', 'next', 'retry'].find(name => active.hasAttribute('data-recent-' + name));
  }
  const activeId = active?.dataset.recentId;
  if (activeId && !list.focus) list.focus = activeId;
  const status = list.status;
  if (status === 'error' || status === 'stale') {
    root.innerHTML = headline + '<p role="status">' + (status === 'stale' ? w.changed : w.error) +
      '</p><button class="btn" type="button" data-recent-retry>' + (status === 'stale' ? w.reload : w.retry) + '</button>';
    const retry = root.querySelector('[data-recent-retry]');
    retry.onclick = status === 'stale' ? () => list.load(0, null, true) : list.retry;
    if (list.focus || list.focusControl) { retry.focus(); list.focus = null; list.focusControl = null; }
    return;
  }
  if (!list.rows.length) {
    root.innerHTML = headline + '<p role="status">' + (status === 'loading' ? w.loading : w.empty) + '</p>';
    return;
  }
  const disabled = status === 'loading';
  const labels = list.rows.map((row, i) => readableSessionLabel(row) || [row.project_label || row.source, w.name, list.index * 20 + i + 1].filter(Boolean).join(' '));
  const rows = list.rows.map((row,i) => {
    const context = [row.source, row.project_label].filter(Boolean).join(' · ');
    return '<tr><td><button class="recent-name" type="button" data-recent-id="' + escapeHtml(row.session_id) + '"' + (disabled ? ' disabled' : '') + '>' +
      escapeHtml(labels[i]) + '</button><small>' + escapeHtml(context) + '</small></td><td><time datetime="' + escapeHtml(row.last_event_at) + '">' +
      escapeHtml(formatDateTime(row.last_event_at, timezone)) + '</time></td><td>' + formatNumber(row.event_count) + '</td><td>' + formatNumber(row.total_tokens) +
      '</td><td>' + escapeHtml(sessionCost(row)) + '</td></tr>';
  }).join('');
  root.innerHTML = headline + '<div class="recent-scroll" tabindex="0" role="region" aria-label="' + w.title + '"><table><thead><tr>' +
    [w.name,w.time,w.records,'Token',w.cost].map(name => '<th scope="col">' + name + '</th>').join('') +
    '</tr></thead><tbody>' + rows + '</tbody></table></div><div class="recent-controls"><button type="button" class="btn" data-recent-prev ' +
    (disabled || list.index === 0 ? 'disabled' : '') + '>' + w.previous + '</button><span role="status">' +
    (disabled ? w.loading : w.page + ' ' + (list.index + 1) + (!list.next ? ' · ' + w.end : '')) +
    '</span><button type="button" class="btn" data-recent-next ' + (disabled || !list.next ? 'disabled' : '') + '>' + w.next + '</button></div>';
  root.querySelector('[data-recent-prev]').onclick = () => list.load(list.index - 1, list.pages[list.index - 1], true);
  root.querySelector('[data-recent-next]').onclick = () => list.load(list.index + 1, list.next, true);
  root.querySelectorAll('[data-recent-id]').forEach((button,i) => {
    button.onclick = () => onOpen(list.rows[i].session_id, labels[i]);
    if (!disabled && list.focus === list.rows[i].session_id) {
      button.focus(); list.focus = null; list.focusControl = null;
    }
  });
  if (!disabled && list.focusControl) {
    const control = root.querySelector('[data-recent-' + list.focusControl + ']:not(:disabled)');
    control?.focus();
    list.focusControl = null;
  }
}
