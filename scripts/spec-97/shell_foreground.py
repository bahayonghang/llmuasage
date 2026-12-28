"""Compare native foreground GPUI materials in a dedicated, unlocked session.

Explicit --foreground consent is required. The optional CUA driver can focus
only the harness's own launcher. This probe never sends global keyboard or
mouse input, changes system preferences, or moves unrelated windows.
"""
import argparse
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32gui as gui
import win32process

import shell_material as material
from shell_window import ShellWindow, fixture
from first_window import USER, check_exe, foreground_launcher, launch, require, until
from workload import digest, save


def check_launcher(launchers):
    material.require_input_desktop()
    hwnd = gui.GetForegroundWindow()
    require(hwnd in launchers and win32process.GetWindowThreadProcessId(hwnd)[1] == os.getpid(),
            "Test launcher is no longer foreground")


def observe(args, proof, launchers, work, theme, backdrop):
    env, db = fixture(args.db, work)
    save(db.parent / "desktop.json", {
        "theme": theme, "backdrop": backdrop, "locale": "zh", "auto_refresh_ms": 0,
        "filter": {"timezone": "UTC"}, "range_preset": "all", "window": "all",
    })
    require(digest(db) == proof["input_sha256"] and digest(args.exe) == proof["hash"],
            "Changed input or executable")
    check_launcher(launchers)
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, proof)
        win.interactive = True
        until("Application did not take foreground", win.active, timeout=4)
        win.see(f"ready {theme} {backdrop}", "3,028", "模型", "来源")
        if win.size() != win.pixels(1280):
            win.resize(1280)
        until("Client obstructed", lambda: win.unobscured() and all(win.input_state()), timeout=4)
        # Let the OS transition finish after showing the new window. The
        # actual capture rechecks position, ownership, DPI, focus and z-order.
        sleep(.65)
        proof["captures"].append(material.capture(win, theme, backdrop, args.out))
        win.close()
    until("Lost test launcher", lambda: gui.GetForegroundWindow() in launchers, timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--foreground", action="store_true", required=True,
                        help="Allow the harness to open its own foreground test windows")
    parser.add_argument("--cua-socket", help="Optional local driver for focusing the test launcher")
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda value: Path(value).resolve(), required=True)
    args = parser.parse_args()
    check_exe(args.exe)
    require(not args.out.is_relative_to(Path(__file__).resolve().parents[2]),
            "Save raw images outside the worktree")
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    material.require_input_desktop()
    proof = dict(matched=False, windows=sys.getwindowsversion().build,
                 hash=digest(args.exe), input_sha256=digest(args.db),
                 launches=[], steps=[], images=[], captures=[])
    args.out.mkdir(parents=True, exist_ok=False)
    try:
        with TemporaryDirectory() as folder, foreground_launcher(args.cua_socket) as launchers:
            for theme in ("dark", "light"):
                for backdrop in ("auto", "solid"):
                    work = Path(folder) / f"{theme}-{backdrop}"
                    observe(args, proof, launchers, work, theme, backdrop)
        dark, dark_control, light, light_control = proof["captures"]
        material.verify_pair(dark, dark_control)
        material.verify_pair(light, light_control)
        require(dark["origin"] == light["origin"] and dark["dpi"] == light["dpi"],
                "Foreground themes were not on the same background")
        proof["matched"] = True
    finally:
        save(args.out / "material.json", proof)


if __name__ == "__main__":
    main()
