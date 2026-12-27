"""Check #87 via real window controls and the sealed edge database."""
import json
from contextlib import closing
import sqlite3

import win32con as wc
import win32gui as gui

from first_window import change_one_token, launch, require
from scope_window import ScopeWindow, main


def recent(args, env, db, receipt):
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 30_000,
                                                       'filter': {'timezone': 'UTC'}}), encoding='utf8')
    with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True)) as con:
        # The middle pages are independent, tied Codex sessions with one known event each.
        tied = con.execute("SELECT session_id, event_key FROM usage_event WHERE event_key LIKE 'codex:tied:%' "
                           "GROUP BY session_id HAVING count(*)=1 ORDER BY session_id").fetchall()
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Full selection', '3,028', '会话')
        win.click('会话')
        win.see('Activity and directory', '最近会话', '63 个会话 · 3,028 Token')
        win.click('最近会话')
        def page(number, count, step):
            nodes = win.see(step, f'第 {number} 页 · {count} 个会话',
                            absent=['上一页'] if number == 1 else ['下一页'] if number == 4 else [])
            names = [n['name'] for n in nodes if n['role'] == 'ControlType.Button'
                     and n['name'].startswith('打开最近会话 ')]
            require(len(names) == count, 'Wrong page size')
            return names
        first = page(1, 20, 'First twenty')
        win.click('下一页')
        second = page(2, 20, 'Second twenty')
        win.capture(1280, 'dark', 'page-two')
        def center(label):
            n, = [n for n in win.snapshot() if n['name'] == label]
            return gui.ScreenToClient(win.hwnd, (round(n['x']), round(n['y'])))
        # Tab from the next-page button through thirteen rows, including offscreen ones.
        for _ in range(13):
            win.press(wc.VK_TAB)
        target = second[12]
        win.see('Keyboard reached row 33', target)
        before = center(target)
        require(0 < before[1] < win.size()[1], 'Keyboard did not reveal target')
        expected, = [key for sid, key in tied if f'codex:{sid} · ' in target]
        win.press(wc.VK_RETURN)
        win.see('Exact member outside top ten', '返回最近会话', '1 条成员记录 · 第 1 / 1 页', contains=[expected])
        win.press(wc.VK_ESCAPE)
        require(page(2, 20, 'Restored page') == second and center(target) == before, 'Lost page or position')
        win.capture(1280, 'dark', 'restored')
        win.press(wc.VK_SPACE)
        win.see('Same invoking row after return', '返回最近会话', contains=[expected])
        win.click('返回最近会话')
        require(page(2, 20, 'Button restores page') == second, 'Back button lost the second page')
        win.click('下一页')
        third = page(3, 20, 'Third twenty')
        win.click('下一页')
        last = page(4, 3, 'Final three')
        identities = [name.split(' · ')[1] for name in first + second + third + last]
        require(len(set(identities)) == 63, 'Directory skipped or repeated an identity')
        require([k for k in identities if k in {'codex:' + sid for sid, _ in tied}] ==
                ['codex:' + sid for sid, _ in tied], 'Tied sessions out of order')
        win.click('上一页')
        require(page(3, 20, 'Previous page') == third, 'Wrong previous boundary')
        change_one_token(db, 1)
        win.click('上一页')
        win.see('Stale cursor rejected', '从第一页重新读取', absent=[*third, *second])
        win.capture(1280, 'dark', 'stale')
        win.click('从第一页重新读取')
        page(1, 20, 'Safe restart')
        win.click('下一页')
        reopened = page(2, 20, 'New generation')
        win.click(reopened[0])
        member_key, = [key for sid, key in tied if f'codex:{sid} · ' in reopened[0]]
        win.see('Member before external commit', '返回最近会话', contains=[member_key])
        change_one_token(db, -1)
        win.press(wc.VK_ESCAPE)
        win.see('Return rejects stale second page before the next timer', '从第一页重新读取',
                absent=[*reopened, '第 2 页 · 20 个会话', '返回最近会话'], timeout=5)
        win.click('从第一页重新读取')
        require(page(1, 20, 'Restart after stale member return') == first, 'First page did not recover')
        win.click('下一页')
        require(page(2, 20, 'Before automatic check') == second, 'Second page did not recover')
        change_one_token(db, 1)
        win.see('Automatic check on the second page rejects stale data', '从第一页重新读取',
                absent=[*second, '第 1 页 · 20 个会话'], timeout=42)
        change_one_token(db, -1)
        win.click('从第一页重新读取')
        page(1, 20, 'User accepts automatic invalidation')
        win.click('今天')
        win.see('Empty date clears old rows', '当前范围内没有会话。', absent=[*second, '下一页', '上一页'])
        win.click('全部')
        win.resize(720)
        page(1, 20, 'Scope resets position')
        win.click('English')
        win.click('Light mode')
        win.see('Narrow English directory', 'Recent sessions', 'Page 1 · 20 sessions')
        win.capture(720, 'light', 'recent')
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(recent, __doc__))
