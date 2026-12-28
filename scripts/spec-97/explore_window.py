"""#106 real GPUI records and export previews on a private non-input desktop."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import sleep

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
            win.private_input(args.desktop, profile["theme"], "auto")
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
        win.see("new calendar", "Events", contains=["3,029 tokens"])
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    cases = {"hours": hours, "preview": preview, "calendar": calendar, "ranking": ranking, "supersede": supersede}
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
