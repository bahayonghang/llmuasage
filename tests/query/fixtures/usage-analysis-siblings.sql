-- A single 15-token event shared among 22 distinct calls to one tool.
UPDATE usage_event SET input_tokens=15,total_tokens=15 WHERE event_key='analysis:a';
UPDATE usage_bucket_30m SET input_tokens=15,total_tokens=15 WHERE model='alpha' AND source='codex';
UPDATE usage_tool_call SET tool_name='Read',tool_kind='read' WHERE event_key='analysis:a';
WITH RECURSIVE extra(n) AS (SELECT 3 UNION ALL SELECT n+1 FROM extra WHERE n<22)
INSERT INTO usage_tool_call (
    tool_call_key, turn_key, event_key, source, session_id, source_path_hash, project_hash,
    model, occurred_at, tool_name, tool_kind, input_fingerprint, safe_preview, created_at
)
SELECT 'analysis:read-' || n,turn_key,event_key,source,session_id,source_path_hash,project_hash,
       model,occurred_at,tool_name,tool_kind,input_fingerprint,safe_preview,created_at
FROM usage_tool_call CROSS JOIN extra
WHERE tool_call_key='analysis:Read';
