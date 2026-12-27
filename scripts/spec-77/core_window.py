"""Exercise one pinned NSIS payload on isolated Windows desktops, without installing it."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from payload_window import unpack
from workload import ROOT, digest, require, save


WEB = ROOT / 'docs/reports/spec-77/native/export/web.json'
ISOLATED = ('status', 'status_lock', 'quota')
SCENARIOS = ('export', 'scope', 'recent', 'drill', 'sessions', 'records',
             'insights', 'usage', 'behavior', 'status_report')


def cross_check(exports):
    web = json.loads(WEB.read_bytes())
    require(web['passed'], 'Missing browser evidence')
    names = {'full.csv': 'overview', 'model.csv': 'global-model',
             'zh/full.csv': 'all-zh', 'zh/model.csv': 'global-model-zh'}
    result = {}
    for name, native in names.items():
        file = exports / (native + '.csv')
        old = web['downloads'][name]
        result[name] = digest(file)
        require(result[name] == old['sha256'] and file.stat().st_size == old['bytes'], name)
    return result


def run(args, exe, name):
    folder = args.out / name
    script = Path(__file__).with_name(name + '_window.py')
    print('Start', name, flush=True)
    subprocess.run([sys.executable, '-B', script, '--exe', exe, '--db', args.db, '--out', folder],
                   env=dict(os.environ, SPEC77_CLI=str(args.cli)), check=True)
    path = folder / 'receipt.json'
    data = json.loads(path.read_bytes())
    require(data['passed'] and data['lane'] == 'private-desktop' and data['steps'], name)
    require(data['exe_sha256'] == args.payload_sha256 and data['input_sha256'] == digest(args.db), name)
    row = {'scenario': name, 'steps': len(data['steps']), 'images': len(data['images']),
           'receipt_sha256': digest(path)}
    if name == 'export':
        row.update(dialogs=len(data['dialogs']), web_csv=cross_check(folder))
    if name == 'status':
        row.update(p95_ms=data['p95_ms'])
    if name == 'status_lock':
        require(data['cli_sha256'] == digest(args.cli), 'Wrong competing CLI')
    print('Passed', name, flush=True)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('setup', 'db', 'cli', 'out'):
        parser.add_argument('--' + option, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--payload-sha256', required=True)
    parser.add_argument('--scenario', choices=ISOLATED + SCENARIOS, help='Replay one scenario only')
    args = parser.parse_args()
    require(digest(args.setup) == args.sha256, 'Installer digest mismatch')
    require(not args.out.is_relative_to(args.db.parent), 'Keep the sealed fixture separate')
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'scenario': args.scenario, 'windows': sys.getwindowsversion().build, 'installed': False,
               'setup_sha256': args.sha256, 'payload_sha256': args.payload_sha256,
               'cli_sha256': digest(args.cli), 'input_sha256': digest(args.db), 'results': []}
    rows = receipt['results']
    try:
        with TemporaryDirectory(prefix='llmusage-core-') as temp:
            client = unpack(args.setup, Path(temp) / 'payload', args.payload_sha256)
            exe = client.rename(client.with_name('llmusage-native.exe'))
            if args.scenario:
                rows.append(run(args, exe, args.scenario))
            else:
                # Keep feedback measurements, lock checks and timed quota refresh uncontended.
                for name in ISOLATED:
                    rows.append(run(args, exe, name))
                with ThreadPoolExecutor(max_workers=2) as pool:
                    rows.extend(pool.map(lambda name: run(args, exe, name), SCENARIOS))
        receipt['passed'] = True
    finally:
        save(args.out / 'receipt.json', receipt)


if __name__ == '__main__':
    main()
