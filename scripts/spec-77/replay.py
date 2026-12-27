"""Collect old-only or alternating old/new samples. No install or build step."""
import argparse
import json
import platform
import sys
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from datetime import UTC, datetime
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from time import perf_counter

import probe
import psutil
from workload import CLOCK, OLD, digest, fingerprint, require, save, stage


def private_tree(process):
    values = {}
    for p in [process, *process.children(recursive=True)]:
        try:
            values[str(p.pid)] = p.memory_info().private
        except psutil.NoSuchProcess:
            if p == process:
                raise
    return values


@contextmanager
def peak(process, row, enabled):
    if not enabled:
        yield
        return
    stop = Event()
    samples = row['tree'] = []
    start = perf_counter()

    def sample():
        while True:
            samples.append({'ms': probe.elapsed(start), 'private': private_tree(process)})
            if stop.wait(.1):
                return

    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(sample)
        try:
            yield
        finally:
            stop.set()
            future.result()
            row['peak_bytes'] = max(sum(s['private'].values()) for s in samples)


def run_once(args, work, row):
    side = row['side']
    cli = getattr(args, side)
    stress = args.profile == 'stress'
    env = stage(args.workload, work, args.profile, sync=args.kind in ('sync', 'native', 'cli-sync'))
    if args.kind == 'cli-sync':
        probe.cli_sync(cli, work, env, 10 if stress else 1, row)
        return
    if args.kind in ('native', 'web'):
        from window import measure
        measure(args, work, row, env, cli, private_tree, peak)
        return
    with probe.server(cli, work, env) as (process, conn), peak(process, row, stress):
        if args.profile == 'edge':
            probe.edge(conn, row)
        elif args.kind == 'query':
            probe.query(conn, 10 if stress else 1, row)
        else:
            probe.sync(conn, 10 if stress else 1, row)


def main(args):
    require(sys.platform == 'win32' and platform.machine() == 'AMD64', 'requires x64 Windows')
    require(args.rounds > 0 and (args.kind == 'query' or args.profile != 'edge'), 'unsupported run')
    if args.kind not in ('query', 'cli-sync'):
        require(args.isolated_guest, 'only on an authorized offline disposable Windows guest')
    if args.kind in ('native', 'web'):
        require(args.old_layout and (not args.new or args.new_layout), 'specify the calibration directories')
        if args.kind == 'native':
            require(args.old_host and (not args.new or args.new_host), 'specify installed executables')
        else:
            require(args.browser, 'specify an Edge executable')
    manifest = json.loads((args.workload / 'manifest.json').read_bytes())
    require(manifest['revision'] == OLD and manifest['as_of'] == CLOCK, 'not the frozen release fixture')
    require(fingerprint(args.workload) == manifest['sha256'], 'fixture changed; use the sealed directory')
    require(not args.output.is_relative_to(args.workload), 'keep output outside sealed data')
    sides = ('old', 'new') if args.new else ('old',)
    if args.calibrate:
        require(args.rounds == 1 and not args.new and args.kind in ('native', 'web'), 'single calibration only')
        args.output.mkdir(parents=True, exist_ok=False)
        with TemporaryDirectory(dir=args.output) as temp:
            run_once(args, Path(temp) / 'profile', {'round': 0, 'side': 'old'})
        return
    files = {}
    for side in sides:
        files[side] = {'cli': digest(getattr(args, side))}
        if args.kind == 'native':
            files[side]['host'] = digest(getattr(args, side + '_host'))
        if args.kind in ('native', 'web'):
            layout = getattr(args, side + '_layout')
            files[side]['layout'] = fingerprint(layout)
        if args.kind == 'web':
            files[side]['browser'] = digest(args.browser)
    if args.new and args.kind in ('native', 'web'):
        plans = [json.loads((layout / 'plan.json').read_bytes()) for layout in (args.old_layout, args.new_layout)]
        require(all(plans[0][key] == plans[1][key] for key in ('client_px', 'dpi')), 'unequal viewports')
    args.output.mkdir(parents=True, exist_ok=False)
    meta = {'revision': OLD, 'as_of': CLOCK, 'os': platform.platform(), 'machine': args.machine,
            'python': platform.python_version(), 'psutil': psutil.__version__,
            'workload_sha256': digest(args.workload / 'manifest.json'), 'binaries': files,
            'kind': args.kind, 'profile': args.profile, 'rounds': args.rounds,
            'scripts': {p.name: digest(p) for p in Path(__file__).parent.glob('*.py')}}
    save(args.output / 'run.json', meta)
    with (args.output / 'rounds.jsonl').open('x', encoding='utf8') as log:
        for n in range(1, args.rounds + 1):
            for side in sides:
                row = {'side': side, 'round': n, 'started': datetime.now(UTC).isoformat(),
                       'ok': False, 'ms': {}, 'bytes': {}}
                try:
                    with TemporaryDirectory(dir=args.output) as temp:
                        run_once(args, Path(temp) / 'profile', row)
                    row['ok'] = True
                except Exception as error:
                    # Preserve the failed attempt without recording home paths or a raw response.
                    row['failure'] = type(error).__name__
                    row['last_measurement'] = next(reversed(row['ms']), None)
                    raise
                finally:
                    row['finished'] = datetime.now(UTC).isoformat()
                    print(json.dumps(row), file=log, flush=True)
                    print(side, n, row['ok'], row['ms'], flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('kind', choices=['query', 'sync', 'cli-sync', 'native', 'web'])
    p.add_argument('profile', choices=['edge', 'main', 'stress'])
    p.add_argument('--rounds', type=int, required=True)
    p.add_argument('--machine', required=True, help='nonidentifying system tag')
    p.add_argument('--isolated-guest', action='store_true')
    p.add_argument('--calibrate', action='store_true')
    p.add_argument('--outer-size', default='1440,900', help='browser calibration only')
    for name in ('workload', 'output', 'old', 'new', 'old-host', 'new-host', 'old-layout', 'new-layout', 'browser'):
        p.add_argument('--' + name, type=lambda arg: Path(arg).resolve(), required=name in ('workload', 'output', 'old'))
    main(p.parse_args())
