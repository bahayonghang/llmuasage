"""Records acceptance on an isolated Win32 desktop. No global input or desktop capture."""
import argparse
from contextlib import closing, contextmanager
import json
from math import ceil
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32api
import win32con as wc
import win32gui as gui

from shell_window import (
    USER, ShellWindow, assert_private, check_exe, digest, fixture, launch,
    private_desktop, require, save,
)


MODEL = "model-" + "long." * 17 + "model-end"


def stress(db):
    """Decorate two synthetic events in the disposable copy. Keep the 96-event cursor."""
    with closing(sqlite3.connect(db)) as connection, connection:
        stmt = connection.execute("""UPDATE usage_event SET model=?, session_label=?, project_label=?,
            pricing_status='static', cost_with_cache_usd=0.000000009
            WHERE event_key='codex:boundary:3'""", (
            MODEL,
            "session-" + "long." * 14 + "session-end",
            "project-" + "long." * 13 + "project-end"))
        second = connection.execute("""UPDATE usage_event SET pricing_status='static'
            WHERE event_key='codex:boundary:2'""")
        require(stmt.rowcount == second.rowcount == 1, "Wrong edge fixture")


def column_ink(path, nodes, width, theme):
    """Read physical glyph edges on three known events, independent of the Rust cell sizes."""
    from PIL import Image
    pane = next(n for n in nodes if n["role"] == "ControlType.Pane")
    by_id = {n["id"]: n for n in nodes if n["id"]}
    with Image.open(path) as shot:
        image = shot.convert("L")
    scale = image.width / width
    require(pane["width"] == image.width and pane["height"] == image.height, "Ambiguous client")
    edges = []
    wide = width >= 1280
    for key in ["records-header", "event-row-0", "event-row-1", "event-row-2"]:
        node = by_id[key]
        x = round(node["x"] - node["width"] / 2 - pane["x"] + image.width / 2)
        y = round(node["y"] - pane["y"] + image.height / 2)
        dy = round(10 * scale)
        runs = []
        for col in range(x, x + round(node["width"])):
            samples = [image.getpixel((col, row)) for row in range(y - dy, y + dy)]
            if not (max(samples) > 100 if theme == "dark" else min(samples) < 170):
                continue
            if not runs or col - runs[-1][1] > 8 * scale:
                runs.append([col, col])
            else:
                runs[-1][1] = col
        require(len(runs) >= (8 if wide else 4), "Missing ink or merged columns")
        token, cost = (runs[-4:-2] if wide else runs[-2:])
        require(cost[0] - token[1] >= 8 * scale, "Token and cost overlap")
        gap = runs[-2][0] - cost[1] if wide else None
        require(not wide or gap >= 20 * scale, "Cost runs into session")
        edges.append({"token_right": token[1], "cost_right": cost[1], "session_gap": gap})
    for key in ("token_right", "cost_right"):
        values = [edge[key] for edge in edges]
        require(max(values) - min(values) <= 3 * scale, f"Misaligned {key}")
    return edges



def check_layout(win, locale, theme, width):
    win.layout(width)
    nodes = win.see(f"{locale} {width}", contains=["3,028"])
    win.capture(width, theme, locale)
    by_id = {n["id"]: n for n in nodes if n["id"]}
    require(len(by_id) == sum(bool(n["id"]) for n in nodes), "Duplicate automation IDs")
    for key in ["toolbar-sync", "refresh", "filters", "export", "page"]:
        require(key in by_id, f"No {key}")
    require(by_id["toolbar-sync"]["y"] > by_id["page"]["y"] + 44 and
            by_id["toolbar-sync"]["x"] < by_id["page"]["x"], "Sync still in page commands")
    require(max(abs(by_id[k]["y"] - by_id["page"]["y"])
                for k in ("filters", "refresh", "export")) < 2, "Commands not aligned")

    for key in ("filters", "refresh", "export", "toolbar-sync", "sync-status"):
        n = by_id[key]
        require(n["enabled"] and n["focusable"] and min(n["height"], n["width"]) * 96 / win.dpi >= 44,
                f"{key} disabled or undersized")
    for key, role in [("all", "RadioButton"), ("events-tab", "TabItem"),
                      ("records-prev", "Button"), ("records-next", "Button")]:
        require(key in by_id and by_id[key]["role"] == "ControlType." + role, f"Missing {key} {role}")
    require(by_id["events-tab"]["selected"], "Events tab not selected")
    require(by_id["all"]["selected"] and not by_id["today"]["selected"], "Wrong date selection")
    require(not by_id["records-prev"]["enabled"] and by_id["records-next"]["enabled"],
            "Both arrows must reflect the first page")
    if width >= 1280:
        require(abs(by_id["events-tab"]["y"] - by_id["records-next"]["y"]) <= 2,
                "Pager and tabs occupy separate rows")
        require(abs(by_id["all"]["y"] - by_id["applied-scope"]["y"]) <= 2,
                "Period and applied scope occupy separate rows")
    require(any("5/96" in n["name"] for n in nodes), "Wrong coverage")
    require(any(("Partial" if locale == "en" else "部分计价") in n["name"] for n in nodes),
            "Missing partial cost qualifier")
    rows = [n for n in nodes if n["id"].startswith("event-row-")]
    require(len(rows) == 20, "Wrong page size")
    for key, part in enumerate(["<$0.00000001", "$0.00", "Unpriced" if locale == "en" else "未计价"]):
        require(part in rows[key]["name"], f"Lost {part}")
    table = by_id["records-table"]
    header = by_id["records-header"]
    top = header["y"] + header["height"] / 2
    bottom = min(table["y"] + table["height"] / 2, gui.ClientToScreen(win.hwnd, win.size())[1])
    complete = [n for n in rows if n["y"] - n["height"] / 2 >= top
                and n["y"] + n["height"] / 2 <= bottom]
    require(len(complete) >= 6, "Fewer than six complete events")
    for n in complete:
        require(n["role"] == "ControlType.Button" and n["focusable"] and n["enabled"], "Inaccessible row")
        require(n["width"] <= table["width"] and n["height"] * 96 / win.dpi >= 44, "Wrong row size")
    shot = win.receipt["images"][-1]
    shot["columns_px"] = column_ink(win.out / shot["file"], nodes, width, theme)
    win.receipt["steps"][-1].update(viewport_bottom=bottom, header_bottom=top, complete=len(complete))


def detail_field(nodes, suffix):
    fields = [n for n in nodes if n["role"] == "ControlType.Text" and n["name"].endswith(suffix)]
    require(len(fields) == 1, f"Expected one detail line ending in {suffix}")
    return fields[0]


def check_detail_bounds(win, nodes, field, *, head=False, tail=False, body=14):
    # UIA 的 IsOffscreen 不反映滚动裁剪。逐层取屏幕坐标交集，不能只看窗口边界。
    left, top = gui.ClientToScreen(win.hwnd, (0, 0))
    right, bottom = gui.ClientToScreen(win.hwnd, win.size())
    x0, x1 = field["x"] - field["width"] / 2, field["x"] + field["width"] / 2
    y0, y1 = field["y"] - field["height"] / 2, field["y"] + field["height"] / 2
    # 首帧要读到来源、Token 和 model-，末帧为 model-end 每字符留一个 em。
    # body 已含应用缩放；UIA 屏幕坐标还包含监视器 DPI。
    minimum = 0
    if head or tail:
        minimum = ceil((18 if head else len("model-end")) * body * win.dpi / 96)
    for key in ("reading-sheet", "records-table", "record-detail"):
        views = [n for n in nodes if n["id"] == key]
        require(len(views) == 1, f"Expected one {key} viewport")
        view = views[0]
        left = max(left, view["x"] - view["width"] / 2)
        right = min(right, view["x"] + view["width"] / 2)
        top = max(top, view["y"] - view["height"] / 2)
        bottom = min(bottom, view["y"] + view["height"] / 2)
        visible = min(x1, right) - max(x0, left)
        require(x0 < x1 and (tail or left <= x0) and (head or x1 <= right)
                and visible >= minimum and top <= y0 < y1 <= bottom,
                f"{field['name']} at {x0,y0,x1,y1} clipped by {key} {left,top,right,bottom}")
    win.receipt["images"][-1]["before_detail_px" if head else "detail_px"] = dict(
        viewport=[left, top, right, bottom], text=[x0, y0, x1, y1], name=field["name"])


def check_model_end(win, before, nodes, *, body=14):
    start = detail_field(before, "model-end")
    model = detail_field(nodes, "model-end")
    require(start["name"] in ("codex · 8 Token · " + MODEL, "codex · 8 tokens · " + MODEL)
            and model["name"] == start["name"], "Wrong model text before or after scrolling")
    require(model["x"] < start["x"] and all(model[k] == start[k] for k in ("y", "width", "height")),
            "Right did not scroll the same model horizontally")
    check_detail_bounds(win, before, start, head=True, body=body)
    check_detail_bounds(win, nodes, model, tail=True, body=body)


def check_disclosure(win, nodes, locale):
    hint = "方向键滚动 · Esc 收起" if locale == "zh" else "Arrow keys to scroll · Esc to collapse"
    field = detail_field(nodes, hint)
    require(field["name"] == hint, "Unexpected detail instructions")
    check_detail_bounds(win, nodes, field)
    text = [n["name"] for n in nodes if n["role"] == "ControlType.Text"]
    prefix = "codex · 8 Token · " if locale == "zh" else "codex · 8 tokens · "
    require(prefix + MODEL in text, "Wrong model in expanded record")
    for name in ["session-end", "project-end", "0.000000009 USD",
                 "2026-11-02 01:07:13 -05:00", "2026-11-02T06:07:13Z", "codex:boundary:3"]:
        require(any(name in line for line in text), f"Detail text missing {name}")


def interactions(win, locale, theme, db):
    def tr(zh, en):
        return zh if locale == "zh" else en

    next_page = tr("下一页", "Next page")
    previous = tr("上一页", "Previous page")
    expand = tr("展开记录", "Expand record")
    win.click(tr("趋势与排行", "Trend and ranks"))
    nodes = win.see("trend tab", tr("趋势与排行", "Trend and ranks"))
    require(next(n for n in nodes if n["id"] == "trend-tab")["selected"], "Tab did not activate")
    with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
        win.press(wc.VK_TAB)
        sleep(.15)
    nodes = win.see("focus event tab", tr("趋势与排行", "Trend and ranks"))
    require(next(n for n in nodes if n["id"] == "events-tab")["focused"], "Reverse Tab")
    require(next(n for n in nodes if n["id"] == "trend-tab")["selected"], "Focus activated tab")
    win.press(wc.VK_RETURN)
    nodes = win.see("events again", contains=[expand + " 1 ·"])
    pointer(win, nodes, locale, theme)
    win.invoke("records-next")
    nodes = win.see("second page", contains=[expand + " 21 ·"])
    require([n["id"] for n in nodes if n["focused"]] == ["event-row-0"], "Next lost row focus")
    win.click(previous, nodes)
    win.see("previous page", contains=[expand + " 1 ·"])
    win.press(wc.VK_RETURN)
    collapse = tr("收起记录", "Collapse record") + " 1 ·"
    nodes = win.see("keyboard disclosure", contains=[collapse])
    require([n["id"] for n in nodes if n["focused"]] == ["event-row-0"], "Opening lost focus")
    win.capture(720, theme, locale + "-detail")
    check_disclosure(win, nodes, locale)

    for _ in range(4):
        win.press(wc.VK_RIGHT)
        sleep(.08)
    end = win.see("keyboard reads model end", contains=[collapse])
    win.capture(720, theme, locale + "-model-end")
    check_model_end(win, nodes, end)
    win.press(wc.VK_NEXT)
    bottom = win.see("keyboard reads detail tail", contains=[collapse])
    detail_field(bottom, "session-end")
    require(detail_field(bottom, "model-end")["x"] < detail_field(nodes, "model-end")["x"] and
            detail_field(bottom, "project-end")["y"] < detail_field(end, "project-end")["y"],
            "Arrow or page scroll failed")
    win.capture(720, theme, locale + "-tail")
    win.press(wc.VK_ESCAPE)
    nodes = win.see("escape returns to row", contains=[expand + " 1 ·"])
    require([n["id"] for n in nodes if n["focused"]] == ["event-row-0"], "Escape lost row focus")
    win.press(wc.VK_SPACE)
    win.see("space opens", contains=["codex:boundary:3"])
    win.press(wc.VK_SPACE)
    nodes = win.see("space closes", contains=[expand + " 1 ·"])
    require([n["id"] for n in nodes if n["focused"]] == ["event-row-0"], "Space lost row focus")
    for page in range(2, 6):
        win.click(next_page, nodes)
        nodes = win.see(f"page {page}", contains=[f"{expand} {(page - 1) * 20 + 1} ·"])
    require(not next(n for n in nodes if n["id"] == "records-next")["enabled"], "No last page")
    win.capture(720, theme, locale + "-last")
    from first_window import change_one_token
    change_one_token(db, 1)
    win.click(previous, nodes)
    retry = tr("重新加载第一页", "Reload first page")
    nodes = win.see("revision rejects cursor", retry)
    win.click(retry, nodes)
    win.see("reload result", contains=["3,029", expand + " 1 ·"])
    change_one_token(db, -1)


def check_pointer_focus(win, theme, expected):
    from PIL import Image

    shot = win.receipt["images"][-1]
    nodes = win.receipt["steps"][shot["step_count"] - 1]["uia"]
    focused = [n["id"] for n in nodes if n["focused"]]
    require(focused == [expected], f"{shot['file']}: expected focus on {expected}, got {focused}")
    ink = (130, 192, 255) if theme == "dark" else (31, 108, 176)
    # 标签选中下划线不能代替焦点框。按本帧 UIA 坐标核对两个目标的上下边。
    edges = shot["focus_edges_px"] = {}
    with Image.open(win.out / shot["file"]) as image:
        for key in ("events-tab", "event-row-0"):
            node, = [n for n in nodes if n["id"] == key]
            width, height = round(node["width"]), round(node["height"])
            x, y = gui.ScreenToClient(win.hwnd, (round(node["x"] - node["width"] / 2),
                                                 round(node["y"] - node["height"] / 2)))
            require(0 <= x < x + width <= image.width and 0 <= y < y + height <= image.height,
                    f"{key} outside captured client")
            edges[key] = [sum(image.getpixel((col, row)) == ink for col in range(x, x + width))
                          for row in (y + 1, y + height - 2)]
            require((min(edges[key]) > width / 2) == (key == expected),
                    f"{shot['file']}: {key} focus edges {edges[key]} disagree with UIA")


def pointer(win, nodes, locale, theme):
    first = next(n for n in nodes if n["id"] == "event-row-0")
    point = gui.ScreenToClient(win.hwnd, (round(first["x"]), round(first["y"])))
    win.check()
    require(0 < point[0] < win.size()[0] and 0 < point[1] < win.size()[1], "Row off client")
    pos = win32api.MAKELONG(*point)
    for msg, state, name in [(wc.WM_MOUSEMOVE, 0, "hover"), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, "press")]:
        win.check()
        gui.PostMessage(win.hwnd, msg, state, pos)
        sleep(.18)
        win.see(f"pointer {name}", first["name"])
        win.capture(720, theme, f"{locale}-{name}")
        check_pointer_focus(win, theme, "events-tab" if msg == wc.WM_MOUSEMOVE else "event-row-0")
    win.check()
    gui.PostMessage(win.hwnd, wc.WM_LBUTTONUP, 0, pos)
    win.see("pointer activation", contains=["codex:boundary:3"])
    win.press(wc.VK_ESCAPE)
    win.see("pointer escape", contains=["Expand record" if locale == "en" else "展开记录"])
    win.check()
    gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(200, 40))


@contextmanager
def busy_record_read(lock):
    """只在临时副本上让热读进入首次准备的写锁探测，不执行迁移。"""
    schema, = lock.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
    require(schema == "25", "Expected the prepared v25 edge fixture")
    # 当前版本的热读会跳过写锁。先让其他连接看见旧标记，再持锁触发页面读取。
    lock.execute("UPDATE meta SET value='24' WHERE key='schema_version'")
    lock.commit()
    try:
        lock.execute("BEGIN IMMEDIATE")
        yield
    finally:
        # 同一事务恢复标记再释放锁，避免重试时看到旧版本。
        lock.execute("UPDATE meta SET value=? WHERE key='schema_version'", (schema,))
        lock.commit()


def capture_private_startup(win, theme, panel):
    # 私有输入队列的激活与键盘焦点互相独立，均不能证明窗口处于真实前台。
    require(not win.interactive, "Expected a private desktop")
    active, focus = win.input_state()
    require(not (active and focus), "Private input already active and focused")
    suffix = "unfocused" if active else "focus-only" if focus else "inactive"
    win.capture(1280, theme, f"{panel}-{suffix}")
    after = win.input_state()
    require(after == (active, focus), f"Startup input changed: {(active, focus)} -> {after}")
    shot = win.receipt["images"][-1]
    require(shot["foreground_clear"] is False, "Private capture reported foreground")
    shot.update(active=active, keyboard_focus=focus)


class SetupWindow(ShellWindow):
    def capture_overview(self, theme, backdrop, *, hovered=False, active=True):
        # 准备失败时还没有总览，不能按总览控件的坐标取样。
        require(not active and not hovered, "Expected setup before private input")
        capture_private_startup(self, theme, "setup")
        self.receipt["images"][-1]["uia_scope"] = "image and input only; captured before the first UIA snapshot"


def states(args, env, db, receipt):
    """Force failure without opening a personal database or running a real sync."""
    prefs = db.parent / "desktop.json"
    save(prefs, {"theme": "dark", "backdrop": "solid", "locale": "zh"})
    with closing(sqlite3.connect(db)) as lock:
        lock.execute("BEGIN IMMEDIATE")
        with launch(args.exe, env) as pid:
            win = SetupWindow(pid, env, args.out, receipt)
            win.layout(1280)
            win.private_input(args.desktop, "dark", "solid")
            nodes = win.see("busy startup", "数据库准备失败", "重试数据库准备", "Ctrl+R",
                            contains=["数据库正忙"], absent=["总览", "用量记录", "同步", "刷新"])
            require([n["role"] for n in nodes if "数据库正忙" in n["name"]] == ["ControlType.Text"],
                    "Expected one setup failure reason")
            require([n["id"] for n in nodes if n["focused"]] == ["retry-setup"],
                    "Setup retry did not receive focus")
            win.capture(1280, "dark", "setup-failed")
            lock.rollback()
            win.click("重试数据库准备", nodes)
            nodes = win.see("overview after setup retry", "总览", "用量记录", "3,028", "Token 趋势",
                            absent=["数据库准备失败", "重试数据库准备"])
            require([n["id"] for n in nodes if n["id"].startswith("nav-") and n["selected"]]
                    == ["nav-overview"], "Setup retry did not open the overview")
            win.capture(1280, "dark", "setup-recovered")

            with busy_record_read(lock):
                win.click("用量记录", nodes)
                win.see("loading", "正在读取用量记录…", absent=["重试", "重试数据库准备"])
                win.capture(1280, "dark", "loading")
                nodes = win.see("read failure", "重试", contains=["数据库正忙"],
                                absent=["正在读取用量记录…", "重试数据库准备"])
                win.capture(1280, "dark", "failed")
            win.click("重试", nodes)
            nodes = win.see("successful retry", contains=["展开记录 1 ·", "3,028"], absent=["重试"])
            first_page = [n["name"] for n in nodes if n["id"].startswith("event-row-")]
            require(len(first_page) == 20, "Retry did not restore the whole first page")
            # Drop no data. Temporarily hide the revision table only in this
            # disposable copy, so a failed Next must retain the first page.
            lock.execute("ALTER TABLE usage_revision RENAME TO fixture_revision")
            try:
                win.click("下一页", nodes)
                nodes = win.see("stale result", "重试", contains=["显示上次结果", "展开记录 1 ·"])
                require([n["name"] for n in nodes if n["id"].startswith("event-row-")] == first_page,
                        "Failed Next changed the first page")
                win.capture(1280, "dark", "stale")
            finally:
                lock.execute("ALTER TABLE fixture_revision RENAME TO usage_revision")
            win.click("重试", nodes)
            nodes = win.see("retry after revision change", "重新加载第一页",
                            contains=["读取期间数据已更改"], absent=["重试"])
            require(not any(n["id"].startswith("event-row-") for n in nodes),
                    "Invalidated cursor still shows rows")
            win.click("重新加载第一页", nodes)
            win.see("reloaded", contains=["展开记录 1 ·", "3,028"], absent=["重新加载第一页"])
            win.close()

    for case in ("filtered", "empty"):
        if case == "empty":
            db.rename(db.with_name("unused-seed.db"))
        save(prefs, dict(locale="en", theme="light", backdrop="solid",
                         filter={"model": "absent-model"} if case == "filtered" else {}))
        with launch(args.exe, env) as pid:
            win = ShellWindow(pid, env, args.out, receipt)
            win.layout(1280)
            nodes = win.see(case + " launch", "Usage records")
            win.click("Usage records", nodes)
            phrase = "No records match" if case == "filtered" else "No usage recorded"
            nodes = win.see(case, contains=[phrase])
            require(not any(n["id"] in ("records-next", "records-prev", "event-row-0")
                            for n in nodes), "Empty selection still has results")
            win.capture(1280, "light", case)
            win.close()


def review(args, env, db, receipt):
    """Recheck retained results, concurrent failures and keyboard access to filters."""
    from PIL import Image
    prefs = db.parent / "desktop.json"
    save(prefs, dict(theme="dark", locale="zh", backdrop="solid"))
    with closing(sqlite3.connect(db)) as lock, launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        nodes = win.see("overview", "3,028")
        win.click("用量记录", nodes)
        nodes = win.see("loaded", contains=["展开记录 1 ·"])
        with busy_record_read(lock):
            win.click("下一页", nodes)
            pending = win.see("page busy", "正在更新用量记录…")
            win.capture(1280, "dark", "busy")
            win.see("read timeout", "重试", contains=["数据库正忙"])
        nodes = win.see("idle after paging", "重试", absent=["正在更新用量记录…"])
        require(all(n["enabled"] for n in nodes if n["id"] in ("event-row-0", "events-tab")),
                "Paging controls did not recover")
        lock.execute("ALTER TABLE usage_revision RENAME TO fixture_revision")
        try:
            win.click("下一页", nodes)
            nodes = win.see("page error", "重试", contains=["显示上次结果"])
            win.click(next(n["name"] for n in nodes if n["id"] == "event-row-0"), nodes)
            failed = win.see("parallel failures", "重试原文", "重试", contains=["原文读取失败"])
            win.capture(1280, "dark", "both-errors")
            with Image.open(args.out / receipt["images"][-1]["file"]) as image:
                colors = {}
                for n in failed:
                    if n["id"] in ("record-retry", "records-retry"):
                        point = round(n["x"] - n["width"] / 2 + 8), round(n["y"])
                        colors[n["id"]] = image.getpixel(gui.ScreenToClient(win.hwnd, point))
                receipt["retry_fills"] = colors
        finally:
            lock.execute("ALTER TABLE fixture_revision RENAME TO usage_revision")
        win.click("重试原文", failed)
        win.see("retry archive on updated revision", "重新加载第一页")
        win.close()

    model, project = "model-" + "m" * 108, "project-" + "p" * 96 + "-tail"
    with closing(sqlite3.connect(db)) as fixture_db, fixture_db:
        fixture_db.execute("""UPDATE usage_event SET model=?, project_hash=?, project_label='   '
                              WHERE event_key='codex:boundary:3'""", (model, project))
    save(prefs, dict(theme="light", locale="en", backdrop="solid",
                     filter={"model": model, "project_hash": project}))
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        win.see("long overview", "Usage records")
        win.private_input(args.desktop, "light", "solid")
        win.layout(720)
        nodes = win.see("narrow", "Usage records")
        win.click("Usage records", nodes)
        nodes = win.see("long scope", contains=["Expand record 1 ·", project])
        first = next(n for n in nodes if n["id"] == "event-row-0")
        win.click("Events", nodes)
        sleep(.15)
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.press(wc.VK_TAB)
            sleep(.15)
        start = win.see("scope focus", contains=[model])
        win.capture(720, "light", "scope-start")
        win.press(wc.VK_RIGHT)
        sleep(.15)
        middle = win.see("scope step", contains=[project])
        win.press(wc.VK_END)
        sleep(.2)
        end = win.see("scope end", contains=[project])
        win.capture(720, "light", "scope-end")
        with Image.open(args.out / receipt["images"][-1]["file"]) as shot:
            region = next(n for n in end if n["id"] == "applied-scope")
            x, y = gui.ScreenToClient(win.hwnd, (round(region["x"] + region["width"] / 2), round(region["y"])))
            finish = shot.crop((x - 9, y - 12, x - 3, y + 12)).convert("L")
            trailing_space = finish.getextrema()[0] > 220
        win.press(wc.VK_HOME)
        sleep(.15)
        home = win.see("scope home", contains=[model])
        win.close()

    targets = {n["id"]: n for n in pending if n["id"].endswith("-tab")
               or n["id"].startswith("event-row-")}
    issues = []
    if (len(targets) != 23 or any(n["enabled"] for n in targets.values())
            or any(n["enabled"] for n in pending if n["id"] in ("records-prev", "records-next"))
            or targets["events-tab"]["role"] != "ControlType.TabItem"):
        issues.append("paging controls enabled")
    if len(set(colors.values())) != 2:
        issues.append("two primary actions")
    if not any("1 record · 1 session" in n["name"] and "sessions" not in n["name"] for n in nodes):
        issues.append("singular counts")
    if not first["name"].endswith(" · Not provided"):
        issues.append("blank project")
    if not any(n["id"] == "applied-scope" and n["focused"] for n in start):
        issues.append("unreachable scope")
    else:
        def label_x(items):
            return next(n["x"] for n in items if project in n["name"] and model in n["name"])

        if not label_x(end) < label_x(middle) < label_x(start) == label_x(home):
            issues.append("scope scrolling")
        if not trailing_space:
            issues.append("scope end clipped")
    require(not issues, ", ".join(issues))


def exercise(args, env, db, receipt):
    stress(db)
    for locale, theme in [("zh", "dark"), ("en", "light")]:
        save(db.parent / "desktop.json", dict(theme=theme, locale=locale, backdrop="solid",
                                             filter={"timezone": "America/New_York"}))
        with launch(args.exe, env) as pid:
            win = ShellWindow(pid, env, args.out, receipt)
            win.layout(1280)
            win.query = win.query.replace("::ListItem) {", """::ListItem -or
             $c.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton) {""")
            win.see(f"overview {locale}", "3,028")
            win.private_input(args.desktop, theme, "solid")
            win.press(wc.VK_TAB)
            nodes = win.see("Tab does not navigate", "3,028")
            require([n["id"] for n in nodes if n["focused"]] == ["nav-records"], "Tab focus")
            win.press(wc.VK_RETURN)
            win.see("usage records", contains=["Expand record" if locale == "en" else "展开记录"])
            for width in [1280, 720]:
                check_layout(win, locale, theme, width)
            interactions(win, locale, theme, db)
            win.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--states", action="store_true", help="Run failure and empty cases only")
    parser.add_argument("--review", action="store_true")
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if status and (args.out / "receipt.json").exists():
            print(json.loads((args.out / "receipt.json").read_bytes()).get("error"))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "Per-monitor DPI required")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                if args.review:
                    review(args, env, db, receipt)
                elif args.states:
                    states(args, env, db, receipt)
                else:
                    exercise(args, env, db, receipt)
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
