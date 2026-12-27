"""Exercise #91 with synthetic cache and empty credential roots on a non-input desktop."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
import traceback

import win32api
import win32con as wc
import win32gui as gui

from first_window import USER, change_one_token, check_exe, launch, prepare, require, until
from scope_window import ScopeWindow, assert_private, private_desktop


ADDRESS = 'synthetic-' + 'private' * 9 + '@example.invalid'
SECOND = 'independent@example.invalid'


def seed(cache):
    cache.parent.mkdir(exist_ok=True)
    metrics = [
        {'label': 'Session', 'remaining_percent': 67, 'used_percent': 33,
         'resets_at': '2026-12-02T02:00:00+08:00'},
        {'label': 'Weekly', 'remaining_percent': 41, 'used_percent': 59,
         'remaining_label': '41% (41 / 100 credits)', 'resets_at': '2026-12-02T06:00:00'},
        {'label': 'Additional', 'remaining_percent': 0, 'used_percent': 100,
         'remaining_label': '0 credits'},
    ]
    report = {'outputs': [
        {'provider': 'Codex', 'plan': 'Plus', 'email': ADDRESS, 'metrics': metrics},
        {'provider': 'Grok Build', 'plan': 'Pro', 'email': SECOND, 'metrics': []},
    ], 'diagnostics': [{'provider': 'Claude', 'message': 'untrusted ' + SECOND}]}
    data = json.dumps({'fetched_at': int(time.time()), 'report': report}).encode()
    cache.write_bytes(data)
    return data


class QuotaWindow(ScopeWindow):
    def __init__(self, pid, env, out, receipt):
        super().__init__(pid, env, out, receipt)
        self.query = self.query.replace("'IsEnabled','IsOffscreen'", "'IsEnabled','IsOffscreen','HelpText'")
        self.query = self.query.replace('$cache.Push()', '''
$cache.Add([System.Windows.Automation.ValuePattern]::ValueProperty)
$cache.Push()''').replace('name=$c.Name;', '''name=$c.Name; description=$c.HelpText;
    value=$node.GetCachedPropertyValue([System.Windows.Automation.ValuePattern]::ValueProperty, $true) -as [string];
    left=$c.BoundingRectangle.Left; right=$c.BoundingRectangle.Right;''')

    @contextmanager
    def observer(self):
        # Avoid spawning PowerShell repeatedly across two 30-second refresh periods.
        # Each request still takes a new UIA snapshot and verifies the owner PID.
        # A replaced subtree can return an unavailable cached PID. Discard the
        # entire frame, never accept its text. A different owner is still fatal.
        query = self.query.replace('$c = $node.Cached', '''
    $c = $node.Cached
    if ($c.ProcessId -isnot [int] -or $c.ProcessId -eq 0) {
        throw [System.Windows.Automation.ElementNotAvailableException]::new()
    }''')
        script = """
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
while ([Console]::ReadLine() -eq 'snapshot') {
    try {
        $json = & {
""" + query + """
        }
        [Console]::WriteLine($json)
    } catch [System.Windows.Automation.ElementNotAvailableException] {
        [Console]::WriteLine('null')
    }
}
"""
        with ThreadPoolExecutor(max_workers=1) as reader, subprocess.Popen(
            [self.ps, '-NoProfile', '-NonInteractive', '-Command', script],
            cwd=self.env['USERPROFILE'], env=self.env, creationflags=subprocess.CREATE_NO_WINDOW,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        ) as process:
            self.observer_process = process
            self.reader = reader
            try:
                yield
            finally:
                process.kill()
                process.wait()

    def snapshot(self):
        def current():
            require(self.owned(), 'Lost target before UIA inspection')
            process = self.observer_process
            process.stdin.write(b'snapshot\n')
            process.stdin.flush()
            line = self.reader.submit(process.stdout.readline).result(timeout=8)
            require(line, 'UIA observer exited')
            nodes = json.loads(line)
            if nodes is None:
                self.receipt['discarded_frames'] = self.receipt.get('discarded_frames', 0) + 1
            return nodes
        return until('No complete UIA snapshot', current, timeout=8)

    def inspect(self, step, *expected, revealed=False, focus=None, timeout=10):
        def matches():
            nodes = self.snapshot()
            visible = [node for node in nodes if not node['offscreen']]
            names = {node['name'] for node in visible}
            if not all(value in names for value in expected):
                return False
            raw = json.dumps(nodes)
            require('independent' not in raw, 'Second account or diagnostic disclosed an address')
            if not revealed:
                require('synthetic-' not in raw and 'example.invalid' not in raw, 'Leaked address')
            else:
                if ADDRESS not in names:
                    return False
                origin = gui.ClientToScreen(self.hwnd, (0, 0))[0]
                for node in visible:
                    if any(part in (node['name'] or '') for part in ('synthetic-', 'private', 'example.invalid')):
                        require(origin <= node['left'] < node['right'] <= origin + self.size()[0],
                                'Address exceeds client width')
            if focus:
                button, = [n for n in visible if n['name'] == focus and n['role'] == 'ControlType.Button']
                require(button['focusable'], 'Email action not keyboard accessible')
                # This lane is not proof of foreground focus. Keep negative observations.
                self.receipt['focus'][step] = button['focused']
            return nodes

        nodes = until(step, matches, timeout)
        self.check()
        proof = {'step': step, 'revealed': revealed, 'node_count': len(nodes)}
        if not revealed:
            proof['uia'] = nodes
        self.receipt['steps'].append(proof)


@contextmanager
def observed_window(args, env, receipt):
    with launch(args.exe, env) as pid:
        win = QuotaWindow(pid, env, args.out, receipt)
        with win.observer():
            yield win


def exercise(args, env, db, receipt):
    cache = db.parent / 'cache' / 'subscription-usage.json'
    (db.parent / 'desktop.json').write_text(json.dumps({
        'range_preset': 'all', 'window': 'all', 'auto_refresh_ms': 30_000, 'filter': {'source': 'codex'},
    }), encoding='utf-8')
    with observed_window(args, env, receipt) as win:
        win.resize(720)
        win.inspect('overview', '3,016', '额度')
        change_one_token(db, 1)
        win.inspect('automatic statistics refresh', '3,017', timeout=42)
        change_one_token(db, -1)
        win.click('刷新')
        win.inspect('statistics refresh', '3,016')
        require(not cache.exists(), 'Quota cache created before visiting Quota')
        original = seed(cache)
        win.click('额度')
        win.inspect('first cache hit', '已读取缓存', '显示邮箱 · Codex', '67%')
        # A wrongly scheduled re-read would replace this panel or repair this file.
        cache.write_bytes(b'{')
        win.click('同步')
        win.inspect('sync does not query quota', '再次同步', '已读取缓存', '67%')
        require(cache.read_bytes() == b'{', 'Sync started a quota request')
        cache.write_bytes(original)
        for english, mode in [(False, 'dark'), (True, 'light')]:
            if english:
                win.click('English')
                win.inspect('locale', 'Light mode')
                win.click('Light mode')
            show = 'Show email · Codex' if english else '显示邮箱 · Codex'
            hide = 'Hide email · Codex' if english else '隐藏邮箱 · Codex'
            win.inspect(mode + ' cache', show, 'Cached' if english else '已读取缓存',
                        '67%', '41% (41 / 100 credits)', '0 credits', '2026-12-01 18:00:00 UTC',
                        '2026-12-02T06:00:00 (' + ('time zone unspecified' if english else '未注明时区') + ')',
                        'No quota windows reported.' if english else '提供方未返回额度窗口。')
            win.click(show)
            win.inspect(mode + ' click', hide, revealed=True, focus=hide)
            win.press(wc.VK_SPACE)
            win.inspect(mode + ' Space', show, focus=show)
            win.press(wc.VK_RETURN)
            win.inspect(mode + ' Enter', hide, revealed=True, focus=hide)
            win.press(wc.VK_SPACE)
            win.inspect(mode + ' masked', show, focus=show)
            for width in (720, 1280, 1600):
                win.resize(width)
                win.capture(width, mode, 'quota')
            win.resize(720)
        win.click(show)
        win.inspect('before leaving', hide, revealed=True)
        win.click('Overview')
        win.inspect('away', '3,016')
        change_one_token(db, 1)
        win.inspect('automatic refresh resumed', '3,017', timeout=42)
        win.click('Quota')
        win.inspect('return masked', show)
        require(cache.read_bytes() == original, 'Fresh cache rewritten')
        win.click('Refresh')
        win.inspect('refresh without credentials', 'No credentials found.', 'Live check')
        report = json.loads(cache.read_text(encoding='utf-8'))['report']
        require(report == {'outputs': [], 'diagnostics': []}, 'Nonempty result from empty homes')
        win.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'db', 'out'):
        parser.add_argument('--' + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument('--desktop', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        return private_desktop()
    assert_private(args.desktop)
    require(not args.out.is_relative_to(args.db.parent), 'Output inside fixture')
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'lane': 'private-desktop', 'windows': sys.getwindowsversion().build,
               'launches': [], 'steps': [], 'images': [], 'focus': {}}
    try:
        check_exe(args.exe)
        require(USER.SetThreadDpiAwarenessContext(-4), 'No per-monitor DPI support')
        with TemporaryDirectory(prefix='llmusage-quota-') as root:
            env, db = prepare(args, Path(root), receipt)
            home = Path(root) / 'empty-home'
            home.mkdir()
            env.update(HOME=str(home), USERPROFILE=str(home), LLMUSAGE_PRICING_REFRESH='off')
            for key in ('CODEX_HOME', 'GROK_HOME', 'KIMI_CODE_HOME', 'XDG_DATA_HOME'):
                env[key] = str(home / key)
            anchor = gui.CreateWindow('STATIC', '', 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                exercise(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt['passed'] = True
    except Exception as error:
        # Exception messages can contain UIA names while the address is visible.
        receipt['error_type'] = type(error).__name__
        receipt['trace'] = [[Path(frame.filename).name, frame.lineno, frame.name]
                            for frame in traceback.extract_tb(error.__traceback__)]
        raise
    finally:
        (args.out / 'receipt.json').write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + '\n',
                                               encoding='utf-8')
    return 0


if __name__ == '__main__':
    sys.exit(main())
