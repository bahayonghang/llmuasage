"""Collect composited pixels of Overview, both popovers and Settings in one short session.

--foreground takes the focus for about three minutes, so ask the user first. The user hands
focus to the test launcher once. Input is only posted to our own window, only its client area
is read from the screen, and no system setting changes.

--dry-run walks the same steps on a private desktop with PrintWindow. It proves the script,
not the composited pixels. --recheck judges the saved images and bounds of an earlier run again.
"""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import monotonic, sleep

from PIL import Image
import win32api
import win32con as wc
import win32gui as gui

# First, so that records_window comes from this directory and not from spec-77.
from calendar_window import CalendarWindow, day
import acceptance_pixels as pixels
import shell_material as material
from first_window import attribute
from overview_window import composed
from popover_window import box, by_id
from shell_foreground import interactive_launcher
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)

# One round per window. Each translucent round has a solid one on the same wallpaper.
ROUNDS = [("light", "mica"), ("light", "solid"), ("dark", "mica"), ("dark", "acrylic"), ("dark", "solid"),
          ("oled", "mica")]
PAIRS = [("light-mica", "light-solid"), ("dark-mica", "dark-solid"), ("dark-acrylic", "dark-solid")]
PANELS = {"calendar": "range-calendar", "font": "font-picker"}
VIEWS = ("overview", "calendar", "settings-appearance", "font", "settings-data", "settings-general")
# Controls that need a visible boundary in each view. Plain text buttons have none by design.
EDGES = {"calendar": ("range-calendar", "range-since", "range-until"),
         "font": ("font-picker", "font-filter"),
         "settings-appearance": ("font-family", "number-font"),
         "settings-data": ("ssh-label", "ssh-target", "sync-days")}
TEXT_ROLES = tuple("ControlType." + role for role in ("Text", "Button", "RadioButton", "TabItem", "ListItem",
                                                      "DataItem", "Edit", "CheckBox", "StatusBar"))
DAYS = [(d, 900_000 + 23_000 * (d * 7 % 13), 260_000 + 9_000 * (d % 5), 130_000 + 7_000 * (d % 7)) for d in range(30)]
DAYS[11] = (11, 0, 0, 0)
del DAYS[17]
TOTAL = f"{sum(total for _, total, _, _ in DAYS):,}"


def say(text):
    print("[验收采集] " + text, flush=True)


class AcceptanceWindow(CalendarWindow):
    def centre(self, width):
        """Keep the whole client on the work area, where no taskbar covers it."""
        self.layout(width)
        left, top, right, bottom = win32api.GetMonitorInfo(win32api.MonitorFromWindow(self.hwnd))["Work"]
        outer = self.outer()
        require(outer[0] <= right - left and outer[1] <= bottom - top,
                f"工作区 {right - left}×{bottom - top} 放不下 {outer[0]}×{outer[1]} 的窗口")
        gui.SetWindowPos(self.hwnd, 0, left + (right - left - outer[0]) // 2, top + (bottom - top - outer[1]) // 2,
                         0, 0, wc.SWP_NOSIZE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        sleep(.3)

    def clear_pointer(self):
        """A pointer over the window would show hover colours and tooltips."""
        def outside():
            x, y = win32api.GetCursorPos()
            left, top, right, bottom = gui.GetWindowRect(self.hwnd)
            return not (left <= x < right and top <= y < bottom)
        if not outside():
            say("请把鼠标移到测试窗口之外（例如屏幕最右下角），不要点击。")
            until("鼠标一直停在测试窗口上", outside, timeout=20)
            sleep(.4)

    def settled(self, step, *required, **conditions):
        """Two equal readings in a row, so an animation or a late form cannot be measured."""
        nodes = self.see(step, *required, **conditions)
        for _ in range(20):
            sleep(.15)
            again = self.snapshot()
            if again == nodes:
                return nodes
            nodes = again
        raise RuntimeError(step + "：界面没有稳定下来")

    def take(self, name, width, nodes):
        self.check()
        if self.interactive:
            self.clear_pointer()
            image = material.pixels(self, width, 800)
        else:
            image = self.frame(name + "-raw")
            (self.out / (name + "-raw.png")).unlink()
            self.receipt["images"].pop()
        path = self.out / f"{name}.png"
        require(not path.exists(), "Repeated capture " + name)
        image.save(path)
        origin = gui.ClientToScreen(self.hwnd, (0, 0))
        record = dict(name=name, file=path.name, sha256=digest(path), client_px=image.size, origin=origin, dpi=self.dpi,
                      dwm_backdrop=attribute(self.hwnd, 38), dwm_dark=attribute(self.hwnd, 20),
                      foreground=self.interactive and self.unobscured(), nodes=nodes)
        self.receipt["captures"].append(record)
        save(self.out / "receipt.json", self.receipt)
        return record


def rectangle(node, record):
    left, top, right, bottom = box(node)
    x, y = record["origin"]
    return left - x, top - y, right - x, bottom - y


def contains(outer, inner, slack=1):
    return (outer[0] - slack <= inner[0] and outer[1] - slack <= inner[1]
            and inner[2] <= outer[2] + slack and inner[3] <= outer[3] + slack)


def judged(image, record, theme, view):
    """Every visible label, boundary, chart colour and focus ring of one capture."""
    nodes = record["nodes"]
    ids = by_id(nodes)
    scale = record["dpi"] / 96
    places = {key: rectangle(ids[key], record) for key in
              ("overview-viewport", "settings-list", "font-list", "reading-sheet", "navigation") if key in ids}
    panel = rectangle(ids[PANELS[view]], record) if view in PANELS else None
    page = places.get("overview-viewport") or places.get("settings-list")
    results, problems = dict(text=[], edges={}), []

    # A popover is the last part of the tree. Before it come the controls it covers.
    shown = nodes[[n["id"] for n in nodes].index(PANELS[view]) + 1:] if panel else nodes
    for node in shown:
        if node["offscreen"] or node["role"] not in TEXT_ROLES or not node["name"] or min(node["width"], node["height"]) < 4:
            continue
        area = rectangle(node, record)
        if panel:
            if not contains(panel, area) or (node["role"] == "ControlType.ListItem"
                                             and not contains(places["font-list"], area)):
                continue
        elif area[0] >= page[0] - 1 and not contains(page, area):
            # Above the page sits the header. Anything else is scrolled out.
            if area[3] > page[1]:
                continue
        if not contains((0, 0, *image.size), area):
            continue
        if node["id"] == "overview-trend":
            continue
        inset = 0 if node["role"] == "ControlType.Text" else 5 * scale
        found = pixels.text(image, (area[0] + inset, area[1] + inset, area[2] - inset, area[3] - inset), theme)
        if not found:
            continue
        icon = node["id"].startswith("caption-") or node["role"] == "ControlType.CheckBox"
        found.update(name=node["name"][:60], id=node["id"], kind=node["role"].split(".")[1], minimum=3 if icon else 4.5,
                     enabled=node["enabled"])
        results["text"].append(found)
        if found["ratio"] < found["minimum"]:
            problems.append(f"文字 {found['name']}：{found['ratio']}")
    if len(results["text"]) < 5:
        problems.append("可核对的文字太少")

    for key in EDGES.get(view, ()):
        if key not in ids:
            problems.append("缺少控件 " + key)
            continue
        area = rectangle(ids[key], record)
        if not panel and not contains(page, area):
            continue
        found = pixels.outline(image, area)
        if found["ratio"] < 3:
            found = pixels.inner_edge(image, area, theme) or found
        results["edges"][key] = found
        if found["ratio"] < 3:
            problems.append(f"边界 {key}：{found['ratio']}")

    focused = [n for n in nodes if n["focused"] and not n["offscreen"]]
    for node in focused:
        area = rectangle(node, record)
        # The marker of the selected category touches the left side of its ring.
        found = pixels.outline(image, area, spare=int(bool(node["selected"])))
        ring = pixels.rgb(pixels.INKS[theme]["input"])
        found.update(id=node["id"], focus_colour=pixels.near(found["ink"], ring, 40))
        results["focus"] = found
        if found["ratio"] < 3 or not found["focus_colour"]:
            problems.append(f"焦点 {node['id']}：{found['ratio']} {found['ink']}")
    if not focused:
        problems.append("没有焦点")

    if view == "overview":
        # Leave out the labels, the focus ring and the marker of the selected period.
        left, top, right, bottom = rectangle(ids["overview-trend"], record)
        edge = 8 * scale
        results["chart"] = pixels.fills(image, (left + edge, top + 44 * scale, right - edge, bottom - edge), theme)
        if not results["chart"]:
            problems.append("图形不在窗口内")
        for name, found in results["chart"].items():
            if found["ratio"] < 3:
                problems.append(f"图形 {name}：{found['ratio']}")
    return results, problems


def judge(out, receipt):
    """Replayable from the saved files alone."""
    images = {}
    receipt["problems"] = problems = []
    for record in receipt["captures"]:
        theme, backdrop, view = record["name"].split("-", 2)
        path = out / record["file"]
        require(digest(path) == record["sha256"], "Capture changed: " + path.name)
        with Image.open(path) as raw:
            image = images[record["name"]] = raw.convert("RGB")
        record["results"], found = judged(image, record, theme, view)
        problems += [f"{record['name']}：{text}" for text in found]
    records = {record["name"]: record for record in receipt["captures"]}
    receipt["opacity"] = {}
    for translucent, solid in PAIRS:
        for view, panel in PANELS.items():
            one, two = (records.get(f"{side}-{view}") for side in (translucent, solid))
            if not one or not two:
                problems.append(f"{translucent}-{view}：缺少对照")
                continue
            areas = [rectangle(by_id(r["nodes"])[panel], r) for r in (one, two)]
            if areas[0] != areas[1] or one["origin"] != two["origin"] or one["dpi"] != two["dpi"]:
                problems.append(f"{translucent}-{view}：两次采集的位置不同")
                continue
            # The caret blinks inside the focused field.
            mask = [rectangle(n, one) for n in one["nodes"] if n["focused"]]
            result = pixels.opacity(images[one["name"]], images[two["name"]], areas[0], mask)
            width, height = one["client_px"]
            scale = one["dpi"] / 96
            result["window"] = pixels.shows_material(images[one["name"]], images[two["name"]], (
                2, 100 * scale, 8 * scale, height - 100 * scale))
            result.update(dwm_backdrop=[one["dwm_backdrop"], two["dwm_backdrop"]])
            receipt["opacity"][f"{translucent}-{view}"] = result
            if not pixels.opaque(result):
                problems.append(f"{translucent}-{view}：浮层随背景变化 {result}")
            if receipt["lane"] == "foreground" and result["window"]["shared"] > .5:
                problems.append(f"{translucent}-{view}：窗口没有呈现材质，无法证明浮层不透明")
    everything = [t for r in receipt["captures"] for t in r["results"]["text"]]
    edges = [e for r in receipt["captures"] for e in r["results"]["edges"].values()]
    charts = [c for r in receipt["captures"] for c in r["results"].get("chart", {}).values()]
    rings = [r["results"]["focus"] for r in receipt["captures"] if "focus" in r["results"]]
    receipt["summary"] = {name: dict(count=len(items), lowest=min((i["ratio"] for i in items), default=None))
                          for name, items in (("text", everything), ("edges", edges), ("chart", charts), ("focus", rings))}
    receipt["matched"] = not problems and len(records) == len(ROUNDS) * len(VIEWS)
    return receipt["matched"]


def journey(win, prefix):
    """The same steps for every round, so a pair differs only in its background."""
    def name(view):
        return f"{prefix}-{view}"

    win.see("overview", TOTAL, "Token 趋势")
    win.centre(1280)
    chart = by_id(win.snapshot())["overview-trend"]
    win.press_at(chart["x"], chart["y"])
    win.key(wc.VK_HOME)
    for _ in range(3):
        win.key(wc.VK_RIGHT)
    win.take(name("overview"), 1280, win.settled("chart with focus", contains=["4 / 30"]))

    win.press_id("custom")
    win.enter("2026-05-08")
    win.key(wc.VK_RETURN)
    nodes = win.settled("calendar", contains=["2026 年 5 月"])
    require(day("2026-05-08") in by_id(nodes), "Calendar did not follow the typed date")
    win.take(name("calendar"), 1280, nodes)
    win.key(wc.VK_ESCAPE)

    win.press_id("settings")
    win.see("settings", "外观与排版")
    win.centre(1440)
    win.press_id("appearance")
    win.see("appearance", contains=["字号 ·"])
    win.take(name("settings-appearance"), 1440, win.settled("two columns"))
    win.press_id("font-family")
    until("字体列表没有读完", lambda: "font-list" in by_id(win.snapshot()), timeout=15)
    win.take(name("font"), 1440, win.settled("font list"))
    win.key(wc.VK_ESCAPE)
    win.press_id("data")
    until("表单没有读完", lambda: not any("…" in (n["name"] or "") for n in win.snapshot()
                                    if n["role"] == "ControlType.StatusBar"))
    win.take(name("settings-data"), 1440, win.settled("business forms", contains=["SSH"]))
    win.press_id("general")
    win.take(name("settings-general"), 1440, win.settled("general", contains=["语言"]))


@contextmanager
def opened(args, env, receipt, launchers):
    with launch(args.exe, env) as pid:
        win = AcceptanceWindow(pid, env, args.out, receipt)
        if launchers:
            win.interactive = True
            until("测试窗口没有取得前台", win.active, timeout=5)
        receipt["dpi"] = win.dpi
        with win.observer():
            win.see("started", TOTAL)
            if not launchers:
                win.private_input(args.desktop, "dark", "auto")
            yield win
            win.close()


def regain(launchers, timeout):
    """Only our launcher may start the window. Ask again if the user looked elsewhere."""
    material.require_input_desktop()
    if gui.GetForegroundWindow() in launchers:
        return
    gui.FlashWindow(launchers[0], True)
    say(f"前台已切走。请再点击一次“llmusage test launcher 1”窗口（最多等 {timeout} 秒）。")
    until("没有等到前台焦点", lambda: gui.GetForegroundWindow() in launchers, timeout=timeout)
    sleep(.3)


def collect(args, receipt, work, launchers):
    wanted = [r for r in ROUNDS if not args.only or "-".join(r) in args.only]
    for index, (theme, backdrop) in enumerate(wanted, 1):
        prefix = f"{theme}-{backdrop}"
        for attempt in (1, 2):
            say(f"{index}/{len(wanted)} {prefix}" + ("（重试）" if attempt > 1 else ""))
            env, db = fixture(args.db, work / f"{prefix}-{attempt}")
            composed(db, DAYS)
            save(db.parent / "desktop.json", dict(
                locale="zh", theme="light" if theme == "light" else "dark", oled_black=theme == "oled",
                backdrop=backdrop, surface_wash=50, solid_cleartype=False, auto_refresh_ms=0,
                filter={"timezone": "UTC"}, range_preset="all"))
            kept = len(receipt["captures"])
            try:
                if launchers:
                    regain(launchers, args.launcher_timeout)
                with opened(args, env, receipt, launchers) as win:
                    journey(win, prefix)
                if launchers:
                    until("测试窗口关闭后没有回到启动器", lambda: gui.GetForegroundWindow() in launchers, timeout=2)
                break
            except (RuntimeError, TimeoutError) as error:
                receipt["interruptions"].append(dict(round=prefix, attempt=attempt, error=str(error)[:400]))
                say(f"{prefix} 中断：{str(error)[:160]}")
                for record in receipt["captures"][kept:]:
                    (args.out / record["file"]).rename(args.out / f"interrupted-{attempt}-{record['file']}")
                del receipt["captures"][kept:]
                if attempt == 2 or not launchers:
                    raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    lane = parser.add_mutually_exclusive_group(required=True)
    lane.add_argument("--foreground", action="store_true", help="The user agreed to lend the foreground")
    lane.add_argument("--dry-run", action="store_true", help="Private desktop, no composited pixels")
    lane.add_argument("--recheck", type=lambda p: Path(p).resolve(), help="Judge the files of an earlier run again")
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve())
    parser.add_argument("--only", nargs="*", choices=["-".join(r) for r in ROUNDS], help="Collect these rounds only")
    parser.add_argument("--launcher-timeout", type=int, default=90)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.recheck:
        receipt = json.loads((args.recheck / "receipt.json").read_bytes())
        passed = judge(args.recheck, receipt)
        save(args.recheck / "recheck.json", receipt)
        print(json.dumps(dict(passed=passed, summary=receipt["summary"], problems=receipt["problems"][:20]),
                         ensure_ascii=False, indent=1))
        return not passed
    if not (args.exe and args.db and args.out):
        parser.error("--exe, --db and --out are required")
    if args.dry_run and not args.desktop:
        status = private_desktop()
        if (args.out / "receipt.json").exists():
            receipt = json.loads((args.out / "receipt.json").read_bytes())
            print(json.dumps({key: receipt.get(key) for key in ("matched", "error", "seconds", "summary", "problems")},
                             ensure_ascii=False, indent=1))
        return status
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    require(not args.out.is_relative_to(Path(__file__).resolve().parents[2]), "Save raw images outside the worktree")
    if args.dry_run:
        assert_private(args.desktop)
    else:
        material.require_input_desktop()
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(matched=False, lane="foreground" if args.foreground else "private-dry-run",
                   windows=sys.getwindowsversion().build, exe_sha256=digest(args.exe), input_sha256=digest(args.db),
                   advanced_effects=material.effects(), launches=[], steps=[], images=[], captures=[], interruptions=[])
    begin = monotonic()
    try:
        with TemporaryDirectory() as folder:
            if args.foreground:
                with interactive_launcher(None, wait_timeout=args.launcher_timeout) as launchers:
                    begin = monotonic()
                    collect(args, receipt, Path(folder), launchers)
            else:
                anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
                try:
                    collect(args, receipt, Path(folder), None)
                finally:
                    gui.DestroyWindow(anchor)
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        say("采集提前结束，已保存的图片仍可核对：" + receipt["error"][:200])
    finally:
        receipt["seconds"] = round(monotonic() - begin, 1)
        # The bounds used for judging are kept with each capture. Drop the bulky history.
        receipt["steps"] = [step["step"] for step in receipt["steps"]]
        judge(args.out, receipt)
        receipt["matched"] = receipt["matched"] and not receipt.get("error")
        save(args.out / "receipt.json", receipt)
    say(f"用时 {receipt['seconds']} 秒，{len(receipt['captures'])} 张图。" + ("全部通过。" if receipt["matched"] else
        f"有 {len(receipt['problems'])} 项需要查看，见 receipt.json。"))
    return 0 if receipt["matched"] else 1


if __name__ == "__main__":
    sys.exit(main())
