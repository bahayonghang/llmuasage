"""Exercise the Release window in a private, non-input Windows desktop.

Uses the same sealed fixture, process containment and prerequisites as first_window.py.
Never switches desktops, injects global input, or changes display settings. This tests
real controls and UIA, NOT foreground focus, Mica, installation or frame budgets.
"""
import argparse
from contextlib import closing
import ctypes
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import traceback
from tempfile import TemporaryDirectory
from uuid import uuid4

import win32api
import win32con as wc
import win32event
import win32gui as gui
import win32process

from first_window import (USER, Window, change_one_token, check_exe, launch,
                          prepare, require, until, windows)


def private_desktop():
    name = 'llmusage-' + uuid4().hex
    create = USER.CreateDesktopW
    create.restype = ctypes.c_void_p
    create.argtypes = (ctypes.c_wchar_p, ctypes.c_void_p, ctypes.c_void_p,
                       ctypes.c_uint, ctypes.c_uint, ctypes.c_void_p)
    desktop = create(name, None, None, 0, 0x01ff, None)
    if not desktop:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        start = win32process.STARTUPINFO()
        start.lpDesktop = name
        cmd = subprocess.list2cmdline([sys.executable, '-B', *sys.argv, '--desktop', name])
        process, thread, _, _ = win32process.CreateProcess(
            sys.executable, cmd, None, None, False, wc.CREATE_NO_WINDOW, None, None, start)
        thread.Close()
        try:
            win32event.WaitForSingleObject(process, win32event.INFINITE)
            return win32process.GetExitCodeProcess(process)
        finally:
            process.Close()
    finally:
        USER.CloseDesktop(ctypes.c_void_p(desktop))


def assert_private(name):
    USER.GetThreadDesktop.restype = ctypes.c_void_p
    desktop = USER.GetThreadDesktop(win32api.GetCurrentThreadId())
    actual = ctypes.create_unicode_buffer(256)
    needed = ctypes.c_uint()
    require(USER.GetUserObjectInformationW(ctypes.c_void_p(desktop), 2, actual,
                                           ctypes.sizeof(actual), ctypes.byref(needed))
            and actual.value == name and name.startswith('llmusage-'), 'Wrong test desktop')


class ScopeWindow(Window):
    def __init__(self, pid, env, out, receipt):
        super().__init__(pid, env, out, receipt, interactive=False)
        self.query = self.query.replace('name=$c.Name;', '''name=$c.Name;
            x=$c.BoundingRectangle.X + $c.BoundingRectangle.Width / 2;
            y=$c.BoundingRectangle.Y + $c.BoundingRectangle.Height / 2;''')

    def check(self):
        try:
            super().check()
        except RuntimeError:
            self.receipt['owned_windows'] = [
                [hwnd, gui.GetClassName(hwnd), gui.GetWindowText(hwnd), gui.GetWindowRect(hwnd)]
                for hwnd in windows(self.app.pid)]
            raise

    def see(self, step, *required, absent=(), contains=(), timeout=10):
        proof = {'step': step}
        self.receipt['steps'].append(proof)

        def expected():
            nodes = self.snapshot()
            proof['uia'] = nodes
            names = {n['name'] for n in nodes if not n['offscreen']}
            return (all(x in names for x in required) and not names.intersection(absent)
                    and all(any(part in name for name in names) for part in contains))

        until(f'{step}: expected {required}, containing {contains}, excluded {absent}', expected, timeout)
        self.check()
        return proof['uia']

    def press(self, vk):
        # Only the verified private desktop and owned HWND. Never synthesize
        # global key state, attach to another queue, or change system focus.
        self.check()
        self.receipt.setdefault('keys', []).append(vk)
        bits = 1 | (win32api.MapVirtualKey(vk, 0) << 16)
        gui.PostMessage(self.hwnd, wc.WM_KEYDOWN, vk, bits)
        gui.PostMessage(self.hwnd, wc.WM_KEYUP, vk, bits | 0xC0000000)

    def scroll(self, notches, x=.65, y=.78):
        self.check()
        width, height = self.size()
        point = round(x * width), round(y * height)
        require(0 <= point[0] < width and 0 <= point[1] < height, 'Not in target client')
        gui.PostMessage(self.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(*point))
        screen = gui.ClientToScreen(self.hwnd, point)
        gui.PostMessage(self.hwnd, wc.WM_MOUSEWHEEL, win32api.MAKELONG(0, (notches * 120) & 65535),
                        win32api.MAKELONG(*screen))

    def click(self, name, nodes=None):
        self.check()
        self.post_click(name, nodes or self.snapshot())

    def english_theme(self, theme='Light'):
        # Settings show every choice in place, so one Back leaves them.
        category = 'Appearance & Typography'
        self.click('设置')
        self.see('settings', 'English')
        self.click('English')
        self.see('English settings', category)
        self.click(category)
        self.see('appearance settings', theme)
        self.click(theme)
        self.click('Back')

    def post_click(self, name, nodes):
        def named(node):
            label = node['name'] or ''
            return label == name or label.startswith(name + ' · Ctrl+')
        node, = [n for n in nodes if named(n) and n['enabled'] and not n['offscreen']
                 and n['role'] in ('ControlType.Button', 'ControlType.TabItem',
                                   'ControlType.RadioButton', 'ControlType.ListItem')]
        x, y = gui.ScreenToClient(self.hwnd, (round(node['x']), round(node['y'])))
        w, h = self.size()
        require(self.owned() and 0 <= x < w and 0 <= y < h, 'Control left the target client')
        pos = win32api.MAKELONG(x, y)
        for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                           (wc.WM_LBUTTONUP, 0)]:
            gui.PostMessage(self.hwnd, msg, state, pos)


def exercise(args, env, db, receipt):
    prefs = db.parent / 'desktop.json'
    prefs.write_text(json.dumps({'range_preset': 'custom', 'window': 'all', 'auto_refresh_ms': 0,
                                 'filter': {'timezone': 'America/New_York', 'since': '2026-11-01',
                                            'until': '2026-11-01'}, 'unknown': 9007199254740993}),
                     encoding='utf-8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(720)
        win.see('25-hour custom date restored', '3,014', '92', '时区 · America/New_York', absent=['3,028'])
        win.capture(720, 'dark')
        win.click('筛选')
        win.see('Draft starts from the applied selection', '应用', '清除筛选', '来源 · 不限',
                '模型 · 不限', '主机 · 不限', '项目 · 不限', '开始日期 · 2026-11-01')
        win.click('清除筛选')
        win.see('Reset date bounds and explicit time zone', '报告时区 · local',
                absent=['报告时区 · America/New_York', '开始日期 · 2026-11-01', '结束日期 · 2026-11-01'])
        win.click('设置')
        win.see('Refresh choices', '30 秒')
        win.click('30 秒')
        win.click('返回')
        win.click('应用')
        win.see('Cleared all dimensions', '3,028', '全部来源', '全部时间', absent=['3,014'])
        nodes = win.snapshot()
        for name in ('滚动 24 小时', '7 天', '今天', '30 天', '全部'):
            win.click(name, nodes)
        win.see('Last of five range changes', '3,028', '全部时间', '96', absent=['3,014'])
        change_one_token(db, 1)
        win.see('Automatic refresh after event and bucket change', '3,029', absent=['3,028'], timeout=42)
        change_one_token(db, -1)
        win.click('刷新')
        win.see('Restored input', '3,028', absent=['3,029'])
        win.close()
    saved = json.loads(prefs.read_text(encoding='utf-8'))
    require(saved['unknown'] == 9007199254740993 and saved['range_preset'] == 'all'
            and saved['auto_refresh_ms'] == 30_000
            and not saved['filter'], 'Transient cutoff, uncleared filter or lost preferences')
    with closing(sqlite3.connect(db)) as lock:
        lock.execute('BEGIN IMMEDIATE')
        with launch(args.exe, env) as pid:
            win = ScopeWindow(pid, env, args.out, receipt)
            win.see('Writer contention', '数据库正忙。请在写入完成后刷新。', absent=['3,028'])
            lock.rollback()
            win.click('刷新')
            win.see('Recovery and persisted range', '3,028', '全部时间')
            win.close()


def main(scenario=exercise, description=__doc__):
    parser = argparse.ArgumentParser(description=description)
    for key in ('exe', 'db', 'out'):
        parser.add_argument('--' + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument('--desktop', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if status and (args.out / 'receipt.json').exists():
            print(json.loads((args.out / 'receipt.json').read_text(encoding='utf-8')).get('error'))
        return status
    require(not args.out.is_relative_to(args.db.parent), 'Output inside fixture')
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'windows': sys.getwindowsversion().build,
               'lane': 'private-desktop', 'launches': [], 'steps': [], 'images': []}
    try:
        assert_private(args.desktop)
        check_exe(args.exe)
        require(USER.SetThreadDpiAwarenessContext(-4), 'No per-monitor DPI support')
        with TemporaryDirectory(prefix='llmusage-scope-') as root:
            env, db = prepare(args, Path(root), receipt)
            # Provide a top-level window for EnumWindows even without Explorer.
            anchor = gui.CreateWindow('STATIC', '', 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                scenario(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt['passed'] = True
    except Exception as error:
        receipt['error'] = f'{type(error).__name__}: {error}'
        receipt['trace'] = [[Path(frame.filename).name, frame.lineno, frame.name]
                            for frame in traceback.extract_tb(error.__traceback__)]
        raise
    finally:
        (args.out / 'receipt.json').write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + '\n',
                                               encoding='utf-8')
    return 0


if __name__ == '__main__':
    sys.exit(main())
