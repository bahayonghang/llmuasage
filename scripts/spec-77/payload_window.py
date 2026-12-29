"""#94: test the two extracted NSIS clients in a private desktop. Never run an installer."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory

import psutil
import win32con as wc
import win32gui as gui

from first_window import USER, Window, launch, until
from insights_window import reveal
from package import CLIENT
from package_replay import (AFTER, BEFORE, DB, OLD_APP, audit, check_store,
                            check_unsupported, profile, reference)
from scope_window import ScopeWindow, assert_private, private_desktop
from workload import ROOT, digest, require, save


def unpack(setup, dest, checksum):
    dest.mkdir()
    client = dest / CLIENT
    with client.open('xb') as out:
        subprocess.run(['7z', 'x', '-so', '-r', setup, CLIENT], stdout=out, check=True)
    require(digest(client) == checksum, 'Client digest mismatch')
    return client


def legacy(client, env, out, proof, changed):
    # The renderer is a child of this launch, not an existing browser session.
    require(not any(p.info['name'] == CLIENT for p in psutil.process_iter(['name'])),
            'Old client already running')
    flags = ('--force-renderer-accessibility --disable-background-networking --disable-sync '
             '--disable-component-update --proxy-server=http://127.0.0.1:9 '
             '--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE tauri.localhost"')
    with launch(client, dict(env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=flags), legacy_webview=True) as pid:
        win = Window(pid, env, out, proof, interactive=False)
        query = win.query
        record = {'step': 'legacy-after' if changed else 'legacy-before'}
        proof['steps'].append(record)
        labels = ('954,224', 'Overview', 'Light') if changed else ('61,728', '总览', '深色')

        def displayed():
            related = [p for p in win.app.children(recursive=True) if p.name() == 'msedgewebview2.exe']
            if not any('--type=renderer' in p.cmdline() for p in related):
                return False
            owners = ','.join(map(str, [pid, *(p.pid for p in related)]))
            win.query = query.replace(f'$c.ProcessId -ne {pid}', f'$c.ProcessId -notin @({owners})')
            nodes = win.snapshot()
            names = {node['name'] for node in nodes if not node['offscreen']}
            record['controls'] = len(nodes)
            record['matches'] = [s for s in labels if any(s in name for name in names)]
            return len(record['matches']) == len(labels)

        until('Old client did not render the expected preferences and usage', displayed, timeout=20)
        require(win.owned(), 'Legacy window changed')
        gui.PostMessage(win.hwnd, wc.WM_CLOSE, 0, 0)


def exercise(args, proof, work):
    old = unpack(args.old, work / 'old', OLD_APP)
    new = unpack(args.setup, work / 'new', args.payload_sha256)
    reference(args, proof, work)
    env = profile(args.workload, work / 'roundtrip', True)
    root = Path(env['LLMUSAGE_HOME'])
    db, prefs = root / DB, root / 'desktop.json'
    identity = db.stat().st_ino

    def check(step, changed=False):
        current = check_store(db, identity, proof, changed)
        settings = json.loads(prefs.read_bytes())
        settings['filter'] = {k: v for k, v in settings['filter'].items() if v is not None}
        want = AFTER if changed else BEFORE
        require(all(settings.get(k) == v for k, v in want.items()), 'Preference drift: ' + step)
        proof['checks'].append(dict(step=step, preferences=want, **current))

    save(prefs, BEFORE)
    legacy(old, env, args.out, proof, False)
    check('before')
    with launch(new, env) as pid:
        win = ScopeWindow(pid, env, args.out, proof)
        win.resize(1280)
        win.see('Initial custom range', '61,728', '设置', '总览', contains=['UTC'])
        win.capture(1280, 'light', 'original')
        check('native-read')
        source = '筛选来源 · claude'
        win.click(source, reveal(win, source))
        win.see('Claude only', '清除来源 · claude')
        win.click('运行状态')
        win.see('Check non-rebuild scope', '立即同步', '导入范围 · claude · 不限天数')
        win.click('立即同步')
        win.see('Desktop import', '再次同步', contains=['同步完成', '新增 32768'], timeout=120)
        win.click('总览')
        win.click('筛选')
        win.see('Reset scope', '清除筛选', absent=['30 s', '30 秒'])
        win.click('清除筛选')
        win.click('设置')
        win.click('统计刷新')
        win.click('30 秒')
        win.click('返回')
        win.click('返回')
        win.click('应用')
        win.see('Imported history', '954,224', '全部时间', '55,808', '1,504')
        win.english_theme('Dark')
        win.see('New preferences', '954,224', 'Overview', 'Settings', 'All time')
        win.capture(1280, 'dark', 'imported')
        win.close()
    check('native-write', True)
    with launch(new, env) as pid:
        win = ScopeWindow(pid, env, args.out, proof)
        win.see('Reopened candidate', '954,224', 'Overview', 'Settings', 'All time')
        gui.PostMessage(win.hwnd, wc.WM_SYSCOMMAND, wc.SC_MINIMIZE, 0)
        until('Candidate did not minimize', lambda: gui.IsIconic(win.hwnd))
        with launch(new, env) as duplicate:
            proof['duplicate_pid'] = duplicate
        until('Duplicate launch did not restore the original window', win.owned)
        win.see('Same window after second launch', '954,224', 'Overview', 'Settings')
        win.close()
    check('native-reopen', True)
    legacy(old, env, args.out, proof, True)
    check('legacy-read', True)

    isolated = profile(args.workload, work / 'unsupported', False)
    newer = Path(isolated['LLMUSAGE_HOME']) / DB
    broken = newer.with_name('desktop.json')
    broken.write_bytes(b'{"theme":')
    with closing(sqlite3.connect(newer)) as conn, conn:
        conn.execute("UPDATE meta SET value='999999' WHERE key='schema_version'")
    before = digest(newer)
    with launch(new, isolated) as pid:
        win = ScopeWindow(pid, isolated, args.out, proof)
        win.see('Refuse incompatible store', contains=['未写入数据', '原文件已保留'])
        win.click('设置')
        win.click('外观')
        win.click('主题')
        win.click('浅色')
        win.see('Do not overwrite damaged preferences', '重新读取', contains=['偏好只读'])
        win.close()
    proof['unsupported'] = check_unsupported(newer, before, broken)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('setup', 'old', 'workload', 'cli', 'out'):
        parser.add_argument('--' + option, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--payload-sha256', required=True)
    parser.add_argument('--desktop', help=argparse.SUPPRESS)
    parser.set_defaults(desktop_sync=True)
    args = parser.parse_args()
    if not args.desktop:
        sys.exit(private_desktop())
    assert_private(args.desktop)
    require(not args.out.is_relative_to(ROOT) and not args.out.is_relative_to(args.workload), 'External --out required')
    args.out.mkdir(parents=True, exist_ok=False)
    proof = dict(audit(args), windows=sys.getwindowsversion().build, installed=False,
                 lane='private-desktop', passed=False, steps=[], checks=[], launches=[], images=[])
    try:
        require(USER.SetThreadDpiAwarenessContext(-4), 'Need per-monitor DPI')
        with TemporaryDirectory(dir=args.out) as temp:
            anchor = gui.CreateWindow('STATIC', '', 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                exercise(args, proof, Path(temp))
            finally:
                gui.DestroyWindow(anchor)
        proof['passed'] = True
    except Exception as error:
        proof['error'] = str(error)
        raise
    finally:
        save(args.out / 'receipt.json', proof)
