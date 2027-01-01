"""Every combination of language, theme, text size and width for the reworked views.

    python -B acceptance_matrix.py --exe ... --db ... --out ... [--contrast] [--widths 720 1280]

Runs on a private desktop, also through at_dpi.py. Each window saves Overview, the calendar,
the font list and the three settings pages. Text and control edges are measured where the theme
has fixed colours. --contrast needs the diagnostic build of README.md and only saves the images.
"""
import argparse
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32con as wc
import win32gui as gui

# First, so that records_window comes from this directory and not from spec-77.
from calendar_window import CalendarWindow
from acceptance_foreground import DAYS, PANELS, TOTAL, judged
from overview_window import composed
from popover_window import by_id
from shell_window import USER, assert_private, check_exe, digest, fixture, launch, private_desktop, require, save, until

SIZES = {"standard": (14, 100), "largest": (20, 150)}


def captured(win, name, theme, view, measure):
    for _ in range(20):
        nodes = win.snapshot()
        sleep(.15)
        if nodes == win.snapshot():
            break
    image = win.frame(name)
    shot = win.receipt["images"][-1]
    ids = by_id(nodes)
    # Nothing may be wider than the window, in any combination. Rows scrolled out of view are left
    # out: GPUI keeps reporting old positions for them and does not mark them as offscreen.
    left, top = gui.ClientToScreen(win.hwnd, (0, 0))
    width, height = win.size()
    outside = [n["name"] for n in nodes if n["name"] and not n["offscreen"] and n["role"] != "ControlType.Window"
               and n["y"] + n["height"] / 2 > top and n["y"] - n["height"] / 2 < top + height
               and (n["left"] < left - 1 or n["right"] > left + width + 1)]
    require(not outside, f"{name}: wider than the window: {outside[:4]}")
    if view in PANELS:
        require(PANELS[view] in ids, f"{name}: {view} is not open")
    if measure:
        record = dict(nodes=nodes, dpi=win.dpi, origin=gui.ClientToScreen(win.hwnd, (0, 0)))
        results, problems = judged(image, record, theme, view)
        shot.update(texts=len(results["text"]), lowest_text=min((t["ratio"] for t in results["text"]), default=None),
                    lowest_edge=min((e["ratio"] for e in results["edges"].values()), default=None))
        # The largest text leaves few complete labels, and the chart may be below the fold.
        problems = [p for p in problems if not p.startswith(("可核对的文字太少", "没有焦点", "图形"))]
        win.receipt["problems"] += [f"{name}: {p}" for p in problems]


def views(win, args, prefix, theme, language, width):
    measure = not args.contrast
    if "settings-back" in by_id(win.snapshot()):
        win.press_id("settings-back")
    win.layout(width)
    win.see("overview", TOTAL)
    captured(win, f"{prefix}-{width}-overview", theme, "overview", measure)
    win.press_id("custom")
    until("Calendar did not open", lambda: "range-calendar" in by_id(win.snapshot()))
    captured(win, f"{prefix}-{width}-calendar", theme, "calendar", measure)
    win.key(wc.VK_ESCAPE)
    win.press_id("settings")
    until("Settings did not open", lambda: "settings-back" in by_id(win.snapshot()))
    for page in ("general", "data", "appearance"):
        win.press_id(page)
        sleep(.3)
        captured(win, f"{prefix}-{width}-{page}", theme, "settings-" + page, measure)
    win.choose_id("font-family")
    until("Font list did not open", lambda: "font-list" in by_id(win.snapshot()), timeout=15)
    captured(win, f"{prefix}-{width}-font", theme, "font", measure)
    win.key(wc.VK_ESCAPE)


def collect(args, receipt, work):
    themes = ("dark", "light") if args.contrast else ("light", "dark", "oled")
    for size in args.sizes:
        text, scale = SIZES[size]
        for language in ("zh", "en"):
            for theme in themes:
                prefix = f"{language}-{'contrast-' if args.contrast else ''}{theme}-{text}-{scale}"
                env, db = fixture(args.db, work / prefix)
                if args.contrast:
                    env = dict(env, CALENDAR_TWO_COLOURS="1")
                composed(db, DAYS)
                save(db.parent / "desktop.json", dict(
                    locale=language, theme="light" if theme == "light" else "dark", oled_black=theme == "oled",
                    backdrop="solid", text_size=text, ui_scale=scale, auto_refresh_ms=0, filter={"timezone": "UTC"}))
                with launch(args.exe, env) as pid:
                    win = CalendarWindow(pid, env, args.out, receipt)
                    receipt["dpi"] = win.dpi
                    with win.observer():
                        win.see("started", TOTAL)
                        win.capture_overview = lambda *_, **__: None
                        win.private_input(args.desktop, "dark", "solid")
                        for width in args.widths:
                            views(win, args, prefix, theme, language, width)
                        win.close()
                print(prefix, len(receipt["images"]), flush=True)
                receipt["steps"].clear()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--contrast", action="store_true", help="Diagnostic build with two system colours")
    parser.add_argument("--widths", type=int, nargs="+", default=(720, 1280, 1920))
    parser.add_argument("--sizes", nargs="+", choices=SIZES, default=tuple(SIZES))
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        return private_desktop()
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, lane="private-desktop", windows=sys.getwindowsversion().build,
                   simulated_contrast=args.contrast, exe_sha256=digest(args.exe), input_sha256=digest(args.db),
                   launches=[], steps=[], images=[], problems=[])
    anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
    try:
        with TemporaryDirectory() as work:
            collect(args, receipt, Path(work))
        receipt["passed"] = not receipt["problems"]
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        gui.DestroyWindow(anchor)
        receipt["steps"] = [step["step"] for step in receipt["steps"]]
        save(args.out / "receipt.json", receipt)
    print(json.dumps(receipt["problems"][:30], ensure_ascii=False))
    return not receipt["passed"]


if __name__ == "__main__":
    sys.exit(main())
