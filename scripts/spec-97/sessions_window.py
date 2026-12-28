"""Check GPUI Sessions on a private, non-input desktop using disposable #98 copies."""
import argparse
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32con as wc
import win32gui as gui

from reading_window import opened
from shell_window import (USER, assert_private, check_exe, digest, fixture,
                          private_desktop, require, save)
from first_window import change_one_token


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


def changed_rank(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid",
         auto_refresh_ms=0, range_preset="all", filter={"timezone": "UTC"}))
    with opened(args, env, receipt, "dark") as win:
        win.click("会话")
        win.see("Token ranking", "活动与排行", contains=["3,028 Token"])
        first, nodes = reveal(win, "打开会话 1 · ")
        win.click(first, nodes)
        win.see("Exact members", "返回会话排行", "下一页", contains=["codex:tied:00:24"])
        win.click("下一页")
        win.see("Member tail", "上一页", contains=["codex:tied:00:04"])
        change_one_token(db, 1)
        win.key(wc.VK_ESCAPE)
        nodes = win.see("Reject old ranking on return", "重新读取会话",
                        absent=["返回会话排行", first])
        require(not any(n["name"].startswith("打开会话 ") for n in nodes),
                "A stale rank remained in the automation tree")
        win.shot("expired", 1280, "dark")
        win.click("重新读取会话", nodes)
        win.see("New snapshot", "活动与排行", contains=["3,029 Token"])
        reveal(win, "打开会话 1 · ")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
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
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            require(db.is_relative_to(Path(work)), "Expected a disposable database copy")
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                changed_rank(args, env, db, receipt)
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
