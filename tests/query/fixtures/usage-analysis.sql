-- Five records, three sessions, across a UTC day/week/month boundary.
-- The two sources reuse a local ID. The two tail models share a session.
INSERT INTO usage_event (
    event_key, source, session_id, model, event_at, hour_start,
    project_hash, project_label, pricing_status, cost_with_cache_usd,
    cost_without_cache_usd, input_tokens, cache_read_tokens, cache_creation_tokens,
    output_tokens, reasoning_output_tokens, total_tokens, created_at
) VALUES
    ('analysis:a', 'codex', 'shared', 'alpha', '2026-05-31T23:59:59Z', '2026-05-31T23:30:00Z',
     'partial', 'partial', 'source_reported', 0.375, 0.375, 11, 0, 0, 0, 0, 11, '2026-05-31T23:59:59Z'),
    ('analysis:b', 'codex', 'shared', 'beta', '2026-06-01T00:00:00Z', '2026-06-01T00:00:00Z',
     'partial', 'partial', 'unpriced', 0, 0, 13, 0, 0, 0, 0, 13, '2026-06-01T00:00:00Z'),
    ('analysis:c', 'claude', 'shared', 'alpha', '2026-06-01T00:01:00Z', '2026-06-01T00:00:00Z',
     'free', 'free', 'static', 0, 0, 14, 0, 0, 0, 0, 14, '2026-06-01T00:01:00Z'),
    ('analysis:d', 'codex', 'tail', 'beta', '2026-06-01T00:02:00Z', '2026-06-01T00:00:00Z',
     'unknown', 'unknown', 'unpriced', 0, 0, 17, 0, 0, 0, 0, 17, '2026-06-01T00:02:00Z'),
    ('analysis:e', 'codex', 'tail', 'gamma', '2026-06-01T00:03:00Z', '2026-06-01T00:00:00Z',
     'unknown', 'unknown', 'unpriced', 0, 0, 19, 0, 0, 0, 0, 19, '2026-06-01T00:03:00Z');

-- Each source/model/project combination has exactly one record in its bucket.
INSERT INTO usage_bucket_30m (
    source, model, hour_start, project_hash, project_label,
    input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
    reasoning_output_tokens, total_tokens, cost_with_cache_usd, cost_without_cache_usd,
    pricing_status, event_count, updated_at
)
SELECT source, model, hour_start, project_hash, project_label,
       input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
       reasoning_output_tokens, total_tokens, cost_with_cache_usd, cost_without_cache_usd,
       pricing_status, 1, created_at
FROM usage_event WHERE event_key IN (
    'analysis:a', 'analysis:b', 'analysis:c', 'analysis:d', 'analysis:e'
);
