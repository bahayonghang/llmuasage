-- Only Codex supplies normalized evidence. Two tools share the paid event.
INSERT INTO usage_turn (
    turn_key, source, session_id, source_path_hash, project_hash, primary_model, started_at,
    category, has_edits, retries, one_shot, call_count, input_tokens, cache_read_tokens,
    cache_creation_tokens, output_tokens, reasoning_output_tokens, total_tokens, created_at
)
SELECT 'turn:' || event_key, source, session_id, 'fixture', project_hash, model, event_at,
       'coding', 1, 0, 1, 1, input_tokens, cache_read_tokens, cache_creation_tokens,
       output_tokens, reasoning_output_tokens, total_tokens, created_at
FROM usage_event WHERE event_key IN ('analysis:a', 'analysis:b', 'analysis:d', 'analysis:e');

INSERT INTO usage_tool_call (
    tool_call_key, turn_key, event_key, source, session_id, source_path_hash, project_hash,
    model, occurred_at, tool_name, tool_kind, input_fingerprint, safe_preview, created_at
)
SELECT 'analysis:' || name, 'turn:' || event_key, event_key, source, session_id, 'fixture',
       project_hash, model, event_at, name, lower(name), name, name, created_at
FROM usage_event CROSS JOIN (SELECT 'Read' AS name UNION ALL SELECT 'Edit')
WHERE event_key = 'analysis:a';
