"""Check #85 on the sealed edge DB, without activating or switching desktops."""
import json

import win32con as wc

from first_window import change_one_token, launch, require
from insights_window import reveal
from scope_window import ScopeWindow, main


def drill(args, env, db, receipt):
    prefs = db.parent / 'desktop.json'
    dates = {'timezone': 'America/New_York', 'since': '2026-11-01', 'until': '2026-11-01'}
    profile = {'range_preset': 'custom', 'window': 'all', 'auto_refresh_ms': 0, 'filter': dates}
    prefs.write_text(json.dumps(profile), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Restored report day', '3,014', '92', '用量记录')
        win.click('用量记录')
        total = '3,014 Token · 92 条记录 · 63 个会话'
        exact = '130 Token · 1 条记录 · 1 个会话'
        hour = '17 Token · 5 条记录 · 4 个会话'
        codex = '8 Token · 3 条记录 · 2 个会话'
        earlier = '时段 · 2026-11-01 01:00 -04:00'
        later = '时段 · 2026-11-01 01:00 -05:00'
        undo = '撤销钻取'
        trend = '趋势与排行'
        win.see('Record controls', total, trend, '活动日历', absent=[undo])
        win.click(trend)
        win.see('Separate repeated local hours', total, earlier, later, 'Token · 按模型')
        win.capture(1280, 'dark', 'drill-hours')
        # The last metric/split control precedes the first local hour in Tab order.
        win.click('按来源')
        win.see('By source', 'Token · 按来源', earlier)
        win.press(wc.VK_TAB)
        win.press(wc.VK_TAB)
        win.press(wc.VK_RETURN)
        win.see('Keyboard selects first 01:00', exact, undo, '展开记录 1 · codex · gpt-5 · 130 Token · $0.125')
        change_one_token(db, 1)
        win.click('刷新')
        changed = '131 Token · 1 条记录 · 1 个会话'
        win.see('Refresh sees a new commit inside the same hour', changed, undo, absent=[exact])
        change_one_token(db, -1)
        win.click('刷新')
        win.see('Original commit values restored', exact, undo, absent=[changed])
        win.click(undo)
        win.see('Undo to named metric and hour', total, earlier, 'Token · 按来源')
        win.press(wc.VK_TAB)
        win.press(wc.VK_SPACE)
        win.see('Tab from returned focus selects second 01:00', hour, undo)
        win.click(trend)
        win.see('Five-event period', '来源 · codex', 'Token · 按来源')
        win.click('记录数')
        win.see('Counts by source', '记录数 · 按来源', '来源 · codex')
        # The selected hour is no longer an actionable sub-period. The next
        # tab stop after the split selector is the first ranked source.
        win.click('按来源')
        win.press(wc.VK_TAB)
        win.press(wc.VK_RETURN)
        win.see('Keyboard intersects hour with ranked source', codex, undo, absent=[total, exact])
        win.click(trend)
        controls = win.see('Child controls', '记录数 · 按来源', '估算费用', '按模型')
        # Queue changes without waiting on an intervening chart read. An earlier
        # completion must never replace the final rendering or its drill target.
        for control in ('按模型', 'Token', '按来源', '估算费用', '按模型'):
            win.click(control, controls)
        win.see('Latest chart wins', codex, '估算费用 · 按模型', '模型 · bounds',
                contains=['未计价', '0/3'], absent=['记录数 · 按来源', 'Token · 按模型'])
        win.capture(1280, 'dark', 'drill-intersection')
        win.click(undo)
        win.see('Restore source chart', hour, '记录数 · 按来源', '来源 · codex')
        win.press(wc.VK_RETURN)
        win.see('Enter follows restored source focus', codex, undo)
        win.click(undo)
        win.see('Back one level', hour, '记录数 · 按来源')
        win.click(undo)
        win.see('Back to original report', total, later, 'Token · 按来源', absent=[undo])
        win.click('活动日历')
        date = '日期 · 2026-11-01 · 92 条记录 · 3,014 Token'
        win.see('Short date strip', date)
        win.click(date)
        win.see('Calendar intersects report', total, undo, '下一页')
        win.click(undo)
        win.see('Calendar restored', total, date, absent=[undo])
        win.press(wc.VK_SPACE)
        win.see('Space follows restored day focus', total, undo, '下一页')
        win.click('全部')
        win.see('New report clears temporary drill', '3,028 Token · 96 条记录 · 63 个会话', absent=[undo])
        win.click('活动日历')
        win.see('Long calendar has 365 covered days', '较早', contains=['覆盖日期 · ', '338–365 / 365'])
        win.click('较早')
        win.see('Earlier dates remain bounded', '较晚', contains=['310–337 / 365'])
        win.resize(720)
        win.click(trend)
        win.see('Narrow time chart', 'Token · 按模型')
        rank = '模型 · ties'
        win.click(rank, reveal(win, rank))
        ties = '2,860 Token · 79 条记录 · 55 个会话'
        win.see('Narrow rank opens records', ties, '下一页')
        win.click('下一页')
        win.see('Page inside drill', ties, '第 2 / 4 页 · 21–40 / 79')
        win.click(undo)
        win.see('Narrow ranking and scroll restored', rank, absent=[undo])
        win.capture(720, 'dark', 'drill-rank')
        win.press(wc.VK_RETURN)
        win.see('Keyboard returns to the same 79 events', ties)
        win.click('总览')
        win.see('Global report untouched', '3,028', '96', absent=[ties, undo])
        win.close()
    saved = json.loads(prefs.read_bytes())
    require(saved['range_preset'] == 'all' and not saved['filter'].get('model')
            and not saved['filter'].get('source'), 'Temporary chart selections escaped to preferences')
    profile['filter'] = dict(dates, model='fixture-absent')
    prefs.write_text(json.dumps(profile), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.see('Empty selection startup', '用量记录')
        win.click('用量记录')
        win.see('No false drill targets', '没有符合筛选条件的记录。', absent=[undo, '下一页', rank, date])
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(drill, __doc__))
