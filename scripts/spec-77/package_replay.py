"""Audit sealed inputs without running them, or supervise #94 inside an approved offline guest."""
import argparse
import csv
import ctypes
import hashlib
import json
import os
import sqlite3
import subprocess
import sys
from contextlib import closing
from datetime import UTC, datetime
from pathlib import Path
from tempfile import TemporaryDirectory

from package import CLIENT, version
from package_guest import candidate, guest, install, powershell
from workload import CLOCK, DB, MODEL, ROOT, digest, fingerprint, require, save, stage

# #78 retained rebuild, not the unavailable first timing binaries.
OLD_SETUP = '9ff6beb3ce33fc43ad087e8765f8267859b9f878541614e8d4c95824d8daceab'
# The loose Release file is different; verify the actual bytes inside the old setup.
OLD_APP = '2368cefab85dd5b407f4b13cb2d4a96ac91c7e9fbd35ad1993fd7a384bcaca44'
OLD_CLI = 'c91c983780ad0db813e1efc57fbd83165c7249662df66483a1d41e243ba67a47'
BEFORE = {'theme': 'light', 'locale': 'zh', 'auto_refresh_ms': 60000, 'window': 'week',
          'range_preset': 'custom', 'filter': {'since': '2026-11-27', 'until': '2026-12-03', 'timezone': 'UTC'}}
AFTER = {'theme': 'dark', 'locale': 'en', 'auto_refresh_ms': 30000, 'window': 'all',
         'range_preset': 'all', 'filter': {}}


def packed_client(setup):
    with subprocess.Popen(['7z', 'x', '-so', '-r', setup, CLIENT], stdout=subprocess.PIPE) as proc:
        result = hashlib.file_digest(proc.stdout, 'sha256').hexdigest()
        require(proc.wait() == 0, 'Cannot unpack the client')
        return result


def unique_object(pairs):
    result = dict(pairs)
    require(len(pairs) == len(result), 'Duplicate key in stored pricing data')
    return result


def database(path, appended=False, *, sealed=False):
    mode = '?mode=ro&immutable=1' if sealed else '?mode=ro'
    with closing(sqlite3.connect(path.as_uri() + mode, uri=True)) as db:
        identity, revision = db.execute('SELECT database_id, revision FROM usage_revision WHERE id=1').fetchone()
        schema, = db.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
        totals = db.execute('SELECT count(*), sum(total_tokens) FROM usage_event').fetchone()
        require(totals == ((55808, 954224) if appended else (23040, 528240)), ('events', totals))
        require(db.execute('SELECT sum(event_count), sum(total_tokens) FROM usage_bucket_30m').fetchone()
                == totals, 'bucket totals differ')
        imported = db.execute('SELECT count(*), coalesce(sum(total_tokens), 0) FROM usage_event WHERE model=?',
                              (MODEL,)).fetchone()
        require(imported == ((32768, 425984) if appended else (0, 0)), ('increment', imported))
        history, new = hashlib.sha256(), hashlib.sha256()
        usage, priced = hashlib.sha256(), hashlib.sha256()
        rows = db.execute('SELECT model = ?, * FROM usage_event ORDER BY event_key', (MODEL,))
        rate = [column[0] for column in rows.description[1:]].index('pricing_rate')
        pricing = {'cost_with_cache_usd', 'cost_without_cache_usd', 'pricing_status',
                   'pricing_source', 'pricing_rate'}
        facts = [i for i, column in enumerate(rows.description[1:]) if column[0] not in pricing]
        for added, *row in rows:
            target = new if added else history
            target.update(json.dumps(row, separators=(',', ':')).encode() + b'\n')
            if not added:
                usage.update(json.dumps([row[i] for i in facts], separators=(',', ':')).encode() + b'\n')
                if appended:
                    # CLI and GPUI serialize the same JSON keys in different orders.
                    # Compare typed rates across writers; retain raw bytes across restarts.
                    row[rate] = json.loads(row[rate], object_pairs_hook=unique_object)
                    priced.update(json.dumps(row, sort_keys=True, separators=(',', ':')).encode() + b'\n')
        return dict(database_id=identity, schema=schema, revision=revision, history_sha256=history.hexdigest(),
                    usage_sha256=usage.hexdigest(), priced_sha256=priced.hexdigest() if appended else None,
                    events=totals[0], tokens=totals[1],
                    imported=imported, new_sha256=new.hexdigest())


def audit(args):
    candidate(args.setup, args.sha256)
    require(digest(args.old) == OLD_SETUP, 'Not the retained #78 installer')
    require(packed_client(args.old) == OLD_APP, 'Wrong legacy payload')
    require(packed_client(args.setup) == args.payload_sha256, 'Wrong native payload')
    require(digest(args.cli) == OLD_CLI, 'Not the retained #78 CLI')
    seal = json.loads((ROOT / 'docs/reports/spec-77/baseline/workload.json').read_bytes())['sha256']
    require(json.loads((args.workload / 'manifest.json').read_bytes())['sha256'] == seal
            and fingerprint(args.workload) == seal, 'Not the sealed #78 synthetic workload')
    return dict(version=version(), old_version='2.2.0', old_sha256=OLD_SETUP, old_client_sha256=OLD_APP,
                candidate_sha256=args.sha256, payload_sha256=args.payload_sha256,
                writer='desktop' if args.desktop_sync else 'cli', cli_sha256=OLD_CLI,
                input_sha256=seal['main/' + DB], original=database(args.workload / 'main' / DB, sealed=True))


# Read only the product entries and shortcut targets in the disposable account.
INVENTORY = r'''
$arp = 'Software\Microsoft\Windows\CurrentVersion\Uninstall'
$keys = @("HKCU:\$arp", "HKLM:\$arp", 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall')
$entries = @(foreach ($key in $keys) {
    if (Test-Path $key) {
        Get-ItemProperty "$key\*" | Where-Object { $_.DisplayName -eq 'llmusage' } |
            Select-Object PSChildName,DisplayName,DisplayVersion,MainBinaryName,Publisher,DisplayIcon,InstallLocation,UninstallString
    }
})
$loc = 'HKCU:\Software\bahayonghang\llmusage'
$shell = New-Object -ComObject Shell.Application
$wsh = New-Object -ComObject WScript.Shell
$links = @(foreach ($folder in 'Programs','DesktopDirectory') {
    $base = [Environment]::GetFolderPath($folder)
    $link = Join-Path $base 'llmusage.lnk'
    if (Test-Path -LiteralPath $link) {
        $item = $shell.NameSpace($base).ParseName('llmusage.lnk')
        @{folder=$folder; target=$wsh.CreateShortcut($link).TargetPath; id=$item.ExtendedProperty('System.AppUserModel.ID')}
    }
})
@{entries=$entries; links=$links; location=if (Test-Path $loc) { (Get-Item $loc).GetValue('') };
  current=Test-Path "HKCU:\$arp\llmusage"} | ConvertTo-Json -Depth 4 -Compress
'''


def inventory(app, expected=None, display_version=None):
    state = json.loads(powershell(INVENTORY))
    require(not app.with_name('llmusage-native.exe').exists(), 'Unexpected second installed client')
    uninstaller = app.with_name('uninstall.exe')
    if not expected:
        require(not state['entries'] and not state['current'] and not state['links']
                and not app.exists() and not uninstaller.exists(), 'Existing or residual installation')
        return state
    row, = state['entries']
    require(state['current'] and Path(state['location']) == app.parent and row == {
        'PSChildName': 'llmusage', 'DisplayName': 'llmusage', 'DisplayVersion': display_version,
        'Publisher': 'bahayonghang', 'MainBinaryName': CLIENT, 'InstallLocation': f'"{app.parent}"',
        'DisplayIcon': f'"{app}"', 'UninstallString': f'"{uninstaller}"'}, 'Registration drift')
    require({link['folder'] for link in state['links']} == {'Programs', 'DesktopDirectory'} and
            all(Path(link['target']) == app and link['id'] == 'com.bahayonghang.llmusage'
                for link in state['links']), 'Shortcut drift')
    state.update(client_sha256=digest(app), uninstall_sha256=digest(uninstaller))
    require(state['client_sha256'] == expected, 'Wrong installed client')
    return state


def legacy_csv(path, appended):
    with path.open(encoding='utf-8-sig', newline='') as stream:
        rows = list(csv.reader(stream))
    require(rows[2:5] == ([['Sessions', '1504'], ['Requests', '55808'], ['Token usage', '954224']]
                           if appended else [['会话数', '168'], ['请求数', '2688'], ['Token 用量', '61728']]),
            'Legacy desktop did not read the expected range, totals and language')
    if appended:
        require(any(row[:2] == [MODEL, '425984'] for row in rows), 'New usage absent from legacy export')
    return digest(path)


def observe(app, env, out, receipt, name, *, native=True, labels=(), wake=False, export=False):
    import psutil
    from first_window import Window, until
    from installed import foreground, record

    user = ctypes.windll.user32
    proof = {'step': name}
    receipt['windows'].append(proof)
    if export:
        print('Before F9, export the current overview to', out / (name + '.csv'), flush=True)
    with psutil.Popen([app], env=env, cwd=env['USERPROFILE']) as process:
        try:
            require(Path(process.exe()) == app, 'Wrong running image')
            hwnd = record(process, name, out)
            proof.update(pid=process.pid, hwnd=hwnd, png_sha256=digest(out / (name + '.png')))
            if native:
                win = Window(process.pid, env, out, receipt, interactive=False)
                win.check()
                require(win.hwnd == hwnd and not process.children(), 'Unexpected window or subprocess')
                proof['uia'] = win.snapshot()
                names = [n['name'] for n in proof['uia'] if not n['offscreen']]
                require(all(any(label in text for text in names) for label in labels), ('UIA mismatch', labels))
            if export:
                proof['csv_sha256'] = legacy_csv(out / (name + '.csv'), name == 'rollback')
            if wake:
                user.ShowWindow(hwnd, 6)
                until('Not minimized', lambda: user.IsIconic(hwnd))
                duplicate = subprocess.run([app], env=env, cwd=env['USERPROFILE'], timeout=12, check=True)
                until('Same window not restored', lambda: not user.IsIconic(hwnd) and user.IsWindowVisible(hwnd))
                proof.update(second_exit=duplicate.returncode, foreground=bool(foreground(process.pid)))
                require(process.is_running() and [p.pid for p in psutil.process_iter(['name'])
                        if p.info['name'] == CLIENT] == [process.pid], 'Wrong single instance')
            children = process.children(recursive=True)
            require(user.PostMessageW(hwnd, 0x10, 0, 0), 'Cannot close target')
            require(process.wait(15) == 0, 'Window did not exit normally')
            require(not psutil.wait_procs(children, timeout=10)[1], 'Residual child process')
        finally:
            if process.poll() is None:
                process.terminate()
    guest()


def profile(workload, folder, sync):
    env = stage(workload, folder, 'main', sync=sync)
    for key, name in [('CODEX_HOME', '.codex'), ('CLAUDE_CONFIG_DIR', '.claude'),
                      ('OPENCODE_CONFIG_DIR', '.config/opencode')]:
        path = Path(env['USERPROFILE']) / name
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    return env


def sync_cli(cli, env, work):
    require(digest(cli) == OLD_CLI, 'CLI changed')
    subprocess.run([cli, 'sync', '--source', 'claude'], cwd=work, env=env,
                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, check=True, timeout=180)


def reference(args, proof, work):
    # The first sync prices previously unpriced rows. Establish the expected
    # full rows using the old CLI on a different copy, never the candidate.
    folder = work / 'reference'
    env = profile(args.workload, folder, True)
    sync_cli(args.cli, env, folder)
    priced = database(Path(env['LLMUSAGE_HOME']) / DB, True)
    require(priced['usage_sha256'] == proof['original']['usage_sha256'],
            'Reference sync altered historical usage')
    proof['reference_sha256'] = priced['priced_sha256']


def check_store(db, file_id, proof, appended):
    data = database(db, appended)
    original = proof['original']
    require(db.stat().st_ino == file_id and all(data[k] == original[k]
            for k in ('database_id', 'schema', 'usage_sha256')), 'Usage history or database replaced')
    if not appended:
        require(data['history_sha256'] == original['history_sha256'], 'Original rows changed before sync')
    else:
        require(data['priced_sha256'] == proof['reference_sha256'], 'Rates differ from old client pricing')
        require(data['history_sha256'] == proof.setdefault('priced_history_sha256', data['history_sha256']),
                'Repriced history changed on reopen or rollback')
        require(data['revision'] > original['revision'] and
                data['new_sha256'] == proof.setdefault('post_sync_sha256', data['new_sha256']),
                'Added events were not committed or changed on rollback')
    return data


def check_unsupported(db, original, prefs):
    # Even mode=ro creates a shared-memory index and an empty WAL when
    # opening this WAL-mode database. A single frame must still fail.
    wal = Path(str(db) + '-wal')
    wal_bytes = wal.stat().st_size if wal.exists() else 0
    require(digest(db) == original and not wal_bytes and not Path(str(db) + '-journal').exists(),
            'Incompatible database or journal modified')
    require(prefs.read_bytes() == b'{"theme":', 'Damaged preferences overwritten')
    return dict(database_sha256=original, wal_bytes=wal_bytes, preferences_sha256=digest(prefs))


def exercise(args, receipt, work):
    import win32con as wc
    import win32file
    from first_window import until

    guest()
    require(datetime.now(UTC).date().isoformat() == CLOCK[:10] and
            datetime.now().astimezone().utcoffset().total_seconds() == 0, 'Prepare the UTC guest clock first')
    require(ctypes.windll.user32.SetThreadDpiAwarenessContext(-4), 'Need per-monitor DPI')
    app = Path(os.environ['LOCALAPPDATA']) / 'llmusage' / CLIENT
    receipt.update(windows=[], launches=[], steps=[], windows_build=sys.getwindowsversion().build)
    require(not inventory(app)['location'] and not app.parent.exists(), 'Start from an empty guest snapshot')
    reference(args, receipt, work)
    env = profile(args.workload, work / 'roundtrip', True)
    root = Path(env['LLMUSAGE_HOME'])
    db, prefs = root / DB, root / 'desktop.json'
    file_id = db.stat().st_ino
    receipt['runtime'] = str(root.relative_to(work))

    def check(step, want, appended=False):
        data = check_store(db, file_id, receipt, appended)
        if want:
            saved = json.loads(prefs.read_bytes())
            saved['filter'] = {k: v for k, v in saved['filter'].items() if v is not None}
            require(all(saved.get(k) == v for k, v in want.items()), 'Preference drift: ' + step)
            data['preferences'] = saved
        receipt['steps'].append(dict(step=step, **data))

    def setup(name, native, *options):
        guest()
        if native:
            code = install(args.setup, args.sha256)
            state = inventory(app, args.payload_sha256, version())
        else:
            require(digest(args.old) == OLD_SETUP, 'Previous installer changed')
            code = subprocess.run([args.old, '/S', *options], timeout=120, check=True).returncode
            state = inventory(app, OLD_APP, '2.2.0')
        receipt['steps'].append(dict(step=name, exit=code, **state))
        return state

    def uninstall(state):
        guest()
        path = app.with_name('uninstall.exe')
        require(digest(path) == state['uninstall_sha256'], 'Uninstaller replaced')
        result = subprocess.run([path, '/S'], timeout=120, check=True)
        # NSIS launches its temporary uninstaller asynchronously.
        until('Uninstall did not complete', lambda: not app.exists() and not path.exists(), timeout=45)
        receipt['steps'].append(dict(step='uninstall', exit=result.returncode, **inventory(app)))

    def view(name, *labels, **options):
        observe(app, env, args.out, receipt, name, labels=labels, **options)

    fresh = setup('native-clean', True)
    view('fresh', '528,240', '总览', wake=True)
    view('fresh-reopen', '528,240')
    bad = profile(args.workload, work / 'errors', False)
    unsupported = Path(bad['LLMUSAGE_HOME']) / DB
    broken = unsupported.with_name('desktop.json')
    broken.write_bytes(b'{"theme":')
    with closing(sqlite3.connect(unsupported)) as conn, conn:
        conn.execute("UPDATE meta SET value='999999' WHERE key='schema_version'")
    original = digest(unsupported)
    observe(app, bad, args.out, receipt, 'unsupported', labels=('未写入数据', '原文件已保留'))
    receipt['unsupported'] = check_unsupported(unsupported, original, broken)
    uninstall(fresh)
    check('after-clean-uninstall', None)
    save(prefs, BEFORE)
    prior = setup('legacy-clean', False)
    view('legacy', native=False, wake=True, export=True)
    view('legacy-reopen', native=False)
    check('before-upgrade', BEFORE)
    with closing(win32file.CreateFile(str(app), wc.GENERIC_READ, wc.FILE_SHARE_READ, None,
                                      wc.OPEN_EXISTING, 0, None)):
        code = install(args.setup, args.sha256, expected=32)
    require(inventory(app, OLD_APP, '2.2.0') == prior, 'Locked upgrade altered previous installation')
    receipt['steps'].append(dict(step='locked-upgrade', exit=code))
    view('after-lock', native=False)
    check('recovered', BEFORE)
    setup('in-place', True)
    check('before-first-native-launch', BEFORE)
    view('upgraded', '61,728', '总览', 'UTC', '设置', wake=True)
    check('after-first-native-launch', BEFORE)
    if not args.desktop_sync:
        sync_cli(args.cli, env, work)
    else:
        print('Select claude in the Overview source ranking. In Status, check claude / all dates,'
              ' sync, wait for completion, then return to Overview.', flush=True)
    print('Clear filters and apply. Open Settings, set 30 s, choose English and dark mode, then return. Verify 954,224 Tokens.', flush=True)
    view('changed', '954,224', 'Overview', 'All time', 'Settings')
    check('after-sync', AFTER, True)
    view('native-reopen', '954,224', 'Overview', 'All time', 'Settings')
    restored = setup('rollback-in-place', False, '/UPDATE')
    check('before-legacy-read', AFTER, True)
    view('rollback', native=False, wake=True, export=True)
    view('rollback-reopen', native=False)
    check('legacy-read', AFTER, True)
    uninstall(restored)
    check('after-rollback-uninstall', AFTER, True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--audit-only', action='store_true', help='verify inputs only; never run a test binary')
    mode.add_argument('--isolated-guest', action='store_true', help='attest disposable offline OS, empty credentials')
    parser.add_argument('--out', type=Path, help='new guest evidence directory')
    for key in ('setup', 'old', 'workload', 'cli'):
        parser.add_argument('--' + key, required=True, type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--payload-sha256', required=True)
    parser.add_argument('--desktop-sync', action='store_true', help='use CLI for the separate reference only')
    args = parser.parse_args()
    proof = audit(args)
    if args.audit_only:
        print(json.dumps({'audit_only': True, **proof}, indent=2))
    else:
        guest()
        require(args.out and not args.out.resolve().is_relative_to(args.workload), 'Need external --out')
        args.out = args.out.resolve()
        args.out.mkdir(parents=True, exist_ok=False)
        proof['completed'] = False
        try:
            with TemporaryDirectory(dir=args.out) as temp:
                exercise(args, proof, Path(temp))
            proof['completed'] = True
        finally:
            save(args.out / 'receipt.json', proof)
