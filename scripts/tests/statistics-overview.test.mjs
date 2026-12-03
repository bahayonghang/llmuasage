import assert from 'node:assert/strict';
import test from 'node:test';
import { distributionMarkup, summaryMarkup } from '../../src/web/assets/render/statistics.js';

test('keeps free coverage, unavailable input and event-level surplus visible', () => {
  const summary = { total_tokens:2, input_tokens:0, cache_creation_tokens:0, cache_read_tokens:0,
    output_tokens:0, reasoning_output_tokens:0, unclassified_tokens:2, excess_tokens:1,
    event_count:2, session_count:1, active_days:1, priced_records:1, source_reported_records:0,
    cost_usd:0, cache_read_share:null };
  const html = summaryMarkup(summary,'en');
  for (const value of ['0.00','USD','Partially priced','1 / 2','No input to calculate','Unclassified','Data anomaly']) {
    assert.ok(html.includes(value), value);
  }
  assert.match(distributionMarkup(null,'degraded','en'),/data-stat-retry/);
  assert.match(distributionMarkup({periods:[]},'ready','en'),/No usage records/);
});

test('positions a sparse month by elapsed time and marks gaps between recorded periods', () => {
  const periods = [1,2,30].map(day => ({label: `2026-06-${String(day).padStart(2,'0')}`, unit:'day',
    start_at:new Date(Date.UTC(2026,5,day)).toISOString(), end_at:new Date(Date.UTC(2026,5,day+1)).toISOString(),
    total_tokens:10,input_tokens:8,output_tokens:2}));
  const html = distributionMarkup({periods,models:[],sources:[]},'ready','en');
  assert.match(html,/13\.14,/);
  assert.match(html,/No records between plotted periods/);
});

test('offers all-time recovery only for a time-limited empty selection', () => {
  const empty = {periods:[]};
  assert.match(distributionMarkup(empty,'ready','en',{range:'7d',source:'codex'}),/data-view-all/);
  assert.doesNotMatch(distributionMarkup(empty,'ready','en',{range:'all',source:'codex'}),/data-view-all/);
});