"""Verify scoped status distributions and preservation of synthetic legacy history."""
import json

from first_window import launch, until
from scope_window import ScopeWindow, main


def reports(args, env, db, receipt):
    env['LLMUSAGE_PRICING_REFRESH'] = 'off'
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                                            'filter': {'timezone': 'UTC'}}), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Whole synthetic database', '3,028', '运行状态')
        win.click('运行状态')
        win.see('Accounting disclosure', '同步中心', '诊断', '趋势', '主机', '模型', '项目', '来源',
                '费用明细', '立即同步', contains=['旧口径来源', '历史'])
        win.click('来源')
        win.see('All sources independently accessible', 'codex', 'claude', 'omp', 'opencode',
                contains=['3,016 Token', '9 Token', '2 Token', '1 Token'])
        win.click('项目')
        win.see('Project selection', '筛选项目 · North')
        win.click('筛选项目 · North')
        win.see('Intersect with project', '清除项目 · North', contains=['north', '3,019 Token'])
        win.click('主机')
        nodes = win.see('Available host filters', contains=['筛选主机 · '])
        host = next(n['name'] for n in nodes if n['name'].startswith('筛选主机 · '))
        win.click(host, nodes)
        win.see('Apply host without clearing project', host.replace('筛选', '清除'),
                contains=['north', '主机: local'])
        win.click('总览')
        win.see('Global selection follows page navigation', '3,019', '94')
        win.click('运行状态')
        win.see('Original section restored', host.replace('筛选', '清除'))
        win.click(host.replace('筛选', '清除'))
        win.see('Remove only host', host, contains=['north'])
        win.click('项目')
        win.see('Remove remaining dimension', '清除项目 · North')
        win.click('清除项目 · North')
        win.see('Restore projects', '筛选项目 · North')
        win.click('模型')
        win.see('Model totals', 'ties', 'gpt-5', 'bounds', 'legacy', contains=['2,860 Token', '139 Token'])
        win.capture(1280, 'dark', 'models')
        win.click('费用明细')
        win.see('Cost lines retain partial pricing', 'codex · gpt-5', contains=['$0.125', '未计价'])
        win.capture(1280, 'dark', 'costs')
        win.click('诊断')
        # Inspect only in memory. Never save local file-system paths to evidence.
        until('Runtime location unavailable',
              lambda: {'运行位置', '最近失败或中断', '文件诊断'} <= {n['name'] for n in win.snapshot()})
        win.click('总览')
        win.see('Original summary', '3,028', '96')
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(reports, __doc__))
