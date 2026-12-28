-- 47 events in 24 canonical sessions. The shared ID spans two hosts and two
-- reporting days. Its last gaps are 30m59s, then exactly 31m.
WITH RECURSIVE seq(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM seq WHERE i<23)
INSERT INTO usage_event(event_key,host_id,source,model,session_id,session_label,
    project_hash,project_label,event_at,hour_start,input_tokens,cache_read_tokens,
    output_tokens,reasoning_output_tokens,total_tokens,created_at,pricing_status,cost_with_cache_usd)
SELECT printf('shared-%02d',i), iif(i%2=0,'local','lab'), 'codex',
    'model-'||printf('%080d',1)||'-end', iif(i=0,'　shared　','shared'),
    'session-'||printf('%080d',1)||'-end','project-a','project-'||printf('%080d',1)||'-end',
    CASE i WHEN 23 THEN '2026-11-02T00:50:59Z' WHEN 22 THEN '2026-11-02T00:19:59Z'
           ELSE '2026-11-01T23:49:00Z' END,
    CASE i WHEN 23 THEN '2026-11-02T00:30:00Z' WHEN 22 THEN '2026-11-02T00:00:00Z'
           ELSE '2026-11-01T23:30:00Z' END,
    1,0,0,0,1,'2026-11-02T01:00:00Z',iif(i>=22,'static','unpriced'),iif(i>=22,0.125,0)
FROM seq;

-- Insert the tied sessions in reverse order. Same label but different source,
-- no native ID, priced zero, and source-reported cost each have an explicit case.
WITH RECURSIVE seq(i) AS (VALUES(22) UNION ALL SELECT i-1 FROM seq WHERE i>0)
INSERT INTO usage_event(event_key,source,model,session_id,session_label,source_path_hash,
    event_at,hour_start,input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
    total_tokens,created_at,pricing_status,cost_with_cache_usd)
SELECT printf('solo-%02d',i), CASE i WHEN 0 THEN 'claude' WHEN 22 THEN 'omp' ELSE 'codex' END,
    'm', CASE i WHEN 0 THEN 'shared' WHEN 22 THEN NULL ELSE printf('s%02d',i) END,
    'Shared', iif(i=22,'archive',NULL), '2026-11-02T00:00:00Z','2026-11-02T00:00:00Z',
    5,0,0,0,5,'2026-11-02T01:00:00Z',
    CASE i WHEN 0 THEN 'snapshot' WHEN 22 THEN 'source_reported' ELSE 'unpriced' END,
    iif(i=22,0.5,0)
FROM seq;

INSERT INTO usage_bucket_30m(host_id,source,model,hour_start,project_hash,project_label,
    input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,
    event_count,updated_at,pricing_status,cost_with_cache_usd)
SELECT host_id,source,model,hour_start,coalesce(project_hash,''),project_label,
    sum(input_tokens),0,0,0,sum(total_tokens),count(*),max(created_at),
    min(pricing_status),sum(cost_with_cache_usd)
FROM usage_event GROUP BY host_id,source,model,hour_start,project_hash,project_label;
