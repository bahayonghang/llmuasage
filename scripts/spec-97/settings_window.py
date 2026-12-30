"""Exercise Settings on an isolated private Windows desktop with #98 edge data."""
import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import monotonic, sleep

import win32api
import win32con as wc
import win32file
import win32gui as gui

from shell_window import (ShellWindow, USER, assert_private, check_exe, digest, fixture,
                          launch, private_desktop, require, save)
from first_window import change_one_token, until
from insights_window import reveal
from quota_window import QuotaWindow, seed


class SettingsWindow(ShellWindow, QuotaWindow):
    def click(self, name, nodes=None):
        # The persistent UIA observer is faster than a GPUI frame.
        sleep(.12)
        super().click(name, nodes)
        sleep(.14)

    def hover(self, target):
        self.check()
        node, = [n for n in self.snapshot() if n["id"] == target and not n["offscreen"]]
        point = gui.ScreenToClient(self.hwnd, (round(node["x"]), round(node["y"])))
        x, y = point
        width, height = self.size()
        require(self.owned() and 0 <= x < width and 0 <= y < height, "Hover outside test window")
        gui.PostMessage(self.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(*point))
        sleep(.2)

    def ctrl(self, letter):
        with self.hold(wc.VK_CONTROL, wc.VK_LCONTROL):
            self.press(0xBC if letter == "," else ord(letter))  # VK_OEM_COMMA
            sleep(.2)

    def enter(self, value):
        self.check()
        for ch in value:
            gui.PostMessage(self.hwnd, wc.WM_CHAR, ord(ch), 1)
        sleep(.15)

    def focus(self, step, target, *required, **conditions):
        nodes = self.see(step, *required, **conditions)
        focused = [n["id"] or n["name"] for n in nodes if n["focused"]]
        require(focused == [target], f"{step}: {focused} instead of {target}")
        return nodes

    def key(self, key):
        self.press(key)
        sleep(.18)

    def inspect_settings(self, step, narrow=False):
        names = ("外观", "常规", "搜索设置") if not narrow else ("Appearance", "General", "Search settings")
        nodes = self.see(step, *names, absent=["总览", "导出 CSV", "刷新", "筛选", "Refresh", "Filters",
                                             "Export CSV", "Overview", "全部", "Today"])
        ids = [n["id"] for n in nodes if n["id"]]
        require(len(ids) == len(set(ids)), "Settings UIA IDs must be unique")
        for node in nodes:
            if node["role"] not in ("ControlType.Button", "ControlType.TabItem", "ControlType.RadioButton",
                                    "ControlType.Edit") or node["id"].startswith("caption-"):
                continue
            require(node["name"] and node["focusable"], f"Missing accessible name or focus: {node}")
            require(min(node["width"], node["height"]) * 96 / self.dpi >= 44,
                    f"Small target: {node}")
            if node["id"] in ("language", "theme", "backdrop", "statistics-refresh"):
                require(node["width"] * 96 / self.dpi <= 980, "Detail width")
                require(node["height"] * 96 / self.dpi >= 64, "Short settings row")
            if node["id"] in ("general", "appearance"):
                width = node["width"] * 96 / self.dpi
                require((44 <= width <= 56 if narrow else 200 <= width <= 232), "Category width")
        return nodes


@contextmanager
def opened(args, env, receipt, total="3,028"):
    with launch(args.exe, env) as pid:
        win = SettingsWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("initial report", total)
            saved = Path(env["LLMUSAGE_HOME"]) / "desktop.json"
            try:
                theme = json.loads(saved.read_bytes()).get("theme", "dark")
            except (FileNotFoundError, json.JSONDecodeError):
                theme = "dark"
            win.private_input(args.desktop, theme, "auto")
            yield win
            win.close()


def record_return(args, env, db, receipt):
    failures = []
    with opened(args, env, receipt) as win:
        def probe(target):
            for _ in range(1 + sum(bool(n["focusable"]) for n in win.snapshot())):
                win.key(wc.VK_TAB)
                if any(n["focused"] and n["id"] == target for n in win.snapshot()):
                    break
            else:
                raise RuntimeError(f"Cannot tab to {target}")
            win.ctrl(",")
            win.focus(f"Enter from {target}", "settings-back")
            win.key(wc.VK_ESCAPE)
            nodes = win.see(f"Restore {target}")
            if [n["id"] for n in nodes if n["focused"]] != [target]:
                failures.append(target)

        win.click("用量记录")
        win.see("First page", contains=["展开记录 1 ·"])
        probe("export")
        win.click("事件明细")
        probe("records-next")
        win.click("下一页")
        win.see("Second page", contains=["第 2 / 5 页"])
        win.click("事件明细")
        probe("records-prev")
        win.click("上一页")
        win.see("Back on first page", contains=["第 1 / 5 页"])
        # Disable reads only in the temporary copy, preserving the last rows.
        with closing(sqlite3.connect(db)) as fixture_db:
            fixture_db.execute("ALTER TABLE usage_revision RENAME TO fixture_revision")
            try:
                win.click("下一页")
                nodes = win.see("Page retry", "重试", contains=["显示上次结果"])
                win.click(next(n["name"] for n in nodes if n["id"] == "event-row-0"), nodes)
                win.see("Parallel retries", "重试原文", "重试")
                probe("record-retry")
                win.click("用量记录")
                probe("records-retry")
            finally:
                fixture_db.execute("ALTER TABLE fixture_revision RENAME TO usage_revision")
    require(not failures, f"Lost focus: {failures}")


def page_return(args, env, receipt):
    failures = []
    with opened(args, env, receipt) as win:
        def probe(target):
            nodes = win.see(f"Find {target}", contains=[target])
            for _ in range(1 + sum(bool(n["focusable"]) for n in nodes)):
                win.key(wc.VK_TAB)
                current = [n["name"] for n in win.snapshot() if n["focused"]]
                if current and current[0].startswith(target):
                    break
            else:
                raise RuntimeError(f"Cannot tab to {target}")
            win.ctrl(",")
            win.focus(f"Enter from {target}", "settings-back")
            win.key(wc.VK_ESCAPE)
            nodes = win.see(f"Restore {target}", contains=[target])
            if [n["name"] for n in nodes if n["focused"]] != current:
                failures.append(target)
        win.click("筛选")
        win.click("来源 · 不限")
        for target in ("使用此值", "清空", "返回", "Codex · codex"):
            probe(target)
        win.click("返回")
        win.click("取消")
        win.click("会话")
        probe("最近会话")
        nodes = win.see("Session rank", contains=["打开会话 1 ·"])
        rank = next(n["name"] for n in nodes if n["name"].startswith("打开会话 1 ·"))
        win.click(rank, reveal(win, rank))
        probe("下一页")
        win.click("下一页")
        probe("上一页")
        for page, target in (("行为分析", "活动分类 ·"), ("用量分析", "包含其他 ·"),
                             ("用量分析", "2026-10-31 ·"), ("运行状态", "诊断"),
                             ("运行状态", "状态明细")):
            win.click(page)
            probe(target)
    require(not failures, f"Lost focus: {failures}")


def scope_return(args, env, db, receipt):
    # The edge fixture has one event for this model. The applied-scope label
    # is wider than the narrow report, so we can verify the horizontal offset.
    model = "long-" + "model-name-" * 12
    save(db.parent / "desktop.json", dict(filter={"model": model}))
    with opened(args, env, receipt, total="1") as win:
        win.layout(720)
        win.click("用量记录")
        win.see("Narrow applied scope", "事件明细", contains=[model])
        win.click("事件明细")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        start = win.focus("Tab into scope", "applied-scope")
        win.key(wc.VK_END)
        end = win.focus("Read scope end", "applied-scope")
        win.ctrl(",")
        win.focus("Enter Settings from scope", "settings-back")
        win.key(wc.VK_ESCAPE)
        restored = win.focus("Return to scope", "applied-scope", "事件明细")

        def label_x(snapshot):
            return next(n["x"] for n in snapshot if model in n["name"] and "全部时间" in n["name"])

        require(label_x(start) > label_x(end) == label_x(restored), "Lost scope offset")
        win.capture(720, "dark", "scope-restored")


def return_paths(args, env, db, receipt):
    failures = []
    with opened(args, env, receipt) as win:
        def tab_to(command):
            for _ in range(1 + sum(bool(n["focusable"]) for n in win.snapshot())):
                win.key(wc.VK_TAB)
                if any(n["focused"] and n["name"] == command for n in win.snapshot()):
                    return
            raise RuntimeError(f"Cannot tab to {command}")

        for page, expected, key in (("行为分析", "已计价记录 · 3 / 96", "Enter"),
                                    ("用量分析", "$0.375", "Enter"),
                                    ("运行状态", "工作锁可用", "Ctrl+R")):
            win.click(page)
            win.see(f"{page} loaded", contains=[expected])
            change_one_token(db, 1)
            win.click("设置")
            win.key(wc.VK_ESCAPE)
            try:
                win.focus(f"{page} stale before Settings", "settings", "重新加载")
            except TimeoutError:
                failures.append(page)
            else:
                win.click("重新加载")
                win.focus(f"{page} new revision", "refresh", contains=[expected], absent=["重新加载"])
                win.key(wc.VK_TAB)
                win.focus(f"{page} Tab after click", "filters")
                win.click("设置")
                win.key(wc.VK_ESCAPE)
                win.focus(f"{page} unchanged", "settings", contains=[expected], absent=["重新加载"])
            change_one_token(db, -1)
            win.click("设置")
            win.key(wc.VK_ESCAPE)
            win.focus(f"{page} stale after restore", "settings", "重新加载")
            tab_to("重新加载")
            win.focus(f"{page} before {key}", "重新加载")
            if key == "Enter":
                win.key(wc.VK_RETURN)
            else:
                win.ctrl("R")
            win.focus(f"{page} after {key}", "refresh", contains=[expected], absent=["重新加载"])
            win.key(wc.VK_TAB)
            win.focus(f"{page} Tab after {key}", "filters")
        win.click("总览")
        win.click("筛选")
        for command in ("清除筛选", "取消", "应用"):
            tab_to(command)
            win.ctrl(",")
            win.focus(f"Settings from {command}", "settings-back")
            win.key(wc.VK_ESCAPE)
            nodes = win.see(f"Return to {command}", command)
            if not any(n["focused"] and n["name"] == command for n in nodes):
                failures.append(command)
        win.click("取消")
        win.ctrl(",")
        win.focus("Wide keyboard Back", "settings-back")
        win.capture(1280, "dark", "back-keyboard")
        win.hover("settings-back")
        win.capture(1280, "dark", "back-hover")
        for width in (1280, 720):
            win.layout(width)
            win.ctrl("F")
            win.enter("深色")
            win.see(f"Theme result {width}", contains=["主题 · Ctrl+T"])
            win.hover("clear-search")
            win.capture(width, "dark", "clear-hover")
            win.key(wc.VK_TAB)
            win.focus(f"Keyboard Clear {width}", "clear-search")
            win.capture(width, "dark", "clear-keyboard")
            win.key(wc.VK_RETURN)
            win.focus(f"Cleared {width}", "edit-value")
    require(not failures, f"Lost revision or focus: {failures}")


def read_preferences(path):
    # ReplaceFileW needs DELETE access while the observer reads the previous version.
    share = wc.FILE_SHARE_READ | wc.FILE_SHARE_WRITE | wc.FILE_SHARE_DELETE
    with closing(win32file.CreateFile(str(path), wc.GENERIC_READ, share, None,
                                      wc.OPEN_EXISTING, 0, None)) as handle:
        _, data = win32file.ReadFile(handle, win32file.GetFileSize(handle))
    return json.loads(data)


def refresh_interval_saved(prefs, interval):
    try:
        raw = prefs.read_bytes()
    except FileNotFoundError:
        # A replacement can briefly leave no name. Keep the original deadline.
        return False
    value = json.loads(raw)["auto_refresh_ms"]
    require(type(value) is int and value in (0, 30_000, 60_000), "Invalid refresh interval")
    return value == interval


def exercise(args, env, db, receipt):
    prefs = db.parent / "desktop.json"
    cache = db.parent / "cache" / "subscription-usage.json"
    with opened(args, env, receipt) as win:
        win.see("default Overview", "3,028", "设置", absent=["English", "浅色模式"], timeout=4)
        win.click("设置")
        nodes = win.inspect_settings("settings")
        win.capture(1280, "dark", "settings")
        win.focus("Back on entry", "settings-back", "界面语言 · Ctrl+L · 简体中文")
        categories = [node["id"] for node in nodes if node["role"] == "ControlType.TabItem"]
        require(categories[:4] == ["general", "appearance", "reading", "sources"]
                and categories[-1] == "quota-settings", "Unexpected settings category order")
        for target in ("edit-value", *categories, "language"):
            win.key(wc.VK_TAB)
            win.focus(f"Tab to {target}", target)
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        win.focus("Reverse Tab", "quota-settings")
        win.key(wc.VK_TAB)
        win.key(wc.VK_RETURN)
        win.see("expand", "简体中文", "English")
        win.click("English")
        win.see("choice stays expanded", "Language · Ctrl+L · English", "English", "Statistics refresh")
        win.click("Appearance")
        win.click("Theme")
        win.click("System")
        win.see("system mode", "Light", "Dark", "System")
        until("System theme was not saved",
              lambda: "follow_system_theme" in json.loads(prefs.read_bytes()))
        follow = json.loads(prefs.read_bytes())
        require(follow["follow_system_theme"] == follow["theme"], "Missing legacy anchor")
        win.ctrl("T")
        until("Ctrl+T did not save an explicit mode",
              lambda: "follow_system_theme" not in json.loads(prefs.read_bytes()))
        explicit = json.loads(prefs.read_bytes())
        require("follow_system_theme" not in explicit and explicit["theme"] != follow["theme"],
                "Ctrl+T must select the opposite explicit mode")
        win.click("Light")
        win.focus("explicit light", "theme-1", "Theme · Ctrl+T · Light")
        win.capture(1280, "light", "appearance")
        win.click("Window material")
        win.click("Solid")
        win.see("explicit solid", "Solid")
        win.layout(720)
        win.inspect_settings("narrow", True)
        win.capture(720, "light", "material")
        win.click("Auto Mica")
        win.key(wc.VK_ESCAPE)
        win.focus("return to material row", "backdrop")
        win.ctrl("F")
        win.focus("Ctrl+F", "edit-value")
        win.enter("无此选项")
        win.see("empty state", contains=["No matching"])
        win.click("Clear search")
        win.enter("深色")
        win.see("Chinese term from English", "Search results", "Theme · Ctrl+T · Light", absent=["Window material"])
        win.capture(720, "light", "matches")
        win.key(wc.VK_RETURN)
        win.focus("Enter opens hidden option", "theme", "Light", "Dark")
        with win.hold(wc.VK_MENU, wc.VK_LMENU):
            win.key(wc.VK_LEFT)
        win.focus("Alt+Left restores search", "edit-value", "Search results")
        win.key(wc.VK_ESCAPE)
        win.focus("Esc restores icon rail", "search-settings")
        win.ctrl("L")
        win.ctrl("T")
        win.ctrl("R")
        win.see("report refresh unavailable", "常规", absent=["3,028"])
        win.click("常规")
        win.click("统计刷新")
        for name, interval in (("60 秒", 60_000), ("关", 0), ("30 秒", 30_000)):
            win.click(name)
            until(f"{name} interval not saved",
                  lambda: refresh_interval_saved(prefs, interval))
            receipt.setdefault("intervals", []).append(interval)
        win.focus("30 second refresh", "statistics-refresh-1", "30 秒")
        win.capture(720, "dark", "refresh")
        win.key(wc.VK_ESCAPE)
        win.key(wc.VK_ESCAPE)
        win.focus("back to Overview", "settings", "3,028", "设置")
        require(not cache.exists(), "Settings triggered quota lookup")
        win.layout(1280)
        win.click("筛选")
        win.click("自定义")
        win.see("custom draft", "应用", contains=["开始日期"], absent=["30 秒", "30 s"])
        win.ctrl(",")
        win.focus("Ctrl+, from custom range", "settings-back")
        win.key(wc.VK_ESCAPE)
        nodes = win.see("draft restored", "应用", contains=["开始日期"])
        require([n["name"] for n in nodes if n["focused"]] == ["自定义"], "Draft lost focus")
        win.click("清除筛选")
        win.click("应用")
        win.see("applied all", "3,028")
        require(json.loads(prefs.read_bytes())["auto_refresh_ms"] == 30_000, "Reset changed interval")
        win.click("用量记录")
        win.click("趋势与排行")
        rank = "模型 · ties"
        win.see("model ranking", rank)
        win.click(rank, reveal(win, rank))
        win.see("drilled", "撤销钻取", contains=["2,860"])
        win.click("设置")
        win.key(wc.VK_ESCAPE)
        win.see("drill restored", "撤销钻取", contains=["2,860"])
        win.click("会话")
        win.click("最近会话")
        win.click("下一页")
        win.see("directory page two", "第 2 页 · 20 个会话")
        win.click("设置")
        win.key(wc.VK_ESCAPE)
        win.see("session cursor restored", "第 2 页 · 20 个会话")
        original = seed(cache)
        win.click("额度")
        win.see("cached", "显示邮箱 · Codex", "67%")
        win.click("显示邮箱 · Codex")
        until("Email did not open", lambda: any(n["name"] == "隐藏邮箱 · Codex" for n in win.snapshot()))
        win.click("设置")
        win.ctrl("R")
        win.see("no quota in settings", "界面语言 · Ctrl+L · 简体中文", absent=["67%", "隐藏邮箱 · Codex"])
        require(cache.read_bytes() == original, "Quota cache changed in settings")
        win.key(wc.VK_ESCAPE)
        win.see("masked again", "显示邮箱 · Codex", absent=["隐藏邮箱 · Codex"])
        win.click("总览")
        win.see("before external write", "3,028")
        win.click("设置")
        change_one_token(db, 1)
        win.ctrl("R")
        if args.timer:
            started = monotonic()
            sleep(31)
            receipt["paused_seconds"] = monotonic() - started
        win.key(wc.VK_ESCAPE)
        win.see("stale report", "重新加载", "3,028")
        win.click("重新加载")
        win.focus("reloaded", "refresh", "3,029", absent=["重新加载"])
        change_one_token(db, -1)
        if args.timer:
            started = monotonic()
            win.see("resumed timer reads the new commit", "3,028", absent=["3,029"], timeout=40)
            elapsed = monotonic() - started
            receipt["resumed_seconds"] = elapsed
            require(elapsed >= 27, "Early reload from a leftover timer")
    recovery(args, env, receipt, prefs)
    if args.legacy:
        round_trip(args, env, receipt, prefs)


def round_trip(args, env, receipt, prefs):
    check_exe(args.legacy)
    receipt["legacy_sha256"] = digest(args.legacy)
    with opened(args, env, receipt) as win:
        win.click("设置")
        win.click("外观")
        win.click("主题")
        win.click("跟随系统")
    first = json.loads(prefs.read_bytes())
    require(first["theme"] == first["follow_system_theme"], "No fallback for legacy client")
    with launch(args.legacy, env) as pid:
        old = ShellWindow(pid, env, args.out, receipt)
        old.layout(1280)
        old.see("legacy reads fallback", "3,028", "深色模式" if first["theme"] == "light" else "浅色模式")
        old.click("English")
        old.see("legacy locale change", "Overview")
        old.close()
    with opened(args, env, receipt) as win:
        win.click("Settings")
        win.click("Appearance")
        nodes = win.see("language-only change keeps following", "Theme · Ctrl+T · System")
        require(any("System" in n["name"] for n in nodes if n["id"] == "theme"),
                "Legacy locale change disabled follow")
    with launch(args.legacy, env) as pid:
        old = ShellWindow(pid, env, args.out, receipt)
        old.layout(1280)
        old.click("Dark mode" if first["theme"] == "light" else "Light mode")
        old.see("legacy theme change", "Light mode" if first["theme"] == "light" else "Dark mode")
        old.close()
    with opened(args, env, receipt) as win:
        win.click("Settings")
        win.click("Appearance")
        nodes = win.see("legacy manual theme wins", contains=["Theme · Ctrl+T"])
        chosen = "Dark" if first["theme"] == "light" else "Light"
        require(any(chosen in n["name"] for n in nodes if n["id"] == "theme"),
                "Manual selection lost")
        win.capture(1280, chosen.lower(), "manual-override")


def recovery(args, env, receipt, prefs):
    invalid = b'{"theme":'
    prefs.write_bytes(invalid)
    with opened(args, env, receipt) as win:
        win.click("设置")
        win.see("protected", "重新读取", contains=["偏好只读"])
        win.ctrl("L")
        win.click("Read again")
        win.see("still damaged", "重新读取")
        require(prefs.read_bytes() == invalid, "Damaged settings must be preserved")
        repaired = {"locale": "en", "theme": "dark", "future": 10 ** 28 + 1}
        prefs.write_text(json.dumps(repaired), encoding="utf8")
        win.click("重新读取")
        win.see("valid reread", "Language · Ctrl+L · English", absent=["Read again"])
        lock = win32file.CreateFile(str(prefs), wc.GENERIC_READ, wc.FILE_SHARE_READ, None,
                                    wc.OPEN_EXISTING, 0, None)
        try:
            win.ctrl("L")
            win.see("write failure", "重试保存", contains=["仅本次生效"])
            require(json.loads(prefs.read_bytes()) == repaired, "Failed write replaced old bytes")
        finally:
            lock.Close()
        win.click("重试保存")
        win.see("retry saved", "界面语言 · Ctrl+L · 简体中文", absent=["重试保存"])
        saved = json.loads(prefs.read_bytes())
        require(saved["locale"] == "zh" and saved["future"] == repaired["future"], "Retry lost data")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--legacy", type=lambda p: Path(p).resolve(), help="Isolated #99 native Release")
    checks = parser.add_mutually_exclusive_group()
    checks.add_argument("--pages", action="store_true", help="Restore focus to report controls")
    checks.add_argument("--records", action="store_true", help="Return from Settings to record controls")
    checks.add_argument("--scope", action="store_true", help="Restore the long applied scope")
    checks.add_argument("--returns", action="store_true", help="Exercise stale reports and editor focus")
    checks.add_argument("--timer", action="store_true", help="Exercise two real 30 s intervals")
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
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                if args.pages:
                    page_return(args, env, receipt)
                elif args.records:
                    record_return(args, env, db, receipt)
                elif args.scope:
                    scope_return(args, env, db, receipt)
                elif args.returns:
                    return_paths(args, env, db, receipt)
                else:
                    exercise(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        images = receipt["images"]
        require(len({image["file"] for image in images}) == len(images)
                and all(image["sha256"] == digest(args.out / image["file"]) for image in images),
                "Missing, overwritten or duplicate settings capture")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
