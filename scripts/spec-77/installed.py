"""Supervised seven-page control, only inside a disposable offline Windows guest."""
import argparse
import base64
import ctypes
import json
import runpy
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

from window import capture, foreground
from workload import HISTORY, digest, fingerprint, require, save, stage

PAGES = ('overview', 'records', 'sessions', 'behavior', 'usage', 'status', 'quota')


def exports(folder):
    receipt = HISTORY / 'baseline-receipt'
    golden = json.loads((receipt / 'edge-csv.json').read_bytes())
    legacy = base64.b64decode(golden['golden_base64'], validate=True)
    # Same independent correction as #76: canonical identities, not raw IDs.
    expected = legacy.replace(b'Sessions,66\r\n', b'Sessions,63\r\n')
    describe = runpy.run_path(str(receipt / 'verify_edge_csv.py'))['describe']
    result = {}
    for page in PAGES[:3]:
        data = (folder / (page + '.csv')).read_bytes()
        require(data == expected, page + ' differs from the #76 six-section oracle')
        result[page] = describe(data)
    return result


def record(proc, name, folder):
    print('F9 after verifying', name, flush=True)
    user = ctypes.windll.user32
    while proc.poll() is None:
        target = foreground(proc.pid)
        if target and user.GetAsyncKeyState(0x78) & 0x8000:
            while user.GetAsyncKeyState(0x78) & 0x8000:
                sleep(.02)
            image, _ = capture(proc.pid, target)
            image.save(folder / (name + '.png'))
            return target[0]
        sleep(.02)
    raise RuntimeError('client exited before capture')


def observe(host, workload, output):
    manifest = json.loads((workload / 'manifest.json').read_bytes())
    require(fingerprint(workload) == manifest['sha256'], 'not a sealed fixture')
    require(not output.is_relative_to(workload), 'choose external evidence directory')
    output.mkdir(parents=True, exist_ok=False)
    user = ctypes.windll.user32
    user.SetThreadDpiAwarenessContext(ctypes.c_void_p(-4))
    results = {'host_sha256': digest(host), 'input_sha256': manifest['sha256']['edge/llmusage.db']}
    with TemporaryDirectory(dir=output) as temp:
        env = stage(workload, Path(temp) / 'profile', 'edge')
        prefs = Path(env['LLMUSAGE_HOME']) / 'desktop.json'
        save(prefs, {'theme': 'dark', 'locale': 'en', 'auto_refresh_ms': 0,
                     'window': 'all', 'range_preset': 'all', 'filter': {'timezone': 'UTC'}})
        print('Save overview.csv, records.csv and sessions.csv in', output, flush=True)
        with subprocess.Popen([host], cwd=temp, env=env) as first:
            try:
                for name in PAGES:
                    hwnd = record(first, name, output)
                results['exports'] = exports(output)
                user.ShowWindow(hwnd, 6)  # minimize before the second launch
                require(user.IsIconic(hwnd), 'not minimized')
                second = subprocess.run([host], cwd=temp, env=env, check=True, timeout=10)
                start = perf_counter()
                while not foreground(first.pid) and perf_counter() - start < 5:
                    sleep(.02)
                target = foreground(first.pid)
                require(target and target[0] == hwnd, 'same window did not return to foreground')
                results.update(first_pid=first.pid, second_exit=second.returncode, same_foreground_window=True)
                record(first, 'zh-light', output)
                require(user.PostMessageW(hwnd, 0x10, 0, 0), 'close failed')
                first.wait(10)
            finally:
                if first.poll() is None:
                    first.terminate()
            settings = json.loads(prefs.read_bytes())
            results['saved'] = {key: settings[key] for key in ('locale', 'theme')}
            require(settings['locale'].startswith('zh') and settings['theme'] == 'light', 'preferences not saved')
        with subprocess.Popen([host], cwd=temp, env=env) as reopened:
            try:
                hwnd = record(reopened, 'reopened', output)
                require(user.PostMessageW(hwnd, 0x10, 0, 0), 'close failed')
                reopened.wait(10)
            finally:
                if reopened.poll() is None:
                    reopened.terminate()
    results['captures'] = fingerprint(output)
    save(output / 'observations.json', results)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--isolated-guest', action='store_true', required=True)
    for name in ('host', 'workload', 'output'):
        p.add_argument('--' + name, type=lambda s: Path(s).resolve(), required=True)
    args = p.parse_args()
    observe(args.host, args.workload, args.output)
