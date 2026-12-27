"""Drive the five native #84 pages using a fresh copy of the sealed edge DB."""
import json
import runpy
import sqlite3
from contextlib import closing
from datetime import datetime
from pathlib import Path

import win32con as wc

from first_window import change_one_token, launch, require
from scope_window import ScopeWindow, main


def ordered_events():
    path = Path(__file__).resolve().parents[2] / 'tests/fixtures/spec-69-accounting.py'
    events = [item for _, item in runpy.run_path(str(path))['make_events']()]
    return sorted(events, key=lambda e: (datetime.fromisoformat(e['event_at']), e['event_key']), reverse=True)


def verify_rows(win, page, events):
    start = (page - 1) * 20
    end = min(page * 20, len(events))
    names = set()
    for _ in range(15):
        current = win.snapshot()
        names.update(n['name'] for n in current if n['role'] == 'ControlType.Button'
                     and n['name'].startswith('展开记录 '))
        if len(names) >= end - start:
            break
        win.scroll(-3)
    require(len(names) == end - start, f'Unexpected page {page} row count: {len(names)}')
    for index in range(start, end):
        event = events[index]
        prefix = f"展开记录 {index + 1} · {event['source']} · {event['model']} · {event['total_tokens']} Token"
        require(sum(name.startswith(prefix) for name in names) == 1, f'Unexpected record at {index + 1}')
    win.receipt.setdefault('page_rows', []).append(len(names))


def records(args, env, db, receipt):
    events = ordered_events()
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                                            'filter': {'timezone': 'UTC'}}), encoding='utf8')
    with closing(sqlite3.connect(db)) as lock, launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(720)
        win.see('Usage records tab is available', '用量记录', '3,028')
        win.click('用量记录')
        total = '3,028 Token · 96 条记录 · 63 个会话'
        first = '展开记录 1 · codex · bounds · 8 Token · 未计价'
        win.see('Scope subtotal and first record', total, first, absent=['上一页'])
        win.capture(720, 'dark', 'records')
        win.click(first)
        opened = first.replace('展开', '收起')
        win.see('Local row on demand', opened, '事件 ID · codex:boundary:3', '未留存原文。')
        win.press(wc.VK_RETURN)
        win.see('Enter collapses', first, absent=['事件 ID · codex:boundary:3'])
        win.press(wc.VK_SPACE)
        win.see('Space expands', opened, '事件 ID · codex:boundary:3')
        win.press(wc.VK_SPACE)
        win.see('Space collapses', first, absent=['事件 ID · codex:boundary:3'])
        for page in range(1, 6):
            if page == 2:
                lock.execute('BEGIN IMMEDIATE')
            if page > 1:
                win.click('下一页')
            status = f'第 {page} / 5 页 · {20 * page - 19}–{min(96, 20 * page)} / 96'
            win.see(status, total, status, absent=['下一页'] if page == 5 else [])
            if page == 2:
                # Once bootstrapped, a WAL writer must not block historical reads.
                lock.rollback()
            verify_rows(win, page, events)
        win.capture(720, 'dark', 'last')
        change_one_token(db, 1)
        win.click('上一页')
        win.see('Stale historical cursor requires explicit restart', '重新加载第一页')
        win.click('重新加载第一页')
        win.see('Replacement page is current', '3,029 Token · 96 条记录 · 63 个会话', first,
                absent=[total, '上一页'])
        win.click('总览')
        win.see('Overview reads same commit', '3,029', '96')
        win.close()
    with closing(sqlite3.connect(db)) as lock:
        lock.execute('BEGIN IMMEDIATE')
        with launch(args.exe, env) as pid:
            win = ScopeWindow(pid, env, args.out, receipt)
            win.see('Blocked bootstrap', '数据库正忙。请在写入完成后刷新。')
            win.click('用量记录')
            win.see('Records query fails independently', '重试', contains=['数据库正忙'])
            lock.rollback()
            win.click('重试')
            win.see('Retry loads a complete page', '3,029 Token · 96 条记录 · 63 个会话', first)
            win.close()


if __name__ == '__main__':
    raise SystemExit(main(records, __doc__))
