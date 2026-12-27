"""Build #78 inputs from the old, locked docs example. Never accepts a user DB."""
import argparse
import hashlib
import json
import os
import runpy
import shutil
import sqlite3
import subprocess
import sys
from contextlib import closing, contextmanager
from datetime import date, datetime
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread
from urllib.request import ProxyHandler, build_opener

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / 'tests/fixtures'
HISTORY = ROOT / 'docs/reports/spec-69'
CLOCK = '2026-12-03T12:00:00Z'
OLD = '1f0dfe753a006e40626b34a974e43c29b3b10538'
DB = 'llmusage.db'
MODEL = 'claude-sonnet-5-5'
FILES = 64
ROWS = 512


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def save(path, obj):
    path.write_bytes((json.dumps(obj, ensure_ascii=False, indent=2) + '\n').encode())


def isolate(directory):
    directory.mkdir(parents=True, exist_ok=False)
    home = directory / 'user'
    env = {k: os.environ[k] for k in ('SYSTEMROOT', 'WINDIR', 'COMSPEC', 'PATHEXT',
           'PROGRAMFILES', 'PROGRAMFILES(X86)', 'PROGRAMW6432', 'SYSTEMDRIVE',
           'PROCESSOR_ARCHITECTURE', 'NUMBER_OF_PROCESSORS') if k in os.environ}
    for key, sub in {'HOME': '.', 'USERPROFILE': '.', 'LLMUSAGE_HOME': '.llmusage',
                     'APPDATA': 'AppData/Roaming', 'LOCALAPPDATA': 'AppData/Local',
                     'TEMP': 'tmp', 'TMP': 'tmp', 'WEBVIEW2_USER_DATA_FOLDER': 'webview',
                     'XDG_CONFIG_HOME': '.config', 'XDG_DATA_HOME': '.local/share',
                     'XDG_CACHE_HOME': '.cache', 'XDG_STATE_HOME': '.local/state'}.items():
        (home / sub).mkdir(parents=True, exist_ok=True)
        env[key] = str(home / sub)
    env.update(PATH=str(Path(env['SYSTEMROOT']) / 'System32'), TZ='UTC',
               HOMEDRIVE=home.drive, HOMEPATH=str(home)[len(home.drive):],
               LLMUSAGE_PRICING_REFRESH='off', NO_PROXY='127.0.0.1,localhost')
    for key in ('HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY'):
        env[key] = 'http://127.0.0.1:9'
    return env


def check_folders(env):
    for folder in ('Documents', 'Desktop', 'Downloads', 'Favorites', 'Links', 'Pictures'):
        (Path(env['USERPROFILE']) / folder).mkdir()
    script = HISTORY / 'baseline-receipt/drivers/knownfolders.py'
    known = subprocess.check_output([sys.executable, '-B', str(script), '--child'], env=env, text=True)
    require(all(env[k] in known for k in ('USERPROFILE', 'APPDATA', 'LOCALAPPDATA')),
            'Windows known folders not isolated')


def inputs(root):
    # Data deliberately predates the 7d filter, so a concurrent 7d read has
    # one exact answer independent of the last committed shard.
    projects = root / 'projects'
    projects.mkdir()
    for file in range(FILES):
        directory = projects / f'project-{file:02}'
        directory.mkdir()
        with (directory / f'session-{file:02}.jsonl').open('xb') as stream:
            for n in range(ROWS):
                key = f'{file}-{n}'
                record = {'timestamp': f'2026-11-15T{file % 24:02}:{n // 60:02}:{n % 60:02}Z',
                          'sessionId': f'sync-{file}', 'requestId': 'req-' + key,
                          'message': {'id': 'msg-' + key, 'model': MODEL,
                                      'usage': {'input_tokens': 10, 'output_tokens': 3,
                                                'total_tokens': 13}}}
                stream.write((json.dumps(record, separators=(',', ':')) + '\n').encode())
    save(root / 'litellm.json', {MODEL: {'litellm_provider': 'anthropic',
         'input_cost_per_token': 0.000002, 'output_cost_per_token': 0.000010}})
    save(root / 'models-dev.json', {'openai': {'id': 'openai', 'models': {
         'gpt-6.1-sol': {'id': 'gpt-6.1-sol', 'cost': {'input': 2, 'output': 10}}}}})


@contextmanager
def prices(root):
    bodies = {'/' + name: (root / f'{name}.json').read_bytes() for name in ('litellm', 'models-dev')}

    class Catalog(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in bodies:
                return self.send_error(404)
            body = bodies[self.path]
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            # The request line is not part of the benchmark evidence.
            return

    with HTTPServer(('127.0.0.1', 0), Catalog) as server:
        thread = Thread(target=server.serve_forever, args=(0.05,))
        thread.start()
        try:
            yield f'http://127.0.0.1:{server.server_port}'
        finally:
            server.shutdown()
            thread.join()


def stage(root, directory, profile, *, sync=False):
    env = isolate(directory)
    check_folders(env)
    runtime = Path(env['LLMUSAGE_HOME'])
    source = root / profile / DB
    shutil.copyfile(source, runtime / DB)
    if sync:
        shutil.copytree(root / 'projects', Path(env['HOME']) / '.claude/projects')
        # Release has fixed upstream HTTPS URLs. Replay local responses via
        # its real cache envelope; never redirect hosts or install a CA.
        with prices(root) as origin:
            client = build_opener(ProxyHandler({}))
            for name in ('litellm', 'models-dev'):
                with client.open(f'{origin}/{name}', timeout=3) as res:
                    data = res.read()
                require(data == (root / f'{name}.json').read_bytes(), 'price replay mismatch')
                save(runtime / f'pricing-cache-{name}.json',
                     {'saved_at': int(datetime.fromisoformat(CLOCK).timestamp()), 'body': data.decode()})
    return env


def seed(example, work):
    env = isolate(work / 'example')
    with subprocess.Popen([example, '--rows', '96', '--port', '0', '--timeout-secs', '10'],
                          env=env, cwd=work, stdout=subprocess.PIPE, text=True, encoding='utf8') as child:
        try:
            for line in child.stdout:
                if line.startswith('Runtime root: '):
                    database = Path(line.split(': ', 1)[1].strip()).resolve() / DB
                    require(database.is_relative_to(work), 'example left isolated temp directory')
                    with closing(sqlite3.connect(database.as_uri() + '?mode=ro', uri=True)) as src, \
                            closing(sqlite3.connect(work / DB)) as dest:
                        src.backup(dest)
                    return work / DB
            raise RuntimeError('docs example did not announce its temp runtime')
        finally:
            if child.poll() is None:
                child.terminate()
            child.wait(timeout=5)


def stress(main, target):
    target.parent.mkdir()
    shutil.copyfile(main, target)
    with closing(sqlite3.connect(target)) as db, db:
        # Same UTC hours and channel mix; ten distinct sessions per hour.
        cols = [row[1] for row in db.execute('PRAGMA table_info(usage_event)')]
        db.execute('CREATE TEMP TABLE original AS SELECT * FROM usage_event')
        expressions = [f"{col} || '-' || ?" if col in ('event_key', 'session_id') else col for col in cols]
        db.executemany(f"INSERT INTO usage_event SELECT {','.join(expressions)} FROM original",
                       ((i, i) for i in range(1, 10)))
        updates = [f'{col} = {col} * 10' for _, col, *_ in db.execute('PRAGMA table_info(usage_bucket_30m)')
                   if col.endswith('_tokens') or col.startswith('cost_') or col == 'event_count']
        db.execute('UPDATE usage_bucket_30m SET ' + ','.join(updates))


def expected(scale):
    oracle = json.loads((HISTORY / 'baseline-receipt/fixture.json').read_bytes())['oracle']
    result = {}
    for name, case in oracle.items():
        totals = case['result']
        result[name] = {k: v * scale for k, v in totals.items() if k.endswith('_tokens')}
        result[name].update(event_count=totals['records'] * scale,
                            session_count=totals['sessions'] * scale, priced_records=0, cost_usd=None)
    return result


def check(root, profile):
    edge = profile == 'edge'
    scale = 10 if profile == 'stress' else 1
    with closing(sqlite3.connect((root / profile / DB).as_uri() + '?mode=ro&immutable=1', uri=True)) as db:
        require(db.execute('PRAGMA quick_check').fetchone() == ('ok',), 'SQLite integrity')
        events = db.execute('SELECT COUNT(*), SUM(total_tokens) FROM usage_event').fetchone()
        buckets = db.execute('SELECT SUM(event_count), SUM(total_tokens), COUNT(*) FROM usage_bucket_30m').fetchone()
        require(events == buckets[:2], (profile, events, buckets))
        if edge:
            answers = json.loads((root / profile / 'expected.json').read_bytes())
            require(events == (96, 3028) and answers['all']['sessions'] == 63, 'edge identities')
            require(answers['rolling']['tokens'] == 2887 and answers['ny_fall_day']['tokens'] == 3014,
                    'DST or half-open bounds')
            return {k: {name: n for name, n in v.items() if name != 'recent'} for k, v in answers.items()}
        require(buckets[2] == 1440, buckets)
        cases = expected(scale)
        for name, want in cases.items():
            first = {'today': '12-03', '7d': '11-27', '30d': '11-04', '1d': '12-02',
                     'all': '10-05', 'rolling24h': '12-02T12:00:00Z'}[name]
            until = CLOCK if name == 'rolling24h' else '2026-12-04'
            fields = [f'SUM({k})' for k in want if k.endswith('_tokens')]
            sql = f"""SELECT {','.join(fields)}, COUNT(*), COUNT(DISTINCT session_id),
                COUNT(*) FILTER(WHERE pricing_status != 'unpriced'),
                SUM(cost_with_cache_usd) FILTER(WHERE pricing_status != 'unpriced')
                FROM usage_event WHERE event_at >= ? AND event_at < ?"""
            got = db.execute(sql, ('2026-' + first, until)).fetchone()
            require(got == tuple(want.values()), (name, got, want))
        return cases


def fingerprint(root):
    return {path.relative_to(root).as_posix(): digest(path) for path in sorted(root.rglob('*'))
            if path.is_file() and path.name != 'manifest.json'}


def build(example, root):
    root.mkdir(parents=True, exist_ok=False)
    with TemporaryDirectory(dir=root) as temp:
        source = seed(example, Path(temp))
        runpy.run_path(str(FIXTURES / 'spec-63-ranges.py'))['build'](
            source, root / 'main', date.fromisoformat(CLOCK[:10]))
    main = root / 'main' / DB
    runpy.run_path(str(FIXTURES / 'spec-69-accounting.py'))['build'](main, root / 'edge')
    # Synthetic-only provenance on the ordinary sync workload; never bless
    # old user data or change the edge fixture's legacy history.
    with closing(sqlite3.connect(main)) as db, db:
        db.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('token_accounting_version.claude','2')")
    stress(main, root / 'stress' / DB)
    inputs(root)
    answers = {profile: check(root, profile) for profile in ('edge', 'main', 'stress')}
    manifest = {'revision': OLD, 'as_of': CLOCK, 'example_sha256': digest(example),
                'sqlite': sqlite3.sqlite_version, 'expected': answers, 'sha256': fingerprint(root)}
    save(root / 'manifest.json', manifest)
    print(json.dumps({profile: cases['all'] for profile, cases in answers.items()}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('example', type=Path)
    parser.add_argument('new_directory', type=Path)
    args = parser.parse_args()
    build(args.example.resolve(strict=True), args.new_directory.resolve())
