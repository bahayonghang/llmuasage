"""Upper bounds from a posted click to the pixels that answer it, for the Overview trend.

    python -B trend_feedback.py --exe ... --fixtures ... --out ... --profile stress --days 180

A private desktop has no display events, so nothing here is a presented frame time. The clock
starts before the click is posted and stops after PrintWindow returned the first frame with the
final pixels. The true moment lies between that read and the one before it. Both are kept.
"""
import argparse
from contextlib import closing
import json
import math
from pathlib import Path
import shutil
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

from PIL import Image
import win32api
import win32con as wc
import win32gui as gui

from fixtures import DB, digest, save, verify, workload
from overview_window import opened
from popover_window import by_id
from reading_window import ReadingWindow
from shell_window import USER, assert_private, check_exe, private_desktop, require
from status_window import pixels

ROUNDS = 24
NAMES = {"day": "日", "week": "周", "month": "月"}


def p95(values):
    return round(sorted(values)[math.ceil(.95 * len(values)) - 1], 1)


def spread(db, days):
    """The same events and totals over `days` consecutive UTC dates that end on 2026-12-03."""
    with closing(sqlite3.connect(db)) as conn, conn:
        before = conn.execute("SELECT count(*), sum(total_tokens) FROM usage_event").fetchone()
        conn.execute("""UPDATE usage_event SET
            event_at=date('2026-12-03', '-' || (rowid % :days) || ' days') || substr(event_at, 11),
            hour_start=date('2026-12-03', '-' || (rowid % :days) || ' days') || substr(hour_start, 11)""", dict(days=days))
        after = conn.execute("SELECT count(*), sum(total_tokens), count(DISTINCT date(event_at)) FROM usage_event").fetchone()
        require(after == (*before, days), f"Unexpected spread {after}")
    return before


def area(win, node, inset=0):
    x, y = gui.ScreenToClient(win.hwnd, (round(node["left"]), round(node["y"] - node["height"] / 2)))
    return x + inset, y + inset, x + round(node["width"]) - inset, y + round(node["height"]) - inset


def timed(win, key, read, regions):
    """Click one control and keep every distinct frame until nothing has changed for a while."""
    node = by_id(win.snapshot())[key]
    where = win32api.MAKELONG(*gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"]))))
    # The pointer is already there, so the hover colour does not count as an answer.
    gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, where)
    sleep(.35)

    def frame():
        begin = perf_counter()
        image = read()
        parts = {name: image.crop(box).tobytes() for name, box in regions.items()}
        return begin, perf_counter(), parts

    idle = frame()[2]
    start = perf_counter()
    gui.PostMessage(win.hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, where)
    gui.PostMessage(win.hwnd, wc.WM_LBUTTONUP, 0, where)
    frames = [frame()]
    changed = perf_counter()
    while perf_counter() - changed < .9 and perf_counter() - start < 20:
        frames.append(frame())
        if frames[-1][2] != frames[-2][2]:
            changed = perf_counter()
    final = frames[-1][2]
    row = dict(clicked=key, polls=len(frames), poll_ms=round((frames[-1][1] - frames[0][0]) * 1000 / len(frames), 2))
    for name in regions:
        require(final[name] != idle[name], f"{key}: {name} never changed")
        first = next(i for i, f in enumerate(frames) if f[2][name] != idle[name])
        last = next(i for i in range(len(frames)) if all(f[2][name] == final[name] for f in frames[i:]))
        row[name] = dict(first_ms=round((frames[first][1] - start) * 1000, 2),
                         final_ms=round((frames[last][1] - start) * 1000, 2),
                         unchanged_until_ms=round((frames[first - 1][0] - start) * 1000, 2) if first else 0)
    return row


def measure(args, work, receipt):
    env = workload.isolate(work / "profile")
    workload.check_folders(env)
    db = Path(env["LLMUSAGE_HOME"]) / DB
    shutil.copyfile(args.fixtures / args.profile / DB, db)
    records, tokens = spread(db, args.days)
    receipt.update(records=records, tokens=tokens)
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid", auto_refresh_ms=0,
                                          filter={"timezone": "UTC"}))
    # The large fixture is still loading when the startup frame is sampled for its palette.
    ReadingWindow.capture_overview = lambda self, *_, **__: None
    with opened(args, env, receipt) as win:
        nodes = win.see("daily", f"{tokens:,}", "Token 趋势", contains=["按日显示", f"/ {args.days}"], timeout=40)
        win.capture(1280, "dark", "daily")
        ids = by_id(nodes)
        choices = [ids["granularity-" + key] for key in ("day", "week")]
        regions = dict(control=None, chart=area(win, ids["overview-trend"], 6))
        with pixels(win) as read:
            for index in range(ROUNDS + 1):
                # Every other click returns to the days, the largest drawing and the widest query.
                key = "week" if index % 2 == 0 else "day"
                regions["control"] = area(win, choices[key == "week"])
                row = timed(win, "granularity-" + key, read, regions)
                nodes = win.see(f"{key} {index}", f"{tokens:,}", contains=["按周显示" if key == "week" else "按日显示"])
                row["round"] = index
                receipt["granularity"].append(row)
            win.capture(1280, "dark", "after-granularity")
            # Changing what the bars show reads nothing, so this is drawing alone.
            for index in range(ROUNDS + 1):
                key = ("basis-input-output", "basis-composition")[index % 2]
                regions["control"] = area(win, by_id(nodes)[key])
                row = timed(win, key, read, regions)
                row["round"] = index
                receipt["basis"].append(row)
    summary = {}
    for name, rows in (("granularity", receipt["granularity"]), ("basis", receipt["basis"])):
        kept = [r for r in rows if r["round"]]
        for target in ("all", *sorted({r["clicked"] for r in kept})):
            chosen = [r for r in kept if target in ("all", r["clicked"])]
            summary[f"{name}.{target}"] = dict(
                n=len(chosen), feedback_p95_ms=p95([r["control"]["first_ms"] for r in chosen]),
                selected_p95_ms=p95([r["control"]["final_ms"] for r in chosen]),
                chart_p95_ms=p95([r["chart"]["final_ms"] for r in chosen]),
                chart_max_ms=max(r["chart"]["final_ms"] for r in chosen),
                poll_p95_ms=p95([r["poll_ms"] for r in chosen]))
    receipt["summary"] = summary
    receipt["first"] = dict(granularity=receipt["granularity"][0], basis=receipt["basis"][0])
    feedback = summary["granularity.all"]
    require(feedback["n"] >= 20 and feedback["feedback_p95_ms"] <= 100, f"Feedback exceeds 100 ms: {feedback}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "fixtures", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--profile", choices=("main", "stress"), required=True)
    parser.add_argument("--days", type=int, choices=(90, 180), required=True)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if (args.out / "receipt.json").exists():
            receipt = json.loads((args.out / "receipt.json").read_bytes())
            print(json.dumps({k: receipt.get(k) for k in ("passed", "error", "summary")}, indent=1))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    verify(args.fixtures)
    require(USER.SetThreadDpiAwarenessContext(-4), "DPI awareness")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop", profile=args.profile,
                   days=args.days, launches=[], steps=[], images=[], granularity=[], basis=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                measure(args, Path(work), receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        receipt["steps"] = [step["step"] for step in receipt["steps"]]
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
