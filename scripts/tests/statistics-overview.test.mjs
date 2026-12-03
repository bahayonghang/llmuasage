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
