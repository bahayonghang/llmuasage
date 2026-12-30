"""Check GPUI Sessions on a private, non-input desktop using disposable #98 copies."""
import argparse
from contextlib import closing, contextmanager
import json
import msvcrt
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32con as wc
import win32gui as gui

from reading_window import ReadingWindow, opened, outline_edges, visible
from records_window import stress
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save)
from first_window import change_one_token, until


def profile(db, *, enlarged=False, auto_refresh_ms=0, dates=None):
    prefs = dict(locale="zh", theme="dark", backdrop="solid", auto_refresh_ms=auto_refresh_ms,
                 range_preset="all", filter={"timezone": "UTC"})
    if enlarged:
        prefs.update(locale="en", theme="light", text_size=18, ui_scale=150, density="relaxed")
    if dates:
        prefs["range_preset"] = "custom"
        prefs["filter"].update(since=dates[0], until=dates[1])
    save(db.parent / "desktop.json", prefs)


def delay_event_reads(db, iterations):
    # 仅在一次性副本上延长真实查询，保留事件值及 rowid；是否进入加载态仍以 UIA 为准。
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.executescript(f"""
            ALTER TABLE usage_event RENAME TO synthetic_events;
            CREATE VIEW usage_event AS SELECT rowid AS rowid, * FROM synthetic_events
            WHERE (WITH RECURSIVE pause(x) AS (
                VALUES({iterations}) UNION ALL SELECT x-1 FROM pause WHERE x>0
            ) SELECT min(x) FROM pause) = 0;
        """)


def reveal(win, prefix):
    """UIA exposes the original row rectangle, even above and below the viewport."""
    width, height = win.size()
    for _ in range(40):
        nodes = win.snapshot()
        for row in nodes:
            if row["offscreen"] or not row["name"].startswith(prefix):
                continue
            pt = round(row["x"]), round(row["y"])
            x, y = gui.ScreenToClient(win.hwnd, pt)
            if 0 < x < width and .37 * height < y < .94 * height:
                return row["name"], nodes
        win.scroll(-1)
        sleep(.12)
    raise RuntimeError("Missing session row " + prefix)


def check_rows(ids, viewport, prefix):
    nodes = list(ids.values())
    for i in range(6):
        visible(nodes, prefix + str(i), viewport)


def focused_in_view(nodes, key, viewport="reading-sheet"):
    focused = [n for n in nodes if n["focused"]]
    require([n["id"] for n in focused] == [key],
            f"Expected {key}, got {[(n['role'], n['id'], n['name']) for n in focused]}")
    target, = focused
    require(target["enabled"] and target["focusable"] and not target["offscreen"],
            f"Unavailable focus target: {key}")
    visible(nodes, key, viewport)
    if viewport != "reading-sheet":
        visible(nodes, key, "reading-sheet")


def focus_shot(win, name, key, viewport="reading-sheet", *, width=1280, theme="dark"):
    """Check the painted outline as well as the bounds exposed by AccessKit."""
    from PIL import Image

    ids = win.shot(name, width, theme)
    focused_in_view(win.receipt["steps"][-1]["uia"], key, viewport)
    node = ids[key]
    proof = win.receipt["images"][-1]
    with Image.open(win.out / proof["file"]) as image:
        edges = outline_edges(win, image, node)
    proof["focus_edges"] = edges
    ink = (130, 192, 255) if theme == "dark" else (31, 108, 176)
    require(edges == [ink] * 2, f"Missing {theme} focus outline on {key}: {edges}")
    return node


def refreshed_rank(win, name, key, identity, total, theme, timeout=10):
    # 排行与汇总分别返回，焦点和滚动也可能相差一帧。等待新读数，不用按键帮助定位。
    def revealed():
        nodes = win.snapshot()
        ids = {n["id"]: n for n in nodes if n["id"]}
        row = ids.get(key)
        if not row or not row["focused"] or row["value"] != identity:
            return False
        page = ids["sessions-page"]
        return (any(n["name"] == total for n in nodes)
                and abs(row["y"] - page["y"]) + row["height"] / 2 <= page["height"] / 2 + 1)

    try:
        until(f"{name}: {identity} not visible at {key} with {total}", revealed, timeout=timeout)
    finally:
        row = focus_shot(win, name, key, "sessions-page", width=720, theme=theme)
    require(row["value"] == identity and any(n["name"] == total for n in win.receipt["steps"][-1]["uia"]),
            f"{name}: focused session or totals changed before capture")


def changed_rank(args, env, db, receipt):
    profile(db)
    with opened(args, env, receipt, "dark") as win:
        win.click("会话")
        win.see("Token ranking", "活动与排行", contains=["3,028 Token"])
        first, nodes = reveal(win, "打开会话 1 · ")
        win.click(first, nodes)
        win.see("Exact members", "返回会话排行", "下一页", contains=["codex:tied:00:24"])
        ids = win.shot("members", 1280, "dark")
        check_rows(ids, "members-table", "session-event-")
        win.click("下一页")
        win.see("Member tail", "上一页", contains=["codex:tied:00:04"])
        change_one_token(db, 1)
        win.key(wc.VK_ESCAPE)
        nodes = win.see("Reject old ranking on return", "重新读取会话",
                        absent=["返回会话排行", first])
        require(not any(n["name"].startswith("打开会话 ") for n in nodes),
                "A stale rank remained in the automation tree")
        focus_shot(win, "expired", "reload-sessions")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        focused_in_view(win.see("Leave expired ranking"), "applied-scope")
        win.key(wc.VK_TAB)
        focused_in_view(win.see("Return to reload", "重新读取会话"), "reload-sessions")
        win.key(wc.VK_RETURN)
        nodes = win.see("New snapshot", "活动与排行", contains=["3,029 Token", "打开会话 1 · "])
        focused_in_view(nodes, "session-rank-0", "sessions-page")
        focus_shot(win, "reloaded-rank", "session-rank-0", "sessions-page")
        win.key(wc.VK_TAB)
        focused_in_view(win.see("Continue from new ranking"), "session-rank-1", "sessions-page")


def pointer_rank(args, env, db, receipt):
    # 覆盖整个 edge 夹具；限定日期的排行查询不强制使用延时视图上不存在的表索引。
    profile(db, auto_refresh_ms=30_000, dates=("2026-11-01", "2026-11-02"))
    with opened(args, env, receipt, "dark") as win:
        win.layout(720)
        win.click("会话")
        win.see("Token ranking", "63 个会话 · 3,028 Token", contains=["打开会话 1 · "])
        first, nodes = reveal(win, "打开会话 1 · ")
        visible(nodes, "session-rank-0", "sessions-page")
        before = win.shot("pointer-rank", 720, "dark")
        page, last = before["sessions-page"], before["session-rank-9"]
        require(last["y"] - last["height"] / 2 > page["y"] + page["height"] / 2,
                "The tenth row must start below the viewport")
        win.click(first, nodes)
        win.see("Leader's members", "返回会话排行", contains=["codex:tied:00:24"])
        win.click("返回会话排行")
        nodes = win.focus("Pointer return", "session-rank-0", first)
        focused_in_view(nodes, "session-rank-0", "sessions-page")
        restored = next(n for n in nodes if n["id"] == "session-rank-0")
        require(pose(restored) == pose(before["session-rank-0"]), "Pointer return moved rank")

        # Promote nine single-event sessions in their shared half-hour bucket.
        # Let the real statistics timer refresh without moving focus or sending keys.
        with closing(sqlite3.connect(db)) as conn, conn:
            events = conn.execute("""UPDATE usage_event SET input_tokens=input_tokens+1500,
                total_tokens=total_tokens+1500 WHERE event_key BETWEEN
                'codex:tied:01:00' AND 'codex:tied:09:00'""")
            bucket = conn.execute("""UPDATE usage_bucket_30m SET input_tokens=input_tokens+13500,
                total_tokens=total_tokens+13500 WHERE source='codex' AND model='ties'""")
            require(events.rowcount == 9 and bucket.rowcount == 1, "Unexpected tied fixture")

        refreshed_rank(win, "pointer-refreshed", "session-rank-9", "codex:tied-00",
                       "63 个会话 · 16,528 Token", "dark", timeout=45)

        # 只改变榜外会话，等下一次统计定时器。占位期间必须实测滚动回顶，不能把旧帧当成功。
        change_one_token(db, 1)
        delay_event_reads(db, 2_000_000)
        loading = "正在读取会话活动…"
        nodes = win.see("Pointer refresh at top", loading, "正在读取排行…", timeout=45)
        page = next(n for n in nodes if n["id"] == "sessions-page")
        status = next(n for n in nodes if n["name"] == loading)
        require(not any(n["id"].startswith("session-rank-") for n in nodes)
                and abs((status["y"] - status["height"] / 2) - (page["y"] - page["height"] / 2)) <= 1,
                "Did not observe the loading placeholder at the top of the ranking viewport")
        refreshed_rank(win, "pointer-same-rank", "session-rank-9", "codex:tied-00",
                       "63 个会话 · 16,529 Token", "dark")
        win.key(wc.VK_RETURN)
        win.see("Same leader's members", "返回会话排行", contains=["codex:tied:00:24"])


def refresh_activity(win, db, key, delta, total, *readings):
    # Only the disposable copy. Wait for both panels, not a repaint of the old report.
    focused_in_view(win.see("Before refresh: " + key), key, "sessions-page")
    change_one_token(db, delta)
    win.ctrl("R")
    nodes = win.see("After refresh: " + key, f"63 个会话 · {total:,} Token",
                    contains=["打开会话 1 · ", *readings], absent=["返回会话排行"])
    focused_in_view(nodes, key, "sessions-page")
    return {n["id"]: n for n in nodes if n["id"]}


def layout(args, env, db, receipt):
    profile(db)
    with opened(args, env, receipt, "dark") as win:
        win.click("会话")
        win.see("Active report", "每日活动", "每周活动", "活动与排行", "最近会话",
                contains=["打开会话 1 · ", "3,028 Token", "3/96", "UTC"])
        ids = win.shot("activity", 1280, "dark")
        tabs = [ids.get(key, {}) for key in ("session-activity", "session-recent")]
        require([tab.get("role") for tab in tabs] == ["ControlType.TabItem"] * 2
                and [tab["selected"] for tab in tabs] == [True, False],
                "Missing or ambiguous session tabs")
        require(ids["sort-tokens"]["selected"] and not ids["sort-minutes"]["selected"],
                "Token order is not marked")
        require("session-rank-0" in ids and "session-rank-9" in ids, "Wrong rank size")
        win.click("活跃分钟")
        win.see("Duration ranking", contains=["4 Token · 10 分钟"])
        after = win.shot("duration", 1280, "dark")
        for key in ("sort-minutes", "session-rank-0"):
            before_pt = ids[key]["x"], ids[key]["y"]
            after_pt = after[key]["x"], after[key]["y"]
            require(before_pt == after_pt, f"Moved during sorting: {key}")
            x, y = gui.ScreenToClient(win.hwnd, tuple(map(round, after_pt)))
            width, height = win.size()
            require(.05*width < x < .95*width and .36*height < y < .92*height, "Rank clipped")
        require(after["sort-minutes"]["selected"], "Minutes order is not marked")
        check_rows(after, "sessions-page", "session-rank-")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        refreshed = refresh_activity(win, db, "sort-cost", 1, 3029, "4 Token · 10 分钟")
        require(refreshed["sort-minutes"]["selected"] and not refreshed["sort-cost"]["selected"],
                "Refresh activated the focused sort")
        win.key(wc.VK_RETURN)
        nodes = win.see("Cost ranking", contains=["打开会话 1 · ", "$0.25"], absent=["返回会话排行"])
        focused_in_view(nodes, "sort-cost", "sessions-page")
        cost = win.shot("cost", 1280, "dark")
        require(cost["sort-cost"]["selected"] and "$0.25" in cost["session-rank-0"]["name"],
                "Enter did not sort by cost")
        win.key(wc.VK_TAB)
        focused_in_view(win.see("Tab after refresh"), "sort-minutes", "sessions-page")
        win.tab_to("session-week-tab", "sessions-page")
        win.click("每周活动")
        win.see("Weekly", "星期与小时", absent=["日期与读数"])
        refresh_activity(win, db, "session-week-tab", -1, 3028, "星期与小时")
        win.key(wc.VK_TAB)
        win.focus("Keyboard into weekly plot", "session-hours")
        win.key(wc.VK_HOME)
        win.see("Week begins Monday", contains=["周一 00:00 · "])
        win.shot("weekly", 1280, "dark")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("session-day-tab", "sessions-page")
        win.key(wc.VK_RETURN)
        win.click("记录")
        win.see("Daily records", contains=["2026-11-02 · 记录 · "])
        refresh_activity(win, db, "daily-records", 1, 3029, "2026-11-02 · 记录 · ")

        # Promote Shared above the old leader. Enter must still open the same
        # session, not whichever row now occupies its former position.
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("sort-tokens", "sessions-page")
        win.click("按 Token")
        win.see("Token leader", contains=["1,375 Token · 0 分钟"])
        win.tab_to("session-rank-0", "sessions-page")
        change_one_token(db, 1500)
        win.ctrl("R")
        nodes = win.see("Original leader now second", "63 个会话 · 4,529 Token",
                        contains=["1,636 Token · ", "打开会话 2 · "])
        focused_in_view(nodes, "session-rank-1", "sessions-page")
        win.key(wc.VK_RETURN)
        win.see("Original leader's members", "返回会话排行", contains=["codex:tied:00:24"])
        win.key(wc.VK_ESCAPE)
        nodes = win.see("Return to moved leader", contains=["打开会话 2 · "])
        focused_in_view(nodes, "session-rank-1", "sessions-page")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("sort-cost", "sessions-page")
        win.click("估算费用")
        win.see("Pointer cost ranking", contains=["打开会话 1 · ", "$0.25"])
        win.click("最近会话")
        recent = win.shot("recent", 1280, "dark", "第 1 页 · 20 个会话")
        check_rows(recent, "recent-list", "recent-session-")
        require(not recent["recent-prev"]["enabled"] and recent["recent-next"]["enabled"],
                "Wrong pager state")
        win.click("下一页")
        win.see("Next twenty", "第 2 页 · 20 个会话")
        win.click("今天")
        nodes = win.see("Reject cursor across a date change", "从第一页重新读取",
                        absent=["第 2 页 · 20 个会话"])
        focused_in_view(nodes, "today")
        visible(nodes, "reload-sessions", "reading-sheet")
        win.click("从第一页重新读取")
        nodes = win.see("Restart on the new range", "当前范围内没有会话。")
        focused_in_view(nodes, "session-recent")
        require(not any(n["id"].startswith("recent-session-") for n in nodes), "Stale range")
        focus_shot(win, "empty-range", "session-recent")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        focused_in_view(win.see("Leave empty directory"), "session-activity")


def recent_page(win, number, expected):
    rows = expected[(number - 1)*20:number*20]
    nodes = win.see(f"Ordered page {number}", f"第 {number} 页 · {len(rows)} 个会话",
                    contains=[f"打开最近会话 {(number-1)*20 + 1} · "])
    ids = {n["id"]: n for n in nodes if n["id"]}
    names = [n["name"] for n in nodes if n["id"].startswith("recent-session-")]
    require(len(names) == len(rows), f"Wrong page size {number}")
    for index, (name, expected_row) in enumerate(zip(names, rows)):
        ordinal = (number - 1) * 20 + index + 1
        require(name.startswith(f"打开最近会话 {ordinal} · {expected_row['key']} · ")
                and expected_row["last"] in name.replace(".000000000Z", "Z")
                and f" · {expected_row['tokens']:,} Token · " in name,
                f"Incorrect recent session at {ordinal}: {name}")
    require(ids["recent-prev"]["enabled"] == (number > 1)
            and ids["recent-next"]["enabled"] == (number*20 < len(expected)),
            f"Wrong pager state at page {number}")
    return ids


def pose(node):
    return node["name"], node["x"], node["y"]


def retry_recent_move(win, db, first_page, next_key):
    def rows(nodes):
        return [n for n in nodes if n["id"].startswith("recent-session-")]

    def at_bottom():
        ids = {n["id"]: n for n in win.snapshot() if n["id"]}
        view, last = ids["recent-list"], ids["recent-session-19"]
        return last["y"] + last["height"] / 2 <= view["y"] + view["height"] / 2 + 1

    def failed(step):
        nodes = win.see(step, "第 1 页 · 20 个会话", contains=["重试 · 数据库正忙"])
        retry, = [n for n in nodes if n["role"] == "ControlType.Button"
                  and n["name"].startswith("重试 · 数据库正忙")]
        sheet, = [n for n in nodes if n["id"] == "reading-sheet"]
        require(retry["enabled"] and retry["focusable"] and retry["left"] >= sheet["left"]
                and retry["right"] <= sheet["right"]
                and abs(retry["y"] - sheet["y"]) + retry["height"] / 2 <= sheet["height"] / 2 + 1,
                "Recent retry is not available inside the sheet")
        require([n["name"] for n in rows(nodes)] == [n["name"] for n in rows(first_page)],
                "Failed move changed the first page")
        return nodes, retry

    # 只锁临时副本的 SQLite PENDING_BYTE，阻止新连接取得共享读锁。
    # WAL 下写事务不阻塞读；提交 DDL 又会改变常驻观察连接的 data_version。
    with db.open("rb", buffering=0) as lock:
        lock.seek(0x40000000)
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        try:
            win.click("下一页")
            failed("Next page blocked")
            win.scroll(-40)
            until("Scroll to the last session on page one", at_bottom)
            before, retry = failed("Retry from the bottom of page one")
            visible(before, "recent-session-19", "recent-list")
            view, = [n for n in before if n["id"] == "recent-list"]
            first = rows(before)[0]
            require(first["y"] + first["height"] / 2 <= view["y"] - view["height"] / 2,
                    "The old first session is still in view")
            win.click(retry["name"], before)
            # 必须经过新一轮读取，不能把点击前的错误当作第二次失败。
            pending = win.see("Pointer retry in flight", "正在读取最近会话…", absent=[retry["name"]])
            after, retry = failed("Pointer retry blocked again")
            win.capture(1280, "dark", "recent-retry-blocked")
            require([pose(n) for n in rows(after)] == [pose(n) for n in rows(before)],
                    "Failed retry moved the old page")
            focused = [n for n in after if n["focused"]]
            require(focused == [retry], f"Expected focus on Retry, got {[n['id'] for n in focused]}")
            focused_in_view(pending, "session-recent")
        finally:
            msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)

    win.key(wc.VK_RETURN)
    nodes = win.see("Enter retries the same next page", "第 2 页 · 20 个会话",
                    contains=[f"打开最近会话 21 · {next_key} · "], absent=[retry["name"]])
    focused_in_view(nodes, "recent-session-0", "recent-list")
    focus_shot(win, "recent-retry-recovered", "recent-session-0", "recent-list")
    win.click("上一页")
    nodes = win.see("Back to the first page", "第 1 页 · 20 个会话")
    focused_in_view(nodes, "recent-session-0", "recent-list")


def directory(args, env, db, receipt):
    profile(db)
    oracle = args.db.parent / "expected.json"
    manifest = json.loads((args.db.parents[1] / "manifest.json").read_bytes())
    require(digest(oracle) == manifest["sha256"]["edge/expected.json"], "Unsealed directory oracle")
    expected = json.loads(oracle.read_bytes())["all"]["recent"]
    require(len(expected) == len({row["key"] for row in expected}) == 63, "Expected 63 keys")
    with opened(args, env, receipt, "dark") as win:
        win.click("会话")
        win.click("最近会话")
        for number in range(1, 5):
            if number > 1:
                win.click("下一页")
            recent_page(win, number, expected)
            if number in (1, 2):
                index = 12
                ordinal = 20 * (number-1) + index + 1
                key = f"recent-session-{index}"
                if number == 1:
                    reveal(win, f"打开最近会话 {ordinal} · ")
                else:
                    win.tab_to(key, "recent-list")
                before = win.shot(f"row-{ordinal}", 1280, "dark")[key]
                if number == 1:
                    win.click(before["name"])
                else:
                    win.key(wc.VK_RETURN)
                row = expected[ordinal-1]
                nodes = win.see(f"Members at {ordinal}", "返回最近会话", row["key"],
                                contains=row["members"])
                members = [n["name"].split(" · ")[-1] for n in nodes
                           if n["id"].startswith("session-event-")]
                require(members == row["members"], f"Wrong members at {ordinal}: {members}")
                if number == 1:
                    win.click("返回最近会话")
                else:
                    win.key(wc.VK_ESCAPE)
                recent_page(win, number, expected)
                after = win.shot(f"restored-{ordinal}", 1280, "dark")[key]
                require(after["focused"] and pose(before) == pose(after),
                        f"Lost original row at {ordinal}: {pose(before)}, {pose(after)}")
        win.shot("tail", 1280, "dark")
        win.click("上一页")
        recent_page(win, 3, expected)
        change_one_token(db, 1)
        win.click("下一页")
        nodes = win.see("Expired recent cursor", "从第一页重新读取")
        require(not any(n["id"].startswith("recent-session-") for n in nodes), "Stale rows")
        focused_in_view(nodes, "reload-sessions")
        focus_shot(win, "expired-recent", "reload-sessions")
        win.click("从第一页重新读取")
        nodes = win.see("First page after external write", "第 1 页 · 20 个会话",
                        contains=[f"打开最近会话 1 · {expected[0]['key']} · "])
        focused_in_view(nodes, "recent-session-0", "recent-list")
        focus_shot(win, "reloaded-recent", "recent-session-0", "recent-list")
        win.key(wc.VK_TAB)
        focused_in_view(win.see("Continue on first page"), "recent-session-1", "recent-list")
        retry_recent_move(win, db, nodes, expected[20]["key"])

        # Hold only the next read on this disposable copy. The selected tab remains
        # Recent, but deliberately move keyboard focus away before the rows arrive.
        change_one_token(db, -1)
        win.click("下一页")
        win.focus("Second expired cursor", "reload-sessions", "从第一页重新读取")
        delay_event_reads(db, 5_000_000)
        win.press(wc.VK_RETURN)
        loading = "正在读取最近会话…"
        win.focus("Reload in flight", "session-recent", loading)
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
            win.focus("Leave while loading", "session-activity", loading)
        nodes = win.focus("Late first page", "session-activity", "第 1 页 · 20 个会话")
        focused_in_view(nodes, "session-activity")
        visible(nodes, "recent-session-0", "recent-list")


@contextmanager
def open_large(args, env, receipt, theme, tokens):
    with launch(args.exe, env) as pid:
        win = ReadingWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("Initial overview", f"{tokens:,}", timeout=30)
            win.private_input(args.desktop, theme, "solid")
            yield win
            win.close()


def narrow(args, env, db, receipt):
    profile(db, enlarged=True)
    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        win.click("Sessions")
        win.see("Narrow sessions", "Recent sessions", contains=["Open session 1 · "])
        initial = win.shot("narrow", 720, "light")
        page, first = initial["sessions-page"], initial["session-rank-0"]
        require(first["y"] - first["height"] / 2 > page["y"] + page["height"] / 2,
                "The enlarged first row must start below the viewport")
        win.click("Activity and ranking")
        win.tab_to("session-rank-6", "sessions-page")
        before = win.shot("keyboard-rank", 720, "light")["session-rank-6"]
        win.key(wc.VK_RETURN)
        win.see("Keyboard drill", "Back to session ranking", contains=["member record"])
        win.shot("keyboard-members", 720, "light")
        win.key(wc.VK_ESCAPE)
        win.focus("Restore keyboard rank", "session-rank-6", before["name"])
        after = win.shot("keyboard-restored", 720, "light")["session-rank-6"]
        require(pose(before) == pose(after), "Keyboard return moved rank")

        win.click(after["name"])
        win.see("Pointer drill before external write", "Back to session ranking",
                contains=["codex:tied:05:00"])
        change_one_token(db, 1500)
        win.click("Back to session ranking")
        nodes = win.see("Expired enlarged ranking", "Reload sessions",
                        absent=["Back to session ranking", after["name"]])
        focused_in_view(nodes, "reload-sessions")
        win.click("Reload sessions", nodes)
        refreshed_rank(win, "pointer-reloaded", "session-rank-0", "codex:shared",
                       "63 sessions · 4,528 tokens", "light")
        win.click("Recent sessions")
        win.shot("keyboard-recent", 720, "light", "Page 1 · 20 sessions")


def large(args, env, db, receipt):
    root = args.db.parents[1]
    manifest = json.loads((root / "manifest.json").read_bytes())
    name = args.case
    key = f"{name}/llmusage.db"
    require(digest(root / key) == manifest["sha256"][key], "Fixture seal changed")
    db.write_bytes((root / key).read_bytes())
    receipt["input_sha256"] = digest(db)
    require(receipt["input_sha256"] == manifest["sha256"][key], "Input changed")
    expected = manifest["expected"][name]
    ranking = expected["facts"]["duration"]
    tokens = expected["all"]["tokens"]
    # All three larger synthetic datasets have native IDs and uniform timestamps.
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro&immutable=1", uri=True)) as con:
        recent = [dict(key=k, last=t, tokens=s) for k, t, s in con.execute("""
            SELECT source||':'||session_id AS k, MAX(event_at), SUM(total_tokens)
            FROM usage_event GROUP BY k ORDER BY MAX(event_at) DESC, k LIMIT 61""")]
        keys = {}
        for session, _, _ in ranking:
            keys[session] = [r[0] for r in con.execute("""
                SELECT event_key FROM usage_event WHERE source=? AND session_id=?
                ORDER BY event_at DESC, event_key DESC LIMIT 20""", session.split(":", 1))]
    require(len(recent) == 61 and len(keys) == 10 and all(keys.values()), "Invalid large fixture")
    profile(db)
    with open_large(args, env, receipt, "dark", tokens) as win:
        win.click("会话")
        win.see("Token ranking", "活动与排行", "每日活动", "每周活动",
                contains=[f"{tokens:,} Token", "打开会话 10 · "], timeout=30)
        before = win.shot("tokens", 1280, "dark")
        check_rows(before, "sessions-page", "session-rank-")
        win.click("活跃分钟")
        first = ranking[0]
        win.see("Duration ranking", contains=[f"{first[2]:,} Token · {first[1]:,} 分钟",
                "打开会话 10 · "], timeout=30)
        after = win.shot("duration", 1280, "dark")
        for key in ("sort-minutes", "session-rank-0"):
            require(pose(before[key])[1:] == pose(after[key])[1:], f"Moved during sort: {key}")
        for i, (session, minutes, total) in enumerate(ranking):
            label, nodes = reveal(win, f"打开会话 {i+1} · ")
            require(f" · {total:,} Token · {minutes:,} 分钟 · " in label, f"Rank {i+1} totals")
            win.click(label, nodes)
            nodes = win.see(f"Exact members at {i+1}", "返回会话排行", session,
                            contains=keys[session][:1])
            found = [n["name"].split(" · ")[-1] for n in nodes
                     if n["id"].startswith("session-event-")]
            require(found == keys[session], f"Members at rank {i+1}")
            if name == "wide" and i == 0:
                before_names = win.shot("members-start", 1280, "dark")
                win.key(wc.VK_END)
                after_names = win.shot("members-end", 1280, "dark")
                # UIA rescales off-monitor rectangles at negative coordinates.
                # Check a real move, the clamped end, then an exact return.
                start = before_names["session-event-0"]
                end = after_names["session-event-0"]
                win.key(wc.VK_RIGHT)
                beyond = win.shot("members-clamped", 1280, "dark")["session-event-0"]
                win.key(wc.VK_HOME)
                reset = win.shot("members-reset", 1280, "dark")["session-event-0"]
                require(end["x"] < start["x"] and pose(end) == pose(beyond)
                        and pose(start) == pose(reset), "Long names did not reach both ends")
            win.click("返回会话排行")
            win.focus(f"Return to {i+1}", f"session-rank-{i}", label)
        win.click("最近会话")
        for number, action in [(1, None), (2, "下一页"), (3, "下一页"), (2, "上一页")]:
            if action:
                win.click(action)
            recent_page(win, number, recent)
        check_rows(win.shot("recent", 1280, "dark"), "recent-list", "recent-session-")


def enlarged_end_visible(node, view, dpi):
    bottom = node["y"] + node["height"] / 2
    top = view["y"] - view["height"] / 2
    # Require space for an entire final text line above the bottom edge.
    line = 24 * 18 / 14 * 1.5 * dpi / 96
    return top + line - 1 <= bottom <= top + view["height"] + 1


def keyboard_to(win, target):
    for _ in range(24):
        win.key(wc.VK_TAB)
        if any(n["id"] == target and n["focused"] for n in win.snapshot()):
            win.focus("Focus " + target, target)
            return
    raise RuntimeError("Missing keyboard target " + target)


def chart_targets(args, env, db, receipt):
    profile(db)
    failures = []
    with opened(args, env, receipt, "dark") as win:
        win.click("会话")
        nodes = win.see("Group positions", "项目", "模型", "日期与读数", "每周活动")
        titles = {n["name"]: n for n in nodes if n["name"] in ("项目", "模型")}
        if titles["项目"]["y"] != titles["模型"]["y"] or titles["项目"]["x"] >= titles["模型"]["x"]:
            failures.append("Project and model headings are not side by side")
        win.click("每周活动")
        win.see("Weekly navigator", "星期与小时")
        win.key(wc.VK_TAB)
        win.focus("Weekly focus", "session-hours")
        win.key(wc.VK_HOME)
        win.see("First hour", contains=["周一 00:00 · "])
        win.click("星期与小时")
        win.shot("weekly-click", 1280, "dark")
        if not any("周一 01:00 · " in n["name"] for n in win.snapshot()):
            failures.append("A click targets a small hour cell instead of the whole chart")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            keyboard_to(win, "session-day-tab")
        win.key(wc.VK_RETURN)
        win.see("Daily navigator", "日期与读数")
        keyboard_to(win, "session-days")
        win.key(wc.VK_END)
        win.click("日期与读数")
        win.shot("daily-click", 1280, "dark")
        if not any("2026-11-01 · Token · " in n["name"] for n in win.snapshot()):
            failures.append("Daily click does not advance from the last date to the first")
        win.click("日期与读数")
        if not any("2026-11-02 · Token · " in n["name"] for n in win.snapshot()):
            failures.append("Second click on the same point did not advance the daily chart")
        if not failures:
            keyboard_to(win, "session-projects")
            win.shot("comparison", 1280, "dark")
    require(not failures, ", ".join(failures))


def enlarged(args, env, db, receipt):
    stress(db)
    with closing(sqlite3.connect(db)) as con, con:
        con.execute("""UPDATE usage_event SET project_hash='fixture-project'
                       WHERE event_key='codex:boundary:3'""")
    profile(db, enlarged=True)
    failures = []
    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        win.click("Sessions")
        win.see("Enlarged group names", "Recent sessions", contains=["project-end", "model-end"])
        win.click("Activity and ranking")
        keyboard_to(win, "session-days")
        win.shot("enlarged-plot", 720, "light")
        win.key(wc.VK_NEXT)
        ids = win.shot("enlarged-plot-end", 720, "light")
        if not enlarged_end_visible(ids["session-days"], ids["sessions-page"], win.dpi):
            failures.append("Bottom of enlarged plot is inaccessible")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            keyboard_to(win, "session-week-tab")
        win.key(wc.VK_RETURN)
        win.see("Enlarged weekly", "Day and hour")
        keyboard_to(win, "session-hours")
        for _ in range(8):
            current = {n["id"]: n for n in win.snapshot() if n["id"]}
            if enlarged_end_visible(current["session-hours"], current["sessions-page"], win.dpi):
                break
            win.key(wc.VK_NEXT)
        else:
            failures.append("Bottom of enlarged weekly chart is inaccessible")
        win.shot("enlarged-week-end", 720, "light")
        for group in ("project", "model"):
            win.key(wc.VK_TAB)
            key = "session-" + group + "s"
            if not any(n["id"] == key and n["focused"] for n in win.snapshot()):
                failures.append("No keyboard access to " + group + " names")
                continue
            for _ in range(25):
                nodes = win.snapshot()
                item, = [n for n in nodes if n["role"] == "ControlType.Text"
                         and n["name"].endswith(group + "-end")]
                view = next(n for n in nodes if n["id"] == "sessions-page")
                if enlarged_end_visible(item, view, win.dpi):
                    break
                win.key(wc.VK_DOWN)
            else:
                failures.append("Missing end of " + group + " name")
            win.shot(group + "-end", 720, "light")
        win.click("Recent sessions")
        win.see("Coverage", "Page 1 · 20 sessions", contains=["Priced 2/4"])
        keyboard_to(win, "recent-session-0")
        win.shot("recent-name", 720, "light")
        win.key(wc.VK_NEXT)
        ids = win.shot("recent-fees", 720, "light")
        row = ids["recent-session-0"]
        if not row["focused"] or not enlarged_end_visible(row, ids["recent-list"], win.dpi):
            failures.append("Bottom of recent row is inaccessible")
        win.key(wc.VK_RETURN)
        nodes = win.see("Precise USD", "Back to recent sessions", contains=["codex:boundary:3"])
        win.shot("member-precision", 720, "light")
        texts = [n["name"] for n in nodes if n["role"] == "ControlType.Text"]
        for value in ("model-end", "project-end", "session-end", "0.000000009 USD",
                      "2026-11-02T06:07:13Z", "codex:boundary:3"):
            if not any(value in text for text in texts):
                failures.append("Missing member detail " + value)
        win.key(wc.VK_ESCAPE)
        win.see("Back at enlarged row", "Page 1 · 20 sessions")
        after = win.shot("recent-restored", 720, "light")["recent-session-0"]
        if not after["focused"] or pose(after) != pose(row):
            failures.append("Lost scroll position at bottom of enlarged row")
    require(not failures, ", ".join(failures))


class ContrastWindow(ReadingWindow):
    """Read only the private test client with an injected black/white palette."""
    def capture(self, width, mode, panel=None):
        from PIL import Image
        from status_window import pixels

        self.check()
        require(not self.interactive and self.size() == self.pixels(width), "Wrong private sample")
        with pixels(self) as read:
            frame = Image.frombytes("RGB", self.size(), read().tobytes(), "raw", "BGRX")
        levels = frame.convert("L").histogram()
        require(min(levels[0], levels[255]) > 500 and (levels[255] > levels[0]) == (mode == "light"),
                "Expected the injected monochrome palette")
        path = self.out / f"{panel}-{mode}-{width}x800.png"
        require(not path.exists(), "Repeated contrast sample")
        frame.save(path)
        self.receipt["images"].append(dict(file=path.name, sha256=digest(path), client_px=self.size(),
            foreground_clear=False, step_count=len(self.receipt["steps"])))

    def check_row(self, name, key, mode):
        from PIL import Image
        ids = self.shot(name, 1280, mode)
        node = ids[key]
        visible(ids.values(), key, "recent-list" if key.startswith("recent") else "sessions-page")
        x, y = gui.ScreenToClient(self.hwnd, (round(node["left"]), round(node["y"])))
        w, h = round(node["width"]), round(node["height"] / 2)
        proof = self.receipt["images"][-1]
        with Image.open(self.out / proof["file"]) as shot:
            frame = shot.convert("L")
        # All four text regions must independently contain both colors.
        # Exclude the outline, shadows and central gutter from each measurement.
        proof["labels"] = []
        for left, right in [(x + 10, x + w//2 - 10), (x + w//2 + 10, x + w - 10)]:
            for top, bottom in [(y - h + 7, y - 2), (y + 2, y + h - 7)]:
                box = left, top, right, bottom
                levels = frame.crop(box).histogram()
                proof["labels"].append(dict(box=box, black=levels[0], white=levels[255]))
                require(min(levels[0], levels[255]) >= 5, f"Missing row text in {name} {mode} {box}")
                if name.endswith("-hover"):
                    require((levels[255] > levels[0]) == (mode == "dark"), "Missing hover fill")
        return node


def contrast(args, env, db, receipt):
    receipt["simulated_contrast"] = True
    for mode in ("dark", "light"):
        save(db.parent / "desktop.json", dict(locale="zh", theme=mode, backdrop="solid",
             auto_refresh_ms=0, range_preset="all", filter={"timezone": "UTC"}))
        with launch(args.exe, env) as pid:
            win = ContrastWindow(pid, env, args.out, receipt)
            with win.observer():
                win.layout(1280)
                receipt["dpi"] = win.dpi
                win.see("Initial overview", "3,028")
                win.private_input(args.desktop, mode, "solid")
                win.click("会话")
                for panel, key in [("rank", "session-rank-0"), ("recent", "recent-session-0")]:
                    if panel == "recent":
                        win.click("最近会话")
                        win.see("First page", "第 1 页 · 20 个会话")
                    else:
                        win.see("First rank", contains=["打开会话 1 · "])
                    win.hover(key)
                    row = win.check_row(panel + "-hover", key, mode)
                    win.click(row["name"])
                    win.see("Members", contains=["成员记录 · 第 "])
                    win.key(wc.VK_ESCAPE)
                    win.focus("Return with stationary mouse", key, row["name"])
                    win.check_row(panel + "-return", key, mode)
                    win.ctrl(",")
                    win.focus("Settings", "settings-back")
                    win.key(wc.VK_ESCAPE)
                    win.focus("Dismiss settings with stationary mouse", key, row["name"])
                    win.check_row(panel + "-settings", key, mode)
                win.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", default="changed-rank", choices=[
        "changed-rank", "pointer-rank", "layout", "directory", "narrow", "main", "stress", "wide",
        "targets", "enlarged", "contrast"])
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if status and (args.out / "receipt.json").exists():
            print(json.loads((args.out / "receipt.json").read_bytes()).get("error"))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, case=args.case, windows=sys.getwindowsversion().build, lane="private-desktop",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            require(db.is_relative_to(Path(work)), "Expected a disposable database copy")
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                scenario = {"changed-rank": changed_rank, "pointer-rank": pointer_rank, "layout": layout,
                            "directory": directory, "narrow": narrow,
                            "targets": chart_targets, "enlarged": enlarged, "contrast": contrast}
                scenario.get(args.case, large)(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
