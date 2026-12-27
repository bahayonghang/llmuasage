"""Check old → upgraded → old → upgraded CLI writes on a disposable #69 edge database."""
import argparse
import os
import runpy
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

PREVIOUS = Path(__file__).resolve().parents[1] / 'spec-69'


def marker(db):
    with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True)) as conn:
        return conn.execute("SELECT COUNT(*), MAX(finished_at) FROM run_log "
                            "WHERE command='export html' AND status='success'").fetchone()


def run(args, work):
    source = args.edge / 'llmusage.db'
    os.environ.update(LLMUSAGE_BENCH_OUTPUT=str(work), LLMUSAGE_BENCH_FIXTURE=str(source))
    sys.path.insert(0, str(PREVIOUS / 'baseline-receipt' / 'drivers'))
    import common

    checks = runpy.run_path(str(PREVIOUS / '76-compatibility.py'))
    expected = checks['read_json'](args.edge / 'expected.json')['all']
    env = common.isolate('roundtrip')
    db = Path(env['LLMUSAGE_HOME']) / 'llmusage.db'
    with closing(sqlite3.connect(source.as_uri() + '?mode=ro&immutable=1', uri=True)) as src, \
            closing(sqlite3.connect(db)) as dest:
        src.backup(dest)
    original = checks['check_fixture'](db, expected)
    result = {'fixture': original, 'input_sha256': common.digest(source),
              'old_sha256': common.digest(args.old), 'upgraded_sha256': common.digest(args.upgraded), 'runs': []}
    assert result['old_sha256'] != result['upgraded_sha256']
    for i, name in enumerate(('old', 'upgraded', 'old', 'upgraded')):
        count, previous = marker(db)
        site = work / str(i)
        checks['export_site'](getattr(args, name), env, common.FLAGS, site)
        view = checks['read_json'](site / 'snapshot.json')['overview']
        assert view['last_export_at'] == previous
        assert (view['total_events'], view['total']['total_tokens'], view['total_cost_usd']) == (96, 3028, 0.375)
        assert checks['check_fixture'](db, expected) == original
        after, written = marker(db)
        assert after == count + 1 and written is not None
        result['runs'].append({'cli': name, 'previous_export': previous, 'last_export': written,
                               'success_count': after, 'events': view['total_events'],
                               'tokens': view['total']['total_tokens'], 'cost_usd': view['total_cost_usd']})
    common.save(args.out, result)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('edge', 'old', 'upgraded', 'out'):
        parser.add_argument('--' + name, type=lambda p: Path(p).resolve(), required=True)
    inputs = parser.parse_args()
    if inputs.out.exists() or inputs.out.is_relative_to(inputs.edge):
        parser.error('Choose a new receipt file outside the sealed input directory.')
    with TemporaryDirectory() as tmp:
        run(inputs, Path(tmp))
