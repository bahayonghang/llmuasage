"""Loopback-only public release probes. The driver owns the server and its home."""
import json
import math
import runpy
import socket
import subprocess
from contextlib import closing, contextmanager
from http.client import HTTPConnection
from pathlib import Path
from time import perf_counter, sleep
from urllib.parse import urlencode

import psutil
from workload import CLOCK, FILES, FIXTURES, MODEL, ROWS, expected, require

BASE = {'range': 'all', 'timezone': 'UTC', 'as_of': CLOCK}
WINDOWS = {'today': 'day', 'rolling24h': 'day', '1d': 'day', '7d': 'week', '30d': 'month', 'all': 'all'}


def elapsed(start):
    return (perf_counter() - start) * 1000


def edge_cases():
    fixture = runpy.run_path(str(FIXTURES / 'spec-69-accounting.py'))
    rows = fixture['make_events']()
    fall = {'timezone': 'America/New_York', 'range': 'today', 'as_of': '2026-11-01T17:00:00Z'}
    rolling = dict(fall, range='rolling24h', as_of='2026-11-02T01:07:13-05:00')
    cases = {
        'all': (BASE, rows),
        'fall': (fall, [(s, e) for s, e in rows if '2026-11-01T04:00:00Z' <= e['event_at'] < '2026-11-02T05:00:00Z']),
        'rolling': (rolling, [(s, e) for s, e in rows if '2026-11-01T06:07:13Z' <= e['event_at'] < '2026-11-02T06:07:13Z']),
        'bounds': (dict(rolling, model='bounds'), [(s, e) for s, e in rows if e['event_key'] in ('codex:boundary:1', 'codex:boundary:2')]),
        'priced-zero': (dict(BASE, model='sonnet'), [(s, e) for s, e in rows if e['model'] == 'sonnet']),
        'unknown': (dict(BASE, model='ties'), [(s, e) for s, e in rows if e['model'] == 'ties']),
    }
    result = {}
    for name, (params, events) in cases.items():
        want = fixture['expected'](events)
        totals = {'total_tokens': want['tokens'], 'event_count': want['events'], 'session_count': want['sessions'],
                  'priced_records': want['priced'], 'cost_usd': want['cost'] if want['priced'] else None}
        keys = [e['event_key'] for _, e in sorted(events, key=lambda x: (x[1]['event_at'], x[1]['event_key']), reverse=True)]
        result[name] = params, totals, keys
    return result


def sessions(scale):
    # Independent of product SQL: every hour has 16 consecutive minute
    # observations, and the four-day seed repeats fifteen times.
    ordered = []
    for hour in reversed(range(1440)):
        day, h = divmod(hour, 24)
        i = hour % 96
        source = ('codex', 'claude', 'opencode')[h % 3]
        tokens = 16 * (15 + sum(i % k for k in (7, 3, 4, 5, 2)))
        for copy in range(scale):
            key = f'{source}:range-{day}-{h}' + (f'-{copy}' if copy else '')
            ordered.append({'session_id': key, 'event_count': 16, 'priced_records': 0, 'cost_usd': 0, 'total_tokens': tokens})
    top = sorted(ordered, key=lambda s: s['session_id'])[:10]
    return ordered[:40], [dict(s, active_minutes=15) for s in top]


def match(actual, want):
    fields = {k: actual[k] for k in want}
    require(fields == want, (fields, want))
    return fields


@contextmanager
def server(exe, work, env):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    with subprocess.Popen([exe, 'serve', '--no-open', '--port', str(port)], cwd=work, env=env,
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          creationflags=subprocess.CREATE_NO_WINDOW) as proc:
        try:
            process = psutil.Process(proc.pid)
            start = perf_counter()
            while not any(c.status == psutil.CONN_LISTEN and c.laddr == ('127.0.0.1', port)
                          for c in process.net_connections(kind='tcp4')):
                require(proc.poll() is None and elapsed(start) < 15000, 'owned loopback server failed to start')
                sleep(.05)
            with closing(HTTPConnection('127.0.0.1', port, timeout=20)) as conn:
                yield process, conn
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=5)


def request(conn, path, params=None, *, body=None, row=None, key=None):
    target = '/api/' + path + (('?' + urlencode(params)) if params else '')
    headers = {'Cache-Control': 'no-store', 'Accept-Encoding': 'identity', 'Content-Type': 'application/json'}
    encoded = None if body is None else json.dumps(body).encode()
    start = perf_counter()
    conn.request('GET' if body is None else 'POST', target, encoded, headers)
    response = conn.getresponse()
    data = response.read()
    ms = elapsed(start)
    if row is not None:
        row['ms'][key] = ms
        row['bytes'][key] = len(data)
        if response.getheader('server-timing'):
            row.setdefault('server_timing', {})[key] = response.getheader('server-timing')
    require(response.status == 200 and response.getheader('content-encoding', 'identity') == 'identity',
            (path, response.status, len(data)))
    return json.loads(data)


def summary(conn, params, want, row, key):
    response = request(conn, 'dashboard', dict(params, scope='statistics', window=WINDOWS[params['range']]),
                       row=row, key=key)
    return match(response['statistics'], want)


def edge(conn, row):
    results = row['answers'] = {}
    for name, (params, want, keys) in edge_cases().items():
        results[name] = summary(conn, params, want, row, name)
        query = dict(params, page_size=20)
        seen = []
        while True:
            page = request(conn, 'logs', query)
            seen.extend(record['event_key'] for record in page['records'])
            if not page.get('next_cursor'):
                break
            require(page['records'] and len(seen) < len(keys), 'cursor did not advance')
            query['cursor'] = page['next_cursor']
        require(seen == keys, (name, 'ordered records'))


def first_records(scale):
    keys = []
    for hour in (23, 22):
        source = ('codex', 'claude', 'opencode')[hour % 3]
        for minute in reversed(range(16)):
            for copy in reversed(range(scale)):
                keys.append(f'{source}:range-fixture:59:{hour}:{minute}' + (f'-{copy}' if copy else ''))
                if len(keys) == 20:
                    return keys


def query(conn, scale, row):
    totals = expected(scale)
    recent, rank = sessions(scale)
    for sample in (None, row):  # one complete, correctness-checked warm-up
        answers = {}
        for name, want in totals.items():
            answers[name] = summary(conn, dict(BASE, range=name), want, sample, 'summary.' + name)
        for name in ('7d', '30d', 'all'):
            params = dict(BASE, scope='interactive', range=name, window=WINDOWS[name])
            key = 'interactive.' + name
            response = request(conn, 'dashboard', params, row=sample, key=key)
            want = totals[name]
            require(response['overview']['total_events'] == want['event_count'], key + ' count')
            answers[key] = match(response['overview']['total'],
                                 {k: v for k, v in want.items() if k.endswith('_tokens')})
        logs = request(conn, 'logs', dict(BASE, page_size=20), row=sample, key='records')
        answers['records'] = [record['event_key'] for record in logs['records']]
        require(answers['records'] == first_records(scale), 'first records page mismatch')
        payload = request(conn, 'sessions', dict(BASE, sort='duration', limit=10, include_pricing='true'),
                          row=sample, key='duration')
        answers['duration'] = [match(r, w) for r, w in zip(payload['rows'], rank, strict=True)]
        params = dict(BASE, page_size=20)
        for index in range(2):
            key = 'recent.' + str(index + 1)
            page = request(conn, 'statistics/recent-sessions', params, row=sample, key=key)
            want = recent[index * 20:(index + 1) * 20]
            answers[key] = [match(r, w) for r, w in zip(page['rows'], want, strict=True)]
            require(page['next_cursor'], 'missing cursor')
            params['cursor'] = page['next_cursor']
        if sample is not None:
            row['answers'] = answers


def verify_import(conn, scale):
    count = FILES * ROWS
    data = request(conn, 'dashboard', dict(BASE, model=MODEL, scope='statistics'))['statistics']
    match(data, {'total_tokens': 13 * count, 'event_count': count, 'session_count': FILES, 'priced_records': count})
    require(math.isclose(data['cost_usd'], count * .00005, rel_tol=1e-10), 'local price not applied')
    whole = request(conn, 'dashboard', dict(BASE, scope='statistics'))['statistics']
    match(whole, {'total_tokens': 528240 * scale + 13 * count, 'event_count': 23040 * scale + count,
                  'session_count': 1440 * scale + FILES})
    return data


def cli_sync(exe, work, env, scale, row):
    """Measure one single-source CLI import, never the unscoped job endpoint."""
    home = work / 'user'
    require(all(Path(env[k]) == home for k in ('HOME', 'USERPROFILE'))
            and Path(env['LLMUSAGE_HOME']) == home / '.llmusage'
            and env['LLMUSAGE_PRICING_REFRESH'] == 'off', 'unexpected runtime')
    source = home / '.claude'
    require((source / 'projects').is_dir() and source.resolve().is_relative_to(work.resolve()),
            'missing sealed input')
    env['CLAUDE_CONFIG_DIR'] = str(source)
    cmd = [exe, 'sync', '--source', 'claude', '--parallelism', '2', '--json-events']
    start = perf_counter()
    with subprocess.Popen(cmd, env=env, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW) as proc:
        try:
            child = psutil.Process(proc.pid)
            samples = row['tree'] = []
            while proc.poll() is None:
                require(elapsed(start) < 120000, 'import deadline exceeded')
                try:
                    private = child.memory_info().private
                except psutil.NoSuchProcess:
                    break
                samples.append({'ms': elapsed(start), 'private': {str(proc.pid): private}})
                try:
                    proc.wait(.1)
                except subprocess.TimeoutExpired:
                    continue
            require(proc.wait(timeout=5) == 0, 'single-source import failed')
            row['ms']['cli-sync'] = elapsed(start)
            row['peak_bytes'] = max(sum(s['private'].values()) for s in samples)
        finally:
            if proc.poll() is None:
                proc.kill()
    with server(exe, work, env) as (_, conn):
        row['import'] = verify_import(conn, scale)


def sync(conn, scale, row, during=None):
    for key in (('cancel', 'resume') if scale > 1 and during is None else ('sync',)):
        start = perf_counter()
        job = request(conn, 'jobs', body={'source': 'claude', 'parallelism': 2})
        path = 'jobs/' + job['job_id']
        require(job['snapshot']['status'] == 'running', 'sync not active')
        if key == 'cancel':
            sleep(.1)
            request(conn, path + '/cancel', body={})
        if during:
            sleep(.1)
            require(request(conn, path)['status'] == 'running', 'job ended before input')
            during()
            require(request(conn, path)['status'] == 'running', 'job ended before visible response')
        while True:
            status = request(conn, path)['status']
            if status not in ('running', 'cancelling'):
                break
            require(elapsed(start) < 120000, 'sync deadline')
            sleep(.02)
        row['ms'][key] = elapsed(start)
        row[key] = status
        require(status == ('cancelled' if key == 'cancel' else 'completed'), (key, status))
        if key == 'cancel':
            partial = request(conn, 'dashboard', dict(BASE, model=MODEL, scope='statistics'))['statistics']
            count = partial['event_count']
            require(0 <= count < ROWS * FILES and partial['total_tokens'] == count * 13,
                    'inconsistent cancellation checkpoint')
            row['committed_before_resume'] = count
    row['import'] = verify_import(conn, scale)
