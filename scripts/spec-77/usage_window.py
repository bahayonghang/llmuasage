"""Drive #89 aggregation, incompatible combinations and keyboard recovery on Windows."""
import json

import win32con as wc

from first_window import launch, require
from scope_window import ScopeWindow, main


def usage(args, env, db, receipt):
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                                            'filter': {'timezone': 'UTC'}}), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Initial scope', '用量分析', '3,028')
        win.click('用量分析')
        metric = '指标 · 归因费用 · USD'
        group = '分组 · 来源'
        win.see('Known costs and price coverage', metric, group, '粒度 · 按日',
                contains=['$0.375', '已计价 3 / 96', 'codex · $0.125'])
        win.capture(1280, 'dark', 'cost')
        win.click(group)
        nodes = win.see('Grouping picker', '来源', 'Token 类型', '取消')
        require(any(n['role'] == 'ControlType.ListItem' and n['name'] == '来源' and n['selected']
                    for n in nodes), 'Source not selected')
        win.press(wc.VK_END)
        win.press(wc.VK_RETURN)
        win.see('Incompatible metric is not a zero', '分组 · Token 类型', '改用 Token 总量',
                contains=['按 Token 类型分组仅支持'], absent=['3,028'])
        win.click('改用 Token 总量')
        tokens = '指标 · Token 总量'
        win.see('Supported token components', tokens, contains=['缓存读取 · 42', '推理输出单列'])
        win.press(wc.VK_DOWN)
        win.see('Focus returns to the metric trigger', '调用次数', '取消')
        win.press(wc.VK_ESCAPE)
        win.see('Dismiss leaves the metric intact', tokens, absent=['取消'])
        win.click('分组 · Token 类型')
        win.see('Change dimension', '模型', '取消')
        win.click('模型')
        win.see('All events in model ranking', '3,028', '分组 · 模型', contains=['ties · 2,860'])
        win.click('粒度 · 按日')
        win.see('Granularity picker', '按周', '按月')
        win.click('按月')
        win.see('Monthly buckets and long labels', '粒度 · 按月', '3,028',
                contains=['2026-11', 'long-' + 'model-name-' * 12])
        win.click('English')
        win.click('Light mode')
        win.resize(720)
        win.see('Localized picker values', 'Group by · Model', 'Granularity · Monthly', 'Metric · Total tokens')
        win.capture(720, 'light', 'controls')
        win.scroll(-5)
        win.see('Narrow results', '3,028', contains=['ties · 2,860'])
        win.capture(720, 'light', 'ranking')
        win.scroll(30)
        controls = win.snapshot()
        for name in ('Today', '7 days', '30 days', 'All'):
            win.click(name, controls)
        win.see('Last change wins', '3,028', contains=['All time', 'ties · 2,860'])
        win.click('Today')
        win.click('Overview')
        win.click('All')
        win.see('Late responses cannot replace overview', '3,028', '96', absent=['Group by · Model'])
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(usage, __doc__))
