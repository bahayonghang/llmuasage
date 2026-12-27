"""Exercise #88 normalized facts, isolated failures and tab selection on a private desktop."""
import json
import sqlite3
from contextlib import closing

import win32con as wc

from first_window import launch, require
from scope_window import ScopeWindow, main


TOOL = 'read-' + '模型-model-' * 10


def add_facts(db):
    # Two normalized turns, one linked event with two sibling calls. Keep all
    # accounting and session records in the temporary edge copy unchanged.
    with closing(sqlite3.connect(db)) as con, con:
        con.execute('''INSERT INTO usage_turn(turn_key, source, session_id, source_path_hash, project_hash,
            primary_model, started_at, category, has_edits, retries, one_shot, call_count, input_tokens,
            cache_read_tokens, cache_creation_tokens, output_tokens, reasoning_output_tokens,
            total_tokens, created_at)
            SELECT 'turn:' || event_key, source, session_id, 'fixture', project_hash, model, event_at,
            'coding', 1, 0, 1, 1, input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
            reasoning_output_tokens, total_tokens, event_at FROM usage_event
            WHERE event_key IN ('codex:exact','codex:tied:00:00')''')
        for kind in ('read', 'edit'):
            con.execute('''INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source,
                session_id, source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind,
                input_fingerprint, safe_preview, created_at)
                SELECT ?, 'turn:' || event_key, event_key, source, session_id, 'fixture', project_hash,
                model, event_at, ?, ?, 'fixture', 'sample.txt', event_at FROM usage_event
                WHERE event_key = 'codex:exact' ''', (kind, TOOL if kind == 'read' else 'edit', kind))
        con.execute("UPDATE usage_tool_call SET tool_name=CAST(X'80' AS TEXT) WHERE tool_kind='read'")


def selected(nodes, title):
    require(any(n['role'] == 'ControlType.TabItem' and n['name'] == title and n['selected'] is True
                for n in nodes), f'Expected selected tab: {title}')


def behavior(args, env, db, receipt):
    add_facts(db)
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                                            'filter': {'timezone': 'UTC'}}), encoding='utf8')
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Independent core totals before entry', '3,028', '行为分析', absent=['活动分类'])
        win.click('行为分析')
        activity = '活动分类 · 已观测'
        failed = '工具使用 · 读取失败'
        tools = '工具使用 · 来源证据有限'
        selected(win.see('Activity stays readable when tools fail', activity, failed,
                         contains=['185 Token', '3 / 96']), activity)
        win.click(failed)
        win.see('Only the failed section offers retry', '重试 · 工具使用', activity)
        win.capture(1280, 'dark', 'failure')
        with closing(sqlite3.connect(db)) as con, con:
            con.execute("UPDATE usage_tool_call SET tool_name=? WHERE tool_kind='read'", (TOOL,))
        win.click('重试 · 工具使用')
        selected(win.see('Retry after external repair', tools, activity, '50.00%',
                         contains=[TOOL, '$0.0625', '$0.25'], absent=[failed]), tools)
        win.capture(1280, 'dark', 'tools')
        win.click(activity)
        selected(win.see('Back to recorded activity', activity, contains=['185 Token']), activity)
        win.press(wc.VK_TAB)
        win.press(wc.VK_RETURN)
        selected(win.see('Keyboard selects tools', tools, contains=[TOOL]), tools)
        win.press(wc.VK_TAB)
        win.press(wc.VK_SPACE)
        suggestions = '优化建议 · 已观测'
        selected(win.see('Read-only suggestions', suggestions, contains=['只读分析']), suggestions)
        win.click('English')
        win.click('Light mode')
        win.resize(720)
        win.click('Tools · Limited source evidence')
        win.see('Unabridged localized tool name', contains=[TOOL, 'Some or all records'])
        win.capture(720, 'light', 'tools')
        low = 'Compare · Low sample'
        win.click(low)
        selected(win.see('Low sample warning', low, contains=['fewer than 20 calls']), low)
        win.press(wc.VK_END)
        win.capture(720, 'light', 'compare')
        win.click('Today')
        win.click('All')
        win.click('Overview')
        win.see('Leave while replacing the selection', '3,028', '96', absent=[low])
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(behavior, __doc__))
