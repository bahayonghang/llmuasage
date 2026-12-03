import test from 'node:test';
import assert from 'node:assert/strict';
import { applyRecordDrills } from '../../src/web/assets/render/records.js';

test('successive drill choices intersect the original dimensions and retain the exact repeated-hour instants', () => {
  const base = { since: '2026-10-28', until: '2026-11-01', range: 'rolling24h', as_of: '2026-11-01T06:27:11.125Z', timezone: 'America/New_York', host_id: 'remote' };
  const period = { since: '2026-11-01', until: '2026-11-02', start_at: '2026-11-01T06:00:00Z', end_at: '2026-11-01T07:00:00Z' };
  assert.deepEqual(applyRecordDrills(base, [{ filter: period }, {filter: {model: 'm'}}]), {
    ...base, since: '2026-11-01', until: '2026-11-01', model: 'm', start_at: period.start_at, end_at: period.end_at,
  });
  assert.deepEqual(applyRecordDrills(base, []), base);
});
