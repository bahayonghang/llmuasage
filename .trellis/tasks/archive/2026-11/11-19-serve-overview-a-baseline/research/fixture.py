"""Seed an already bootstrapped, empty disposable database and verify fixed-date API truth."""
import argparse
import json
import sqlite3
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

# (source, model, timestamp, tokens, host). The sample is entirely synthetic.
EVENTS = [
    ('codex','zero','2026-11-19T16:00:00Z',0,'local'),
    ('claude','older','2026-10-12T11:30:00Z',10,'local'),
    ('pi','remote','2026-10-12T11:31:00Z',4,'fixture-remote'),
    ('codex','spring','2026-03-08T04:59:59.999Z',1,'local'),
    ('codex','spring','2026-03-08T05:00:00Z',2,'local'),
    ('codex','spring','2026-03-08T05:00:00.329Z',4,'local'),
    ('codex','spring','2026-03-08T05:00:00+00:00',8,'local'),
    ('codex','spring','2026-03-08T05:00:00.000+00:00',16,'local'),
    ('codex','spring','2026-03-09T03:59:59.999Z',32,'local'),
    ('codex','spring','2026-03-09T04:00:00Z',64,'local'),
    ('codex','spring','2026-03-09T04:00:00.329Z',128,'local'),
    ('codex','fall','2026-11-01T04:00:00.329Z',1,'local'),
    ('codex','fall','2026-11-01T05:30:00Z',2,'local'),
    ('codex','fall','2026-11-01T06:30:00Z',4,'local'),
    ('codex','fall','2026-11-02T04:59:59.999Z',8,'local'),
    ('codex','fall','2026-11-02T05:00:00.329Z',16,'local'),
    ('codex','single329','2026-11-12T05:00:00.329Z',1,'local'),
]


def seed(db):
    if not db.is_file():
        raise ValueError('Start serve once to bootstrap the disposable, empty fixture first')
    with sqlite3.connect(db) as c:
        if c.execute('SELECT count(*) FROM usage_event').fetchone()[0]:
            raise ValueError('Fixture must be empty')
        c.execute("INSERT INTO host(host_id,label,transport,added_at) VALUES('fixture-remote','Fixture','ssh','2026-10-01T00:00:00Z')")
        for i,(source,model,stamp,tokens,host) in enumerate(EVENTS):
            instant = datetime.fromisoformat(stamp.replace('Z','+00:00')).astimezone(timezone.utc)
            bucket = instant.replace(minute=instant.minute//30*30, second=0,microsecond=0).strftime('%Y-%m-%dT%H:%M:%SZ')
            c.execute("""INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
                cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at,session_id,host_id)
                VALUES(?,?,?,?,?,?,0,0,0,?,?,?,?)""",
                (f'fixture-{i}',source,model,stamp,bucket,tokens,tokens,stamp,f'fixture-{model}',host))
            c.execute("""INSERT INTO usage_bucket_30m(host_id,source,model,hour_start,input_tokens,
                cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,updated_at,event_count)
                VALUES(?,?,?,?,?,0,0,0,?,?,1)
                ON CONFLICT DO UPDATE SET event_count=event_count+1,total_tokens=total_tokens+excluded.total_tokens,
                input_tokens=input_tokens+excluded.input_tokens""",(host,source,model,bucket,tokens,tokens,stamp))


def check(base):
    from zoneinfo import ZoneInfo
    cases = [('spring','2026-03-08','2026-03-08'),('fall','2026-11-01','2026-11-01'),
             ('single329','2026-11-12','2026-11-12'),('single329','2026-11-11','2026-11-11'),
             ('spring','2026-03-07','2026-03-09'),('single329',None,'2026-11-11'),
             ('single329','2026-11-12',None),('zero','2026-11-19','2026-11-19')]
    rows = []
    for model,since,until in cases:
        params = {'model':model,'timezone':'America/New_York','compact':'true'}
        if since: params['since'] = since
        if until: params['until'] = until
        with urlopen(base + '/api/home_overview?' + urlencode(params)) as response:
            data = json.load(response)['summary']
        truth = []
        for _,m,stamp,tokens,_ in EVENTS:
            local = datetime.fromisoformat(stamp.replace('Z','+00:00')).astimezone(ZoneInfo('America/New_York')).date().isoformat()
            if m == model and (not since or local >= since) and (not until or local <= until):
                truth.append(tokens)
        rows.append({'model':model,'since':since,'until':until,'actual':[data['total_requests'],data['total_tokens']],
                     'expected':[len(truth),sum(truth)]})
    return rows


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--seed',type=Path)
    parser.add_argument('--check')
    parser.add_argument('--output',type=Path)
    args = parser.parse_args()
    if args.seed: seed(args.seed)
    if args.check:
        rows = check(args.check)
        result = json.dumps(rows, indent=2)
        print(result)
        if args.output: args.output.write_text(result+'\n',encoding='utf-8')
