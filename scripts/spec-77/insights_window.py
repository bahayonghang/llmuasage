"""Verify the #83 summary, elapsed-time trend and global rankings in a private desktop."""
import json

import win32con as wc
import win32gui as gui

from first_window import launch, require
from scope_window import ScopeWindow, main


def reveal(win, name):
    for _ in range(10):
        items = win.snapshot()
        for item in items:
            if item['name'] != name or item['offscreen']:
                continue
            x, y = gui.ScreenToClient(win.hwnd, (round(item['x']), round(item['y'])))
            w, h = win.size()
            # UIA exposes the unclipped bounds, including rows behind the sheet padding.
            if 0 < x < w and .3 * h < y < .92 * h:
                return items
        win.scroll(-3)
    raise RuntimeError(f'Cannot bring {name} into view')


def overview(args, env, db, receipt):
    for language, mode, width in [('zh', 'dark', 1280), ('en', 'light', 720)]:
        zh = language == 'zh'
        profile = {'theme': mode, 'locale': language, 'range_preset': 'custom', 'window': 'all',
                   'auto_refresh_ms': 0, 'filter': {'timezone': 'America/New_York',
                   'since': '2026-11-01', 'until': '2026-11-01'}}
        (db.parent / 'desktop.json').write_text(json.dumps(profile), encoding='utf8')
        with launch(args.exe, env) as pid:
            win = ScopeWindow(pid, env, args.out, receipt)
            win.resize(width)
            win.see('Summary available', '3,014', '92', contains=['$0.375', 'America/New_York'])
            win.capture(width, mode)
            win.see('Summary on 25-hour New York day', '3,014', '3 / 92', '63', '2,931', '34',
                    '42', '6', '1.41%', contains=['$0.375', 'America/New_York'], absent=['3,028'])
            trend = 'Token 趋势' if zh else 'Token trend'
            # The expensive panels may appear after the totals; scroll within
            # the content region, not the fixed header or navigation rail.
            win.scroll(-4)
            win.see('Reachable trend', trend)
            win.click(trend, reveal(win, trend))
            win.press(wc.VK_HOME)
            win.see('First interval', trend, contains=['-04:00'])
            win.press(wc.VK_RIGHT)
            token_label = 'Token · ' if zh else 'Tokens · '
            win.see('First occurrence of local 01:00', trend,
                    contains=['01:00 -04:00', token_label + '130 '])
            win.press(wc.VK_RIGHT)
            win.see('Second occurrence of local 01:00', trend,
                    contains=['01:00 -05:00', token_label + '17 '])
            win.press(wc.VK_END)
            win.see('Final interval', trend, contains=['-05:00', '23:00'])
            win.press(wc.VK_LEFT)
            win.see('Empty interval is not a measured zero', '缺口 · 无记录' if zh else 'Gap · No records')
            win.capture(width, mode, 'trend')
            rank = '筛选来源 · codex' if zh else 'Filter source · codex'
            clear = '清除来源 · codex' if zh else 'Clear source · codex'
            win.click(rank, reveal(win, rank))
            win.see('Rank updates applied global source', clear, absent=[rank])
            win.click(clear, reveal(win, clear))
            win.see('Rank clears applied source', rank, absent=[clear])
            win.scroll(30)
            win.see('Unfiltered total restored', '3,014', '3 / 92', '全部来源' if zh else 'All sources')
            win.close()
        saved = json.loads((db.parent / 'desktop.json').read_bytes())
        require(not saved['filter'].get('source') and saved['filter']['since'] == '2026-11-01',
                'Rank lost the original custom range')


if __name__ == '__main__':
    raise SystemExit(main(overview, __doc__))
