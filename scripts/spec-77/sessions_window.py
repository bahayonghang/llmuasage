"""Inspect #86 session activity and canonical member records on the private desktop."""
import json

import win32con as wc
import win32gui as gui

from first_window import change_one_token, launch, require
from scope_window import ScopeWindow, main


def reveal(win, prefix, direction=-1):
    # Ignore clipped controls. Only dispatch messages to the verified private HWND.
    width, height = win.size()
    for _ in range(40):
        nodes = win.snapshot()
        for node in nodes:
            if (node['role'] != 'ControlType.Button' or node['offscreen']
                    or not node['name'].startswith(prefix)):
                continue
            x, y = gui.ScreenToClient(win.hwnd, (round(node['x']), round(node['y'])))
            if 0 < x < width and .36 * height < y < .94 * height:
                win.see('Reveal ' + prefix, node['name'])
                return node['name']
        win.scroll(direction)
    raise RuntimeError('Cannot reveal ' + prefix)


def sessions(args, env, db, receipt):
    (db.parent / 'desktop.json').write_text(json.dumps({
        'range_preset': 'custom', 'auto_refresh_ms': 0,
        'filter': {'since': '2026-11-01', 'until': '2026-11-02', 'timezone': 'UTC'},
    }), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Overview opens before Sessions', '会话', '3,028')
        win.click('会话')
        total = '63 个会话 · 3,028 Token'
        fee = '已知费用 $0.375 · 部分计价 · 已计价 3/96'
        win.see('Whole selection and latest active date', total, fee,
                '缓存读取 42 Token · 1.4%', '2026-11-02 · Token · 14')
        win.capture(1280, 'dark', 'sessions')
        win.click('记录')
        win.see('Daily event counts', '2026-11-02 · 记录 · 4')
        win.click('去重会话')
        win.see('Daily distinct keys', '2026-11-02 · 去重会话 · 2')
        win.press(wc.VK_TAB)
        win.press(wc.VK_HOME)
        win.see('Keyboard first day includes both cross-day keys', '2026-11-01 · 去重会话 · 63')
        win.press(wc.VK_RIGHT)
        win.see('Keyboard next day', '2026-11-02 · 去重会话 · 2')
        first = reveal(win, '打开会话 1 · codex · ')
        require('1,375 Token · 0 分钟 · 未计价 · 已计价 0/25' in first, 'Wrong token leader')
        win.click(first)
        back = '返回会话排行'
        win.see('Tied member identities, first page', back, '25 条成员记录 · 第 1 / 2 页',
                '下一页', contains=['codex:tied:00:24'])
        win.click('下一页')
        win.see('Five remaining tied events', '25 条成员记录 · 第 2 / 2 页', '上一页',
                absent=['下一页'], contains=[f'codex:tied:00:0{i}' for i in range(5)])
        win.capture(1280, 'dark', 'members')
        win.click(back)
        win.see('Back to exact token row', first, absent=[back])
        # This checks the actual keyed invoker, not Windows foreground ownership.
        win.press(wc.VK_RETURN)
        win.see('Enter on restored invoker reopens the same session', '25 条成员记录 · 第 1 / 2 页')
        win.press(wc.VK_ESCAPE)
        win.see('Escape restores the token ranking', first)
        win.click(reveal(win, '估算费用', 1))
        partial = reveal(win, '打开会话 2 · codex · Shared')
        require('135 Token · 0 分钟 · $0.125 · 部分计价 · 已计价 1/2' in partial,
                'Wrong partial price or coverage')
        win.click(partial)
        win.see('No same-id Claude member', back, '2 条成员记录 · 第 1 / 1 页',
                contains=['codex:exact', 'codex:second-hour'])
        require(not any('claude:same-id' in n['name'] for n in win.snapshot()), 'Cross-source leak')
        win.press(wc.VK_RETURN)
        win.see('Keyboard back to selected cost row', partial)
        win.press(wc.VK_SPACE)
        win.see('Space restored exactly the cost row', back, '2 条成员记录 · 第 1 / 1 页')
        win.click(back)
        win.click(reveal(win, '活跃分钟', 1))
        active = reveal(win, '打开会话 1 · codex · ')
        require('4 Token · 10 分钟' in active, 'Wrong active-minute leader')
        win.click(active)
        win.see('Duration drill', '4 条成员记录 · 第 1 / 1 页',
                contains=[f'codex:cross:{i}' for i in range(4)])
        win.click(back)
        win.see('Original duration order', active)
        win.capture(1280, 'dark', 'ranking')
        win.click(reveal(win, '每周活动'))
        win.press(wc.VK_END)
        win.see('Weekly final hour', '周日 23:00 · 0 Token · 0 条记录')
        for _ in range(13):
            win.press(wc.VK_LEFT)
        win.see('Sunday bucket includes all ties', '周日 10:00 · 2,860 Token · 79 条记录')
        win.capture(1280, 'dark', 'weekly')
        win.click(reveal(win, '打开会话 1 · codex · ', 1))
        win.see('Members before filter change', back)
        win.click('全部')
        win.see('Changing range drops member state', total, absent=[back], contains=['全部时间'])
        win.resize(720)
        win.click('English')
        win.click('Light mode')
        win.see('Narrow light English activity', '63 sessions · 3,028 tokens', 'Daily activity')
        win.capture(720, 'light', 'sessions')
        row = reveal(win, 'Open session 1 · codex · ')
        change_one_token(db, 1)
        win.click(row)
        win.see('Changed database refuses a stale member drill', 'Reload sessions',
                absent=['Back to session ranking'])
        win.click('Reload sessions')
        win.see('Reconciled new revision', '63 sessions · 3,029 tokens')
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(sessions, __doc__))
