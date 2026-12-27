"""Exercise #90 on a private Win11 desktop; not a foreground #95 comparison."""
from contextlib import closing, contextmanager
import ctypes
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import sqlite3
from time import perf_counter, sleep

from PIL import Image
import win32api
import win32con as wc
import win32gui as gui

from first_window import GET_BITS, USER, launch, require, until
from scope_window import ScopeWindow, main


def shard(env, i, at):
    folder = Path(env['CODEX_HOME']) / 'sessions' / f'{i:05d}'
    folder.mkdir(parents=True)
    row = {'type': 'event_msg', 'timestamp': at.isoformat().replace('+00:00', 'Z'),
           'payload': {'type': 'token_count', 'info': {'last_token_usage': {
               'input_tokens': 10, 'output_tokens': 3, 'total_tokens': 13}}}}
    (folder / 'rollout-usage.jsonl').write_text(json.dumps(row) + '\n', encoding='utf8')


def checkpoint(db, receipt, label, idle=True):
    with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True)) as con:
        events, tokens, cursors, complete, locks = con.execute('''
            SELECT COUNT(*), COALESCE(SUM(total_tokens),0),
                   (SELECT COUNT(*) FROM source_cursor),
                   (SELECT COUNT(*) FROM source_cursor WHERE offset=file_size AND offset>0),
                   (SELECT COUNT(*) FROM worker_lock) FROM usage_event''').fetchone()
    receipt.setdefault('commits', {})[label] = [events, tokens, cursors, complete, locks]
    require(events == cursors == complete and tokens == events * 13, 'Partial or duplicate shard')
    require(locks == (0 if idle else 1), 'Unexpected worker lock state')
    return events


@contextmanager
def pixels(win):
    # Only this process's private window. Reuse the bitmap across samples.
    w, h = win.size()
    dc = gui.GetWindowDC(win.hwnd)
    target = gui.CreateCompatibleDC(dc)
    bitmap = gui.CreateCompatibleBitmap(dc, w, h)
    old = gui.SelectObject(target, bitmap)
    buf = ctypes.create_string_buffer(w * h * 4)
    try:
        def read():
            require(win.owned() and USER.PrintWindow(win.hwnd, target, 3), 'Window frame lost')
            require(GET_BITS(int(bitmap), len(buf), buf) == len(buf), 'Expected 32-bit bitmap')
            return Image.frombuffer('RGBA', (w, h), buf, 'raw', 'RGBA', 0, 1)
        yield read
    finally:
        gui.SelectObject(target, old)
        gui.DeleteObject(bitmap)
        gui.DeleteDC(target)
        gui.ReleaseDC(win.hwnd, dc)


def xy(win, nodes, role, name):
    items = [n for n in nodes if n['name'] == name and n['role'] == 'ControlType.' + role and not n['offscreen']]
    require(items, f'No target for {name}')
    node = min(items, key=lambda n: n['y'])
    return gui.ScreenToClient(win.hwnd, (round(node['x']), round(node['y'])))


def calibrate(win, frame):
    refs = {}
    for button, tokens in [('7 天', '13'), ('30 天', '26')]:
        win.click(button)
        nodes = win.see('Calibrate ' + button, tokens, 'Token 总量', '再次同步')
        x, y = xy(win, nodes, 'Button', button)
        tx, ty = xy(win, nodes, 'Text', tokens)
        # Include the checkmark and label, not just the hover wash. The content
        # probe covers the full 2-digit total at the fixed 125% DPI.
        boxes = [(x - 28, y - 13, x + 28, y + 13), (tx - 38, ty - 33, tx + 38, ty + 33)]
        win.capture(1280, 'dark', 'reference-' + button.split()[0])
        shot = frame()
        refs[button] = (boxes, [shot.crop(b).tobytes() for b in boxes])
        win.receipt.setdefault('boxes', {})[button] = boxes
    win.click('全部')
    win.see('Restore unbounded sync', '全部时间', '26')
    return refs


def measure(win, frame, refs, targets):
    timings = win.receipt['during_sync_ms'] = []
    for button in ['7 天', '30 天'] * 10:
        boxes, expected = refs[button]
        x, y = targets[button]
        point = win32api.MAKELONG(x, y)
        require(win.owned(), 'Window owner changed')
        require(frame().crop(boxes[0]).tobytes() != expected[0], 'Selection already active')
        sample = {'target': button}
        timings.append(sample)
        start = perf_counter()
        for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON), (wc.WM_LBUTTONUP, 0)]:
            gui.PostMessage(win.hwnd, msg, state, point)
        while True:
            image = frame()
            delta = (perf_counter() - start) * 1000
            if image.crop(boxes[0]).tobytes() == expected[0]:
                sample.setdefault('feedback', round(delta, 3))
                if image.crop(boxes[1]).tobytes() == expected[1]:
                    sample['content'] = round(delta, 3)
                    break
            if delta > 5000:
                win.capture(1280, 'dark', 'unexpected')
                raise TimeoutError(f'Incorrect selection or total: {button}')
            sleep(.002)
    win.receipt['p95_ms'] = {k: sorted(row[k] for row in timings)[18] for k in ('feedback', 'content')}


def status(args, env, db, receipt):
    # Discard only the runner's disposable copy. A completely new profile is
    # required to exercise interrupted first-import provenance and real cursors.
    db.unlink()
    env['LLMUSAGE_PRICING_REFRESH'] = 'off'
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                  'filter': {'timezone': 'UTC', 'source': 'codex'}}), encoding='utf8')
    day = datetime.now(timezone.utc).replace(hour=0, minute=0, second=0, microsecond=0)
    receipt['fixture_day'] = day.isoformat()
    shard(env, 0, day - timedelta(days=1))
    shard(env, 1, day - timedelta(days=12))
    count = 5600
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('No automatic import', '同步', '运行状态', contains=['没有符合筛选条件的记录'])
        win.click('同步')
        win.see('Toolbar starts real import', '再次同步', '26')
        require(checkpoint(db, receipt, 'seed') == 2, 'Seed mismatch')
        with pixels(win) as frame:
            refs = calibrate(win, frame)
            for i in range(2, count):
                shard(env, i, day - timedelta(days=60) + timedelta(seconds=i))
            win.click('运行状态')
            win.see('Center and toolbar share the last job', '立即同步', '再次同步',
                    contains=['同步完成', 'codex · 不限天数'])
            win.click('立即同步')
            progress = win.see('Import progress', '取消同步', '取消', contains=['正在同步 · codex'])
            win.capture(1280, 'dark', 'sync')
            win.click('总览', progress)
            nodes = win.see('Navigate while importing', '取消', '7 天', '30 天')
            targets = {b: xy(win, nodes, 'Button', b) for b in refs}
            # The preceding selection's checkmark takes extra horizontal space.
            # Both targets remain within their buttons across the two states.
            before = checkpoint(db, receipt, 'before switches', False)
            measure(win, frame, refs, targets)
            after = checkpoint(db, receipt, 'after switches', False)
            require(2 < before < after < count, 'Need sustained nonempty sync across the samples')
        win.click('取消')
        win.see('Cancel preserves the applied view', '继续同步', '26')
        win.click('全部')
        cancelled = checkpoint(db, receipt, 'cancel')
        require(after <= cancelled < count, 'Did not interrupt active import')
        win.see('Committed total only', f'{cancelled * 13:,}', '继续同步')
        win.click('继续同步')
        win.see('Resume before closing', '取消')
        # Discovery and unchanged-file scans hold the lock before any shard commits.
        until('No new commit before close',
              lambda: checkpoint(db, receipt, 'writing', False) > cancelled, timeout=30)
        win.close()
    closed = checkpoint(db, receipt, 'close')
    require(cancelled < closed < count, 'Close did not interrupt a writing worker')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.see('Restart at committed prefix', '同步', f'{closed * 13:,}')
        win.click('同步')
        # The click can return before the restarted worker acquires its lock.
        with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True)) as con:
            until('No new commit after restart',
                  lambda: con.execute('SELECT COUNT(*) FROM usage_event').fetchone()[0] > closed,
                  timeout=60)
        resuming = checkpoint(db, receipt, 'resuming', False)
        require(closed < resuming < count, 'Need active writes before entering sessions')
        win.click('会话')
        # An expired activity snapshot temporarily replaces the inner tabs.
        # The selected navigation tab still identifies the page in that state.
        def selected_during_import():
            nodes = win.snapshot()
            selected = any(n['role'] == 'ControlType.TabItem' and n['name'] == '会话'
                           and n['selected'] and not n['offscreen'] for n in nodes)
            if selected and any(n['name'] == '取消' and not n['offscreen'] for n in nodes):
                return nodes

        nodes = until('Sessions not selected during writes', selected_during_import)
        receipt['steps'].append({'step': 'Open activity during writes', 'uia': nodes})
        win.see('Sync completion refreshes activity without manual reload', '再次同步', '活动与排行',
                f'1 个会话 · {count * 13:,} Token', contains=[f'已计价 0/{count:,}'],
                absent=['重新读取会话'], timeout=100)
        win.capture(1280, 'dark', 'sessions-after-sync')
        require(checkpoint(db, receipt, 'resumed') == count, 'Missing events after restart')
        win.click('总览')
        win.see('Complete without duplicates', '再次同步', f'{count * 13:,}', f'{count:,}')
        win.click('运行状态')
        win.see('Final status', '工作锁可用', contains=['同步完成', f'已存 {count}'])
        win.capture(1280, 'dark', 'completed')
        win.close()
    require(receipt['p95_ms']['feedback'] <= 100, 'Private desktop feedback exceeds 100 ms')


if __name__ == '__main__':
    raise SystemExit(main(status, __doc__))
