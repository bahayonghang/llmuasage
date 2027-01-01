"""#106 real GPUI records and export previews on a private non-input desktop."""
import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32api
import win32con as wc
import win32gui as gui

from reading_window import ReadingWindow, visible
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save)
from first_window import change_one_token


@contextmanager
def opened(args, env, receipt, profile, total):
    (Path(env["LLMUSAGE_HOME"]) / "desktop.json").write_text(
        json.dumps(profile), encoding="utf-8")
    with launch(args.exe, env) as pid:
        win = ReadingWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("overview ready", total)
            win.private_input(args.desktop, profile["theme"], profile.get("backdrop", "auto"))
            yield win
            win.close()


def hours(args, env, db, receipt):
    profile = dict(locale="zh", theme="dark", range_preset="custom", auto_refresh_ms=0,
                   filter=dict(timezone="America/New_York", since="2026-11-01", until="2026-11-01"))
    with opened(args, env, receipt, profile, "3,014") as win:
        win.click("用量记录")
        win.see("records", "趋势与排行", "活动日历", contains=["3,014 Token · 92 条记录"])
        win.click("趋势与排行")
        first = "时段 · 2026-11-01 01:00 -04:00"
        second = "时段 · 2026-11-01 01:00 -05:00"
        ids = win.shot("repeated", 1280, "dark", first, second)
        # The sealed edge has observations at 08 and 10 UTC, none at 09.
        require("record-gap-5" in ids and "无记录" in ids["record-gap-5"]["name"],
                "No break between 03:00 and 05:00 local time")
        require("04:00 -05:00" in ids["record-gap-5"]["name"], "Wrong gap offset")
        win.click("按来源")
        win.see("by source", first, second, "Token · 按来源")
        win.key(wc.VK_TAB)
        win.key(wc.VK_TAB)
        win.focus("first repeated hour", "record-period-1", first)
        ids = win.shot("current", 1280, "dark")
        require("当前 · 130 Token" in ids["record-period-1"]["value"], "No current value")
        win.key(wc.VK_RETURN)
        win.see("first drill", "撤销钻取", contains=["130 Token · 1 条记录"])
        win.key(wc.VK_ESCAPE)
        win.focus("restored first", "record-period-1", second)
        win.key(wc.VK_TAB)
        win.key(wc.VK_SPACE)
        win.see("second drill", "撤销钻取", contains=["17 Token · 5 条记录"])
        win.click("趋势与排行")
        win.see("source rank", "来源 · codex")
        win.click("来源 · codex")
        win.see("nested", "撤销钻取", contains=["8 Token · 3 条记录", "未计价"])
        win.key(wc.VK_ESCAPE)
        win.focus("return to rank", "record-rank-1", "来源 · codex")
        win.key(wc.VK_ESCAPE)
        win.focus("return to hour", "record-period-2", first, second)


def calendar(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="custom", auto_refresh_ms=0,
                   filter=dict(timezone="UTC", since="2026-10-18", until="2026-11-08"))
    with opened(args, env, receipt, profile, "3,028") as win:
        win.click("Usage records")
        win.see("first", "Next page")
        win.click("Next page")
        win.see("second", contains=["21–40 / 96"])
        win.layout(720)
        win.click("Calendar")
        key = "record-day-2026-11-01"
        win.see("day", contains=["2026-11-01"])
        win.tab_to(key, "record-breakdown")
        ids = win.shot("calendar", 720, "light")
        visible(ids.values(), key, "reading-sheet")
        win.key(wc.VK_SPACE)
        win.see("selected", "Undo drill-down", contains=["3,014 tokens · 92 records"])
        win.key(wc.VK_ESCAPE)
        win.focus("restored calendar", key)
        win.click("Events")
        win.see("restored page", "2 / 5")
        win.click("Calendar")
        win.tab_to(key, "record-breakdown")
        win.key(wc.VK_RETURN)
        win.see("selected again", "Undo drill-down")
        change_one_token(db, 1)
        win.key(wc.VK_ESCAPE)
        win.see("reject old cursor", "Reload first page", absent=["Next page"])
        win.click("Reload first page")
        win.see("new calendar", "Events",
                contains=["3,029 tokens", "2026-11-01 · 92 records · 3,015 tokens"])
        win.focus("reload returns to the fresh day", key)
        win.key(wc.VK_RETURN)
        win.see("continue after reload", "Undo drill-down", "1 / 5",
                contains=["3,015 tokens · 92 records"])
        win.key(wc.VK_ESCAPE)
        win.focus("back after reload", key)
        win.click("Events")
        win.see("fresh page", "1 / 5", absent=["Reload first page"])


def ranking(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="custom", auto_refresh_ms=0,
                   filter=dict(timezone="UTC", since="2026-11-01", until="2026-11-02"))
    with opened(args, env, receipt, profile, "3,028") as win:
        win.click("Usage records")
        win.see("first", "Next page")
        win.click("Next page")
        win.see("page two", contains=["21–40 / 96"])
        win.layout(720)
        win.click("Trend and ranks")
        win.see("narrow ranks", "Model · ties")
        win.tab_to("record-rank-0", "record-breakdown")
        initial = win.shot("rank", 720, "light")
        win.key(wc.VK_RETURN)
        win.see("79 full", "Undo drill-down", contains=["2,860 tokens · 79 records", "Unpriced"])
        win.click("Next page")
        win.see("page 2 of 4", "2 / 4")
        win.click("Export CSV")
        win.see("review all", "Save As…", contains=["3,028 tokens", "3/96"])
        ids = win.shot("drilled", 720, "light")
        require("2,860" not in ids["csv-coverage"]["name"], "Drill leaked to the preview")
        win.click("Cancel")
        win.focus("cancel focus", "export", "Export cancelled")
        win.key(wc.VK_ESCAPE)
        win.focus("rank focus", "record-rank-0")
        restored = win.shot("returned", 720, "light")
        # A cancellation notice can shorten the viewport. The invoking
        # control should stay at the same client position and remain visible.
        require(initial["record-period-0"]["y"] < initial["record-breakdown"]["y"]
                - initial["record-breakdown"]["height"] / 2, "Chart never scrolled")
        visible(restored.values(), "record-rank-0", "record-breakdown")
        require(abs(initial["record-rank-0"]["y"] - restored["record-rank-0"]["y"]) <= 1,
                "Lost chart scroll")
        win.click("Events")
        win.see("restored second page", "2 / 5")
        win.click("Overview")
        win.see("unchanged global", "3,028", "96")


def supersede(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        for destination in ("Usage records", "Sessions", "Overview", "7 days"):
            nodes = win.see("ready " + destination, "Export CSV", destination)
            win.post_click("Export CSV", nodes)
            win.post_click("Export CSV", nodes)
            win.post_click(destination, nodes)
            sleep(.35)
            ids = win.shot("switch-" + destination.split()[0], 1280, "light", "Export CSV")
            require("csv-status" not in ids and ids["export"]["enabled"],
                    "Stale result or blocked export")
            if destination != "7 days":
                require(ids["page"]["name"] == destination, "Did not navigate")
        win.click("All")
        win.see("all", "3,028")
        win.click("Export CSV")
        win.see("wait for ready", "Save As…")
        win.click("Filters")
        win.see("draft", "Apply", absent=["Save As…", "Export CSV"])
        win.click("7 days")
        win.key(wc.VK_ESCAPE)
        win.see("draft discarded", "3,028", "Export CSV", absent=["Save As…"])
        win.click("Export CSV")
        win.see("new request", "Save As…", contains=["3,028 tokens", "3/96"])
        win.ctrl("L")
        win.see("language invalidates", "导出 CSV", absent=["另存为…", "Save As…"])


def preview(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        for i, destination in enumerate([None, "Usage records", "Sessions"]):
            if destination:
                win.click(destination)
            ids = win.shot(f"entry-{i}", 1280, "light", "Export CSV")
            require("applied" in ids["export"]["value"], "No applied scope disclosure")
            win.click("Export CSV")
            ids = win.shot(f"preview-{i}", 1280, "light", "Save As…", "Cancel")
            require(not ids["export"]["enabled"], "Duplicate export still active")
            win.see("price scope", contains=["3,028", "3/96", "Partial", "UTC"])
            win.key(wc.VK_ESCAPE)
            win.focus("cancel", "export", "Export cancelled")


def export_scope(args, env, db, receipt):
    """A broken overview must not hide the scope of a subsequent successful export."""
    model = "long-" + "model-name-" * 12
    host = "test-host-" + "h" * 80
    project = "test-project-" + "p" * 80
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="America/New_York", source="opencode", model=model,
                               host_id=host, project_hash=project))
    error = "This database requires a newer llmusage. No data was written."
    with opened(args, env, receipt, profile, "No records match these filters.") as win:
        with newer_schema(db):
            win.click("Last 24 h")
            win.see("failed rolling read", error)
        win.layout(720)
        selection = None
        for i, page in enumerate([None, "Usage records", "Sessions", "Overview"]):
            if page:
                win.click(page)
                win.see("enter " + page, "Export CSV")
            win.click("Export CSV")
            nodes = win.see(f"review scope {i}", "Save As…")
            require(sum(n["id"] == "applied-scope" for n in nodes) == 1,
                    "Missing or duplicated applied scope")
            labels = [n["name"] for n in nodes if model in n["name"]]
            require(len(labels) == 1 and all(value in labels[0] for value in
                    ["opencode", "Last 24 h", "America/New_York", host, project, "Through ", " UTC"]),
                    "The complete scope must be readable once, including its rolling cutoff")
            if selection is None:
                selection = labels[0]
            require(labels[0] == selection, "Scope or cutoff changed across pages")
            if not page:
                require(any(n["name"] == error for n in nodes), "Lost the initial read failure")
            win.tab_to("applied-scope", "reading-sheet")

            def position():
                rows = win.focus(f"scope position {i}", "applied-scope")
                return next(n["x"] for n in rows if n["name"] == selection)

            win.key(wc.VK_HOME)
            start = position()
            win.shot(f"scope-start-{i}", 720, "light")
            win.key(wc.VK_RIGHT)
            middle = position()
            win.key(wc.VK_END)
            end = position()
            win.shot(f"scope-end-{i}", 720, "light")
            win.key(wc.VK_HOME)
            require(start == position() and start > middle > end, "Cannot read the full applied scope")
            if page == "Overview":
                win.ctrl(",")
                win.focus("settings from preview scope", "settings-back")
            win.key(wc.VK_ESCAPE)
            win.focus(f"leave scope {i}", "export", "Export CSV")


def export_focus(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        missing = []
        for target in ("csv-save", "csv-cancel"):
            for shortcut, marker in [("F", "Apply"), (",", "Appearance & Typography")]:
                step = target + " Ctrl+" + shortcut
                win.click("Export CSV")
                win.see("review " + step, "Save As…")
                win.tab_to(target, "reading-sheet")
                win.ctrl(shortcut)
                win.see("panel " + step, marker, absent=["Save As…"])
                win.key(wc.VK_ESCAPE)
                nodes = win.see("back " + step, "Export CSV", absent=["Save As…", marker])
                if [n["id"] for n in nodes if n["focused"]] != ["export"]:
                    missing.append(step)
        require(not missing, f"Focus lost after closing a transient preview: {missing}")


def export_states(args, env, db, receipt):
    """The retry stays primary while an export is available. Disabled means inert."""
    from PIL import Image

    # Keep the sampled fill independent of changes to the system backdrop.
    profile = dict(locale="en", theme="light", backdrop="solid", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        win.click("Usage records")
        win.see("records", "Next page")
        change_one_token(db, 1)
        win.click("Next page")
        win.see("stale cursor", "Reload first page")
        win.click("Export CSV")
        win.focus("review with stale cursor", "export", "Save As…", "Reload first page")
        win.tab_to("applied-scope", "reading-sheet")

        def sample(step):
            ids = win.shot(step, 1280, "light", "Save As…", "Reload first page")
            require(not ids["export"]["enabled"], "Duplicate action exposed")
            shot = receipt["images"][-1]
            require(shot["focus"] == ["applied-scope"],
                    f"{step}: expected applied-scope focus, got {shot['focus']}")
            with Image.open(win.out / shot["file"]) as image:
                fills = {}
                for key in ("export", "csv-save", "csv-cancel", "records-retry"):
                    n = ids[key]
                    point = round(n["x"] - n["width"] / 2 + 8), round(n["y"])
                    fills[key] = image.getpixel(gui.ScreenToClient(win.hwnd, point))
            receipt.setdefault("fills", {})[step] = fills
            return ids["export"], fills

        win.hover("page")
        button, idle = sample("disabled")
        win.hover("export")
        _, hover = sample("disabled-hover")
        point = gui.ScreenToClient(win.hwnd, (round(button["x"]), round(button["y"])))
        pos = win32api.MAKELONG(*point)
        win.check()
        gui.PostMessage(win.hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, pos)
        try:
            sleep(.2)
            _, pressed = sample("disabled-pressed")
        finally:
            win.check()
            gui.PostMessage(win.hwnd, wc.WM_LBUTTONUP, 0, pos)
        sleep(.2)
        _, released = sample("disabled-released")
        require(idle["csv-save"] == idle["csv-cancel"] != idle["records-retry"],
                "Reload and Save As both primary")
        require(idle["export"] == hover["export"] == pressed["export"] == released["export"],
                "Disabled export still has hover or pressed feedback")
        win.key(wc.VK_TAB)
        win.focus("continue from scope", "csv-save", "Save As…", "Reload first page")
        win.key(wc.VK_ESCAPE)
        win.focus("cancel preview", "export", "Export cancelled")
        win.tab_to("records-retry", "reading-sheet")
        win.key(wc.VK_RETURN)
        win.see("retry events", "Next page", contains=["3,029 tokens"])
        win.focus("first page focus", "events-tab")
        win.key(wc.VK_TAB)
        win.focus("continue after reloading events", "trend-tab")


def preview_shortcuts(args, env, db, receipt):
    """Hidden preview controls cannot own keyboard focus, even after invalidation."""
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        lost = []
        for shortcut in ("R", "L"):
            for target in ("csv-save", "csv-cancel", "applied-scope", "custom"):
                win.click("Export CSV")
                win.see("review " + target, "Save As…")
                win.tab_to(target, "reading-sheet")
                win.ctrl(shortcut)
                name = "导出 CSV" if shortcut == "L" else "Export CSV"
                nodes = win.see(f"{shortcut} from {target}", name, absent=["Save As…", "另存为…"])
                expected = target if target == "custom" else "export"
                if [n["id"] for n in nodes if n["focused"]] != [expected]:
                    lost.append((shortcut, target))
                    # Recover only for diagnostic coverage of the other targets.
                    win.click("总览" if shortcut == "L" else "Overview")
                if shortcut == "L":
                    win.ctrl("L")
                    win.see("back to English", "Export CSV")
        require(not lost, f"Lost focus on preview invalidation: {lost}")


def shared_shortcuts(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        for page in ("Usage records", "Sessions"):
            win.click(page)
            for target, key in (("csv-cancel", "L"), ("applied-scope", "R")):
                win.click("Export CSV")
                win.see("review " + page, "Save As…")
                win.tab_to(target, "reading-sheet")
                win.ctrl(key)
                expected = "applied-scope" if key == "R" else "export"
                win.focus(f"{page} Ctrl+{key}", expected, "Export CSV" if key == "R" else "导出 CSV")
                if key == "L":
                    win.ctrl("L")
                    win.focus(page + " English", "export", "Export CSV")
            win.ctrl("F")
            win.see("filter on " + page, "Apply")
            win.key(wc.VK_ESCAPE)
            win.focus("back to " + page, "applied-scope", "Export CSV")
        win.ctrl(",")
        win.focus("settings", "settings-back", "Appearance & Typography")
        win.ctrl("R")
        win.focus("stay in settings", "settings-back", "Appearance & Typography")
        win.ctrl("L")
        win.focus("localized settings", "settings-back", "常规")
        win.ctrl("L")
        win.key(wc.VK_ESCAPE)
        win.focus("back from settings", "applied-scope", "Export CSV")


def read_failure(args, env, db, receipt):
    """Hold the disposable fixture's first-contact lease for the failed CSV read."""
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win, closing(sqlite3.connect(db)) as conn:
        schema, = conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
        conn.execute("UPDATE meta SET value='24' WHERE key='schema_version'")
        conn.commit()
        conn.execute("BEGIN IMMEDIATE")
        try:
            win.click("Export CSV")
            win.focus("reader waiting", "export", "Preparing CSV…", "Cancel")
            # Six ranges, applied scope, then Cancel. Beat the 1.5 s lease timeout.
            for _ in range(8):
                win.press(wc.VK_TAB)
                sleep(.06)
            win.focus("cancel during pending", "csv-cancel", "Preparing CSV…")
            win.see("reader failed", "Retry export", absent=["Cancel"])
            win.focus("retry focus", "export", "Retry export")
        finally:
            conn.rollback()
            conn.execute("UPDATE meta SET value=? WHERE key='schema_version'", (schema,))
            conn.commit()
        win.key(wc.VK_RETURN)
        win.see("keyboard retry", "Save As…")
        win.key(wc.VK_ESCAPE)
        win.focus("cancel retry", "export", "Export cancelled")


def preview_dates(args, env, db, receipt):
    from datetime import UTC, datetime

    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        win.layout(720)
        before = datetime.now(UTC).date()
        win.click("Today")
        win.see("today", "Export CSV")
        after = datetime.now(UTC).date()
        win.click("Export CSV")
        nodes = win.see("today preview", "Save As…")
        labels = [n["name"] for n in nodes if "All sources" in n["name"] and "UTC" in n["name"]]
        require(len(labels) == 1 and any(str(d) in labels[0] for d in (before, after)),
                "Missing resolved day in export preview")
        win.tab_to("applied-scope", "reading-sheet")
        win.shot("today", 720, "light")
        win.key(wc.VK_ESCAPE)
        win.focus("restore export", "export")


@contextmanager
def newer_schema(db):
    # Simulate a read error only in this disposable copy.
    with closing(sqlite3.connect(db)) as conn:
        schema, = conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
        conn.execute("UPDATE meta SET value='999999' WHERE key='schema_version'")
        conn.commit()
        try:
            yield
        finally:
            conn.execute("UPDATE meta SET value=? WHERE key='schema_version'", (schema,))
            conn.commit()


def check_retry_label(win):
    from PIL import Image
    from shell_material import ratio

    first = win.shot("failed-again", 1280, "light", "Retry")
    sleep(.5)
    settled = win.shot("failed-again-settled", 1280, "light", "Retry")
    # 两帧都落盘后再检查。仅取按钮中央，排除焦点框、圆角和边线。
    counts = {}
    for shot, ids in zip(win.receipt["images"][-2:], (first, settled)):
        node = ids["records-retry"]
        require(node["name"] == "Retry" and node["enabled"] and node["focused"]
                and not node["offscreen"], f"{shot['file']}: Retry unavailable")
        x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"])))
        dx, dy = round(node["width"] / 3), round(node["height"] / 4)
        box = x - dx, y - dy, x + dx, y + dy
        with Image.open(win.out / shot["file"]) as image:
            require(0 <= x - dx < x + dx <= image.width and 0 <= y - dy < y + dy <= image.height,
                    f"Retry outside client: {box}")
            # 按实际底色分别统计左右半区，亮字和暗字都要有可辨的笔画。
            ink = []
            for left in (x - dx, x):
                colors = image.crop((left, y - dy, left + dx, y + dy)).getcolors(2 * dx * dy)
                fill = max(colors)[1]
                ink.append(sum(n for n, color in colors if ratio(color, fill) >= 4.5))
        shot["retry_label"] = dict(box_px=box, ink_px=ink)
        counts[shot["file"]] = ink
    require(all(min(pair) >= 4 for pair in counts.values()), f"Retry label ink missing: {counts}")


def repeated_retry(args, env, db, receipt):
    """A failed reload cannot leave a tab group that disappears on Tab."""
    profile = dict(locale="en", theme="light", range_preset="all", auto_refresh_ms=0,
                   filter=dict(timezone="UTC"))
    with opened(args, env, receipt, profile, "3,028") as win:
        win.click("Usage records")
        win.see("first page", "Next page")
        change_one_token(db, 1)
        win.click("Next page")
        win.focus("stale cursor", "records-retry", "Reload first page")
        with newer_schema(db):
            win.click("Reload first page")
            failed = win.focus("failed again", "records-retry", "Retry")
            require(not any(n["id"].endswith("-tab") for n in failed), "Tabs without results")
            win.key(wc.VK_TAB)
            forward = win.see("Tab after failure")
            require(any(n["focused"] and n["id"] and n["id"] != "records-retry"
                        for n in forward), "Tab lost keyboard focus")
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.key(wc.VK_TAB)
            win.focus("Shift+Tab after failure", "records-retry")
            win.key(wc.VK_RETURN)
            win.focus("Enter after failure", "records-retry", "Retry")
            check_retry_label(win)
        win.key(wc.VK_RETURN)
        win.focus("success", "events-tab", "Next page")
        win.key(wc.VK_TAB)
        win.focus("continue", "trend-tab")
        for name, key in (("Trend and ranks", "trend-tab"), ("Calendar", "calendar-tab")):
            win.click(name)
            win.focus(name, key)
            with newer_schema(db):
                win.ctrl("R")
                failed = win.focus("failed " + name, "records-retry", "Retry")
                require(not any(n["id"].endswith("-tab") for n in failed), "Empty tabs " + name)
                win.key(wc.VK_RETURN)
                win.focus("failed again " + name, "records-retry", "Retry")
            win.key(wc.VK_RETURN)
            win.focus("recovered " + name, key, name)
        win.click("Events")
        win.see("ready again", "Next page")
        with newer_schema(db):
            win.click("Next page")
            win.see("stale rows", "Retry", "Events", "Trend and ranks", "Calendar",
                    contains=["Showing stale results.", "Expand record 1"])
        # Restoring the schema changes the revision and invalidates the stale cursor.
        win.click("Retry")
        win.focus("reject expired page", "records-retry", "Reload first page")
        win.key(wc.VK_RETURN)
        win.focus("first page after stale results", "events-tab", "Page 1 / 5 · 1–20 / 96")


def empty_retry(args, env, db, receipt):
    profile = dict(locale="en", theme="light", range_preset="custom", auto_refresh_ms=0,
                   filter=dict(timezone="UTC", since="2050-01-01", until="2050-01-02"))
    empty = "No records match these filters."
    with opened(args, env, receipt, profile, empty) as win:
        with newer_schema(db):
            win.click("Usage records")
            win.see("failed first read", "Retry")
            win.click("Retry")
            win.focus("failed again", "records-retry", "Retry")
        win.key(wc.VK_RETURN)
        nodes = win.focus("empty retry", "applied-scope", empty)
        require(not any(n["id"].endswith("-tab") for n in nodes), "Tabs without results")
        win.shot("empty", 1280, "light", empty)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    cases = {"hours": hours, "preview": preview, "calendar": calendar, "ranking": ranking,
             "supersede": supersede, "scope": export_scope, "focus": export_focus,
             "states": export_states, "shortcuts": preview_shortcuts,
             "retry": repeated_retry, "empty": empty_retry,
             "pending": read_failure, "dates": preview_dates, "shared": shared_shortcuts}
    parser.add_argument("--case", choices=cases, required=True)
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
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), case=args.case)
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                cases[args.case](args, env, db, receipt)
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
