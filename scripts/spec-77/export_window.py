"""Exercise #92 using only the private process's real Windows common dialogs."""
from contextlib import closing
import csv
import ctypes
from datetime import datetime, timezone
import hashlib
import io
import json
from pathlib import Path
import sqlite3

import win32con as wc
import win32gui as gui
import win32process

from first_window import launch, require, until, windows
from insights_window import reveal
from scope_window import ScopeWindow, main

GOLD = Path(__file__).resolve().parents[2] / 'docs/reports/spec-69/76-native-review/data'


def digest(data):
    return hashlib.sha256(data).hexdigest()


def choose(win, file, *, cancel=False, retry=False, locked=False):
    win.check()
    before = datetime.now(timezone.utc).strftime('%Y%m%d')
    if retry:
        win.click('重试导出' if win.chinese else 'Retry export')
    else:
        win.click('导出 CSV' if win.chinese else 'Export CSV')
    def owned_dialog():
        return [h for h in windows(win.app.pid) if gui.GetClassName(h) == '#32770'
                and gui.GetWindow(h, wc.GW_OWNER) == win.hwnd]
    try:
        dialog, = until('No owned Save As', owned_dialog, timeout=15)
    except TimeoutError:
        win.receipt['windows_on_timeout'] = [
            (gui.GetClassName(h), gui.GetWindow(h, wc.GW_OWNER) == win.hwnd)
            for h in windows(win.app.pid)]
        win.receipt['steps'].append({'step': 'No Save As', 'uia': win.snapshot()})
        raise
    controls = []
    def collect(hwnd, _):
        if gui.GetClassName(hwnd) == 'Edit' and gui.GetDlgCtrlID(hwnd) == 1001:
            controls.append(hwnd)
        return True
    def edit():
        controls.clear()
        gui.EnumChildWindows(dialog, collect, None)
        return controls
    name, = until('Missing file name control', edit)
    require(win.owned() and win32process.GetWindowThreadProcessId(name)[1] == win.app.pid,
            'Unexpected dialog process')
    def suggested():
        buffer = ctypes.create_unicode_buffer(128)
        gui.SendMessageTimeout(name, wc.WM_GETTEXT, len(buffer), ctypes.addressof(buffer), wc.SMTO_ABORTIFHUNG, 2000)
        return buffer.value
    proposed = until('No suggested name', suggested)
    after = datetime.now(timezone.utc).strftime('%Y%m%d')
    require(proposed in {f'llmusage-analytics-{date}.csv' for date in [before, after]}, 'Wrong UTC filename')
    text = ctypes.create_unicode_buffer(str(file.resolve()))
    gui.SendMessageTimeout(name, wc.WM_SETTEXT, 0, ctypes.addressof(text), wc.SMTO_ABORTIFHUNG, 2000)
    require(suggested() == str(file.resolve()), 'Did not select disposable file')
    control = wc.IDCANCEL if cancel else wc.IDOK
    button = gui.GetDlgItem(dialog, control)
    require(button and gui.IsWindowVisible(button), 'Missing dialog action')
    gui.PostMessage(button, wc.BM_CLICK, 0, 0)
    if locked:
        def overwrite():
            return [h for h in windows(win.app.pid) if gui.GetClassName(h) == '#32770'
                    and gui.GetWindow(h, wc.GW_OWNER) == dialog]
        confirm, = until('Missing overwrite confirmation', overwrite)
        buttons = []
        def collect_yes(hwnd, _):
            if gui.GetClassName(hwnd) == 'Button' and gui.IsWindowVisible(hwnd):
                buttons.append((gui.GetDlgCtrlID(hwnd), hwnd))
            return True
        gui.EnumChildWindows(confirm, collect_yes, None)
        yes = [h for control_id, h in buttons if control_id == wc.IDYES]
        if yes:
            gui.PostMessage(yes[0], wc.BM_CLICK, 0, 0)
        else:
            # DirectUI task dialogs expose the affirmative action via TDM_CLICK_BUTTON.
            require(gui.GetWindowText(confirm) in ('Confirm Save As', '确认另存为'),
                    f'Unexpected confirmation: {[i for i, _ in buttons]}')
            gui.PostMessage(confirm, wc.WM_USER + 102, wc.IDYES, 0)
    until('Dialog did not close', lambda: not gui.IsWindow(dialog))
    win.receipt.setdefault('dialogs', []).append({'owner_matches_host': True, 'dialog_class': '#32770',
          'name_control': 1001, 'command': control, 'suggested': proposed, 'target': file.name})
    expected = ('已取消导出' if cancel else 'CSV 已保存') if win.chinese else ('Export cancelled' if cancel else 'CSV saved')
    if locked:
        win.see(file.name, 'Retry export', 'Could not save CSV. Check permissions or choose another location.')
    else:
        win.see(file.name, expected)


def save(win, label, expected=None, *, retry=False):
    path = win.out / (label + '.csv')
    require(not path.exists(), 'Refusing to overwrite output')
    choose(win, path, retry=retry)
    data = path.read_bytes()
    require(data.count(b'\xef\xbb\xbf') == 1 and data.startswith(b'\xef\xbb\xbf'), 'BOM')
    require(b'\n' not in data.replace(b'\r\n', b'') and not data.endswith(b'\r\n'), 'Record terminators')
    rows = list(csv.reader(io.StringIO(data.decode('utf-8-sig'), newline='')))
    require(rows.count([]) == 5, 'Not six sections')
    proof = {'name': label, 'bytes': len(data), 'sha256': digest(data), 'lines': len(rows)}
    win.receipt.setdefault('files', []).append(proof)
    if expected is not None:
        require(data == expected, 'CSV mismatch: ' + label)
    return data, rows


def run(args, env, db, receipt):
    for folder in ('Desktop', 'Documents', 'Downloads', 'Pictures'):
        (Path(env['USERPROFILE']) / folder).mkdir(exist_ok=True)
    full = (GOLD / 'model.csv').read_bytes()
    global_model = (GOLD / 'global-model.csv').read_bytes()
    require(digest(full) == '58a0195ee4057b2dd9df462fe94a5b91a2641440df8532dcd90c89bbc80504a5', 'Old full CSV changed')
    require(digest(global_model) == '79d55dc528c9cfff890727793e592318098c27d96216641ee94c541c320b8a06', 'Old model CSV changed')
    prefs = db.parent / 'desktop.json'
    profile = {'locale': 'en', 'range_preset': 'all', 'window': 'all', 'auto_refresh_ms': 0, 'filter': {'timezone': 'UTC'}}
    prefs.write_text(json.dumps(profile), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.chinese = False
        win.resize(1280)
        win.see('Full export', 'Export CSV', '3,028', '96')
        _, rows = save(win, 'overview', full)
        for row in [['Sessions','63'], ['Requests','96'], ['Token usage','3028'], ['South','0','0'],
                    ['Shared','135','0','0.125'], ['codex:tied-00','1375','0','0'],
                    ['\'=synthetic,"routed"','9','0.25']]:
            require(row in rows, 'Independent mismatch ' + repr(row))
        win.capture(1280, 'dark', 'saved')
        dest = args.out / 'no-file.csv'
        choose(win, dest, cancel=True)
        require(not dest.exists(), 'Cancel created a file')
        choose(win, args.out / 'overview.csv', cancel=True)
        require((args.out / 'overview.csv').read_bytes() == full, 'Cancel changed existing file')
        locked = args.out / 'locked.csv'
        locked.write_bytes(b'original')
        with locked.open('rb'):
            choose(win, locked, locked=True)
        require(locked.read_bytes() == b'original', 'Failed save modified destination')
        save(win, 'retry-write', full, retry=True)
        win.click('Usage records')
        win.see('Records', 'Next page', 'Trend and ranks')
        win.click('Next page')
        win.see('Record page two', contains=['21–40 / 96'])
        save(win, 'records', full)
        win.click('Trend and ranks')
        model = 'Model · gpt-5'
        win.click(model, reveal(win, model))
        win.see('Temporary model', 'Undo drill-down', contains=['139 tokens · 6 records'])
        save(win, 'temporary-model', full)
        win.click('Undo drill-down')
        win.see('Unfiltered', 'By source')
        win.click('By source')
        source = 'Source · codex'
        win.click(source, reveal(win, source))
        win.see('Temporary source', 'Undo drill-down', contains=['3,016 tokens · 91 records'])
        save(win, 'temporary-source', full)
        win.click('Sessions')
        win.see('Sessions', 'Recent sessions', '63 sessions · 3,028 tokens')
        save(win, 'sessions', full)
        win.click('Recent sessions')
        win.see('Directory', 'Next page')
        win.click('Next page')
        nodes = win.see('Directory page two', 'Page 2 · 20 sessions')
        save(win, 'recent', full)
        row = next(n['name'] for n in nodes if n['name'].startswith('Open recent session 21 · '))
        win.click(row)
        win.see('One recent member', 'Back to recent sessions', contains=['1 member records'])
        save(win, 'member', full)
        win.capture(1280, 'dark', 'member')
        win.click('Overview')
        select = 'Filter model · gpt-5'
        win.click(select, reveal(win, select))
        win.see('Global model changes the report', '139', '6', '2', contains=['gpt-5'])
        save(win, 'global-model', global_model)
        win.click('中文')
        win.chinese = True
        win.see('Chinese global model', '139', '导出 CSV')
        save(win, 'global-model-zh')
        win.close()

    profile.update(locale='zh', range_preset='custom', filter={'timezone':'UTC', 'since':'2026-11-01', 'until':'2026-11-01'})
    prefs.write_text(json.dumps(profile), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.chinese = True
        win.resize(1280)
        win.see('Chinese UTC day', '导出 CSV', '3,014', '92')
        day, rows = save(win, 'day-zh')
        require(['请求数','92'] in rows and ['Token 用量','3014'] in rows, 'Chinese report mismatch')
        win.click('用量记录')
        win.see('UTC single day', '趋势与排行')
        win.click('趋势与排行')
        nodes = win.see('UTC hours', contains=['时段 · 2026-11-01 05:00'])
        hour = next(n['name'] for n in nodes if n['name'].startswith('时段 · 2026-11-01 05:00'))
        win.click(hour, reveal(win, hour))
        win.see('Temporary UTC hour', '撤销钻取', contains=['130 Token'])
        save(win, 'hour-zh', day)
        win.click('撤销钻取')
        win.see('Reset to day', '活动日历')
        win.click('活动日历')
        date = '日期 · 2026-11-01 · 92 条记录 · 3,014 Token'
        win.see('Calendar', date)
        win.click(date)
        win.see('Temporary date', '撤销钻取')
        save(win, 'date-zh', day)
        nodes = win.snapshot()
        win.check()
        # Queue the range changes immediately after the request, without a
        # screenshot or a process inspection in between mouse messages.
        for label in ('导出 CSV', '7 天', '今天', '30 天', '全部'):
            win.post_click(label, nodes)
        win.see('Pending report superseded', '导出 CSV', contains=['3,028 Token · 96 条记录'],
                absent=['正在准备 CSV…', 'CSV 已保存', '重试导出', '撤销钻取'])
        win.resize(720)
        win.see('New global scope', contains=['3,028 Token · 96 条记录'])
        save(win, 'all-zh')
        win.capture(720, 'dark', 'chinese')
        # Force a genuine read error in the throwaway store, not in the shared sealed input.
        with closing(sqlite3.connect(db)) as conn:
            conn.execute('ALTER TABLE usage_event RENAME TO unavailable')
            win.click('导出 CSV')
            win.see('Read failure before prompt', '重试导出')
            conn.execute('ALTER TABLE unavailable RENAME TO usage_event')
        save(win, 'recovered-zh', (args.out / 'all-zh.csv').read_bytes(), retry=True)
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(run, __doc__))
