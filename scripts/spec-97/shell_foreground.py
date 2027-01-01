"""Compare native foreground GPUI materials in a dedicated, unlocked session.

Explicit --foreground consent is required. The optional CUA driver can focus
only the harness's own launcher. This probe never sends global keyboard or
mouse input, changes system preferences, or moves unrelated windows.
"""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
from time import sleep

import win32api
import win32con as wc
import win32gui as gui
import win32process

import shell_material as material
from shell_window import ShellWindow, fixture
from first_window import USER, check_exe, launch, require, until
from workload import digest, save


@contextmanager
def interactive_launcher(cua_socket, wait_timeout=60):
    """Show our own launcher normally and wait for user focus if a host holds the lock."""
    ready = threading.Event()
    launchers = []

    def pump():
        for i in range(2):
            hwnd = gui.CreateWindowEx(
                0,
                "STATIC",
                f"llmusage test launcher {i + 1}",
                wc.WS_OVERLAPPEDWINDOW,
                60 + 370 * i,
                60,
                360 if i == 0 else 320,
                110,
                0,
                0,
                0,
                None,
            )
            gui.ShowWindow(hwnd, wc.SW_SHOWNORMAL if i == 0 else wc.SW_SHOWNOACTIVATE)
            launchers.append(hwnd)
        ready.set()
        gui.PumpMessages()

    thread = threading.Thread(target=pump, daemon=True)
    thread.start()
    require(ready.wait(5), "Could not create foreground launcher")
    try:
        hwnd = launchers[0]
        require(win32process.GetWindowThreadProcessId(hwnd)[1] == os.getpid(), "Launcher owner changed")
        if gui.GetForegroundWindow() != hwnd:
            USER.SetForegroundWindow(hwnd)
        if gui.GetForegroundWindow() != hwnd and cua_socket:
            target = json.dumps({"pid": os.getpid(), "window_id": hwnd, "session": "llmusage-launch"})
            subprocess.run(
                ["cua-driver", "call", "--socket", cua_socket, "bring_to_front", target],
                check=True,
                stdout=subprocess.DEVNULL,
                timeout=10,
            )
        if gui.GetForegroundWindow() != hwnd:
            gui.FlashWindow(hwnd, True)
            print(
                f'[Track B] 请点击任务栏或屏幕左上角的 "llmusage test launcher 1" 窗口以授予前台焦点'
                f'（等待最多 {wait_timeout} 秒；点击后请保持鼠标不动、勿遮挡屏幕）...',
                flush=True,
            )
        until("Test launcher not foreground", lambda: gui.GetForegroundWindow() == hwnd, timeout=wait_timeout)
        print("[Track B] 前台焦点已就绪，开始自动采集...", flush=True)
        yield launchers
    finally:
        win32api.PostThreadMessage(thread.native_id, wc.WM_QUIT, 0, 0)
        thread.join(3)
        require(not thread.is_alive(), "Launcher did not exit")


def fit_on_monitor(win):
    """Center a resized non-default window on its current monitor when it overflows."""
    x, y = gui.ClientToScreen(win.hwnd, (0, 0))
    w, h = win.size()
    info = win32api.GetMonitorInfo(win32api.MonitorFromWindow(win.hwnd))
    bounds, work = info["Monitor"], info["Work"]
    if x < bounds[0] or y < bounds[1] or x + w > bounds[2] or y + h > bounds[3]:
        ow, oh = win.outer()
        nx = max(work[0], work[0] + (work[2] - work[0] - ow) // 2)
        ny = max(work[1], work[1] + (work[3] - work[1] - oh) // 2)
        gui.SetWindowPos(win.hwnd, 0, nx, ny, 0, 0, wc.SWP_NOSIZE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        sleep(.15)


def check_launcher(launchers):
    material.require_input_desktop()
    hwnd = gui.GetForegroundWindow()
    require(hwnd in launchers and win32process.GetWindowThreadProcessId(hwnd)[1] == os.getpid(),
            "Test launcher is no longer foreground")


def observe(args, proof, launchers, work, theme, backdrop, *,
            label=None, width=1280, solid_cleartype=False, reduce_transparency=False):
    env, db = fixture(args.db, work)
    cfg = {
        "theme": "dark" if theme == "oled" else theme,
        "backdrop": "auto" if args.mode == "baseline" and backdrop == "mica" else backdrop,
        "locale": "zh",
        "auto_refresh_ms": 0,
        "filter": {"timezone": "UTC"},
        "range_preset": "all",
        "window": "all",
    }
    if args.mode == "candidate":
        cfg["surface_wash"] = 50
        if theme == "oled":
            cfg["oled_black"] = True
        if solid_cleartype:
            cfg["solid_cleartype"] = True
        if reduce_transparency:
            cfg["reduce_transparency"] = True
    save(db.parent / "desktop.json", cfg)
    require(digest(db) == proof["input_sha256"] and digest(args.exe) == proof["hash"],
            "Changed input or executable")
    check_launcher(launchers)
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, proof)
        win.interactive = True
        until("Application did not take foreground", win.active, timeout=4)
        win.see(f"ready {label or theme} {backdrop}", "3,028", "模型", "来源")
        if win.size() != (round(width * win.dpi / 96), round(800 * win.dpi / 96)):
            win.resize(width)
        if width != 1280:
            fit_on_monitor(win)
        until("Client obstructed", lambda: win.unobscured() and all(win.input_state()), timeout=4)
        sleep(.65)
        cap = material.capture(
            win, theme, backdrop, args.out, label=label, width=width,
            solid_cleartype=solid_cleartype, reduce_transparency=reduce_transparency,
            legacy_baseline=(args.mode == "baseline"),
        )
        proof["captures"].append(cap)
        win.close()
    until("Lost test launcher", lambda: gui.GetForegroundWindow() in launchers, timeout=3)
    return cap


def observe_corner_restore(args, proof, launchers, work):
    """Verify Acrylic -> Mica transition inside one window restores DWMWCP_DEFAULT."""
    env, db = fixture(args.db, work)
    save(db.parent / "desktop.json", {
        "theme": "dark", "backdrop": "acrylic", "surface_wash": 50,
        "locale": "en", "auto_refresh_ms": 0,
        "filter": {"timezone": "UTC"}, "range_preset": "all", "window": "all",
    })
    check_launcher(launchers)
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, proof)
        win.interactive = True
        until("Application did not take foreground", win.active, timeout=4)
        win.see("ready corner restore", "3,028")
        if win.size() != win.pixels(1280):
            win.resize(1280)
        sleep(.65)
        before_backdrop = material.attribute(win.hwnd, 38)
        require(before_backdrop == 3, f"Expected Acrylic (3), got {before_backdrop}")
        win.invoke("settings")
        win.see("settings open", "Appearance & Typography")
        win.invoke("appearance")
        win.see("backdrop choices", "Mica", "Acrylic")
        win.invoke("backdrop-0")
        until("DWM did not switch to Mica", lambda: material.attribute(win.hwnd, 38) == 2, timeout=4)
        sleep(.3)
        after_corner = material.attribute(win.hwnd, 33)
        require(after_corner == 0, f"Expected DWMWCP_DEFAULT (0) after leaving Acrylic, got {after_corner}")
        proof["corner_restore"] = dict(
            before_dwm_backdrop=before_backdrop,
            after_dwm_backdrop=material.attribute(win.hwnd, 38),
            after_dwm_corner=after_corner,
        )
        win.close()
    until("Lost test launcher", lambda: gui.GetForegroundWindow() in launchers, timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--foreground", action="store_true", required=True,
                        help="Allow the harness to open its own foreground test windows")
    parser.add_argument("--mode", choices=("baseline", "candidate"), default="candidate")
    parser.add_argument("--cua-socket", help="Optional local driver for focusing the test launcher")
    parser.add_argument("--launcher-timeout", type=int, default=60,
                        help="Seconds to wait for the test launcher to receive foreground focus")
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda value: Path(value).resolve(), required=True)
    args = parser.parse_args()
    check_exe(args.exe)
    require(not args.out.is_relative_to(Path(__file__).resolve().parents[2]),
            "Save raw images outside the worktree")
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    material.require_input_desktop()
    proof = dict(matched=False, mode=args.mode, windows=sys.getwindowsversion().build,
                 hash=digest(args.exe), input_sha256=digest(args.db),
                 launches=[], steps=[], images=[], captures=[])
    args.out.mkdir(parents=True, exist_ok=False)
    try:
        with TemporaryDirectory() as folder, interactive_launcher(
            args.cua_socket, wait_timeout=args.launcher_timeout
        ) as launchers:
            if args.mode == "baseline":
                specs = [
                    ("dark", "auto", dict(label="dark-auto")),
                    ("dark", "solid", dict(label="dark-solid", solid_cleartype=True)),
                    ("light", "auto", dict(label="light-auto")),
                    ("light", "solid", dict(label="light-solid", solid_cleartype=True)),
                ]
            else:
                specs = [
                    ("dark", "mica", dict(label="dark-mica")),
                    ("dark", "mica_alt", dict(label="dark-mica-alt")),
                    ("dark", "acrylic", dict(label="dark-acrylic")),
                    ("dark", "solid", dict(label="dark-solid-instant", solid_cleartype=False)),
                    ("dark", "solid", dict(label="dark-solid-cleartype", solid_cleartype=True)),
                    ("dark", "acrylic", dict(label="dark-reduce-transparency", reduce_transparency=True)),
                    ("oled", "acrylic", dict(label="oled-pure-black")),
                    ("light", "mica", dict(label="light-mica")),
                    ("light", "mica_alt", dict(label="light-mica-alt")),
                    ("light", "acrylic", dict(label="light-acrylic")),
                    ("light", "solid", dict(label="light-solid-cleartype", solid_cleartype=True)),
                    ("dark", "mica", dict(label="dark-mica-720", width=720)),
                    ("dark", "mica", dict(label="dark-mica-1600", width=1600)),
                ]
            by_label = {}
            for idx, (theme, backdrop, opts) in enumerate(specs, 1):
                print(f"[Track B] [{idx}/{len(specs)}] {opts['label']}...", flush=True)
                work = Path(folder) / opts["label"]
                by_label[opts["label"]] = observe(args, proof, launchers, work, theme, backdrop, **opts)
            if args.mode == "baseline":
                material.verify_pair(by_label["dark-auto"], by_label["dark-solid"], legacy_baseline=True)
                material.verify_pair(by_label["light-auto"], by_label["light-solid"], legacy_baseline=True)
                dark, light = by_label["dark-auto"], by_label["light-auto"]
            else:
                material.verify_pair(by_label["dark-mica"], by_label["dark-solid-instant"])
                material.verify_pair(by_label["dark-mica"], by_label["dark-solid-cleartype"])
                material.verify_pair(by_label["dark-mica-alt"], by_label["dark-solid-cleartype"])
                material.verify_pair(by_label["dark-acrylic"], by_label["dark-solid-cleartype"])
                material.verify_pair(by_label["light-mica"], by_label["light-solid-cleartype"])
                material.verify_pair(by_label["light-mica-alt"], by_label["light-solid-cleartype"])
                material.verify_pair(by_label["light-acrylic"], by_label["light-solid-cleartype"])
                oled = by_label["oled-pure-black"]
                require(oled["dwm_dark"] == 1 and oled["dwm_backdrop"] in (0, 1),
                        f"Unexpected OLED DWM state: dark={oled['dwm_dark']} backdrop={oled['dwm_backdrop']}")
                for name in ("title", "header", "rail"):
                    require({tuple(c) for c in oled["samples"][name]} == {(0, 0, 0)},
                            f"Expected pure black OLED {name}, got {oled['samples'][name][:5]}")
                rt = by_label["dark-reduce-transparency"]
                require(rt["dwm_dark"] == 1 and rt["dwm_backdrop"] in (0, 1),
                        f"Unexpected reduce-transparency DWM state: dark={rt['dwm_dark']} backdrop={rt['dwm_backdrop']}")
                for name in ("title", "header", "rail"):
                    require({tuple(c) for c in rt["samples"][name]} == {(0x20, 0x20, 0x20)},
                            f"Expected solid dark {name} under reduce-transparency, got {rt['samples'][name][:5]}")
                for label in ("dark-mica-720", "dark-mica-1600"):
                    item = by_label[label]
                    require(item["dwm_backdrop"] == 2 and item["dwm_dark"] == 1,
                            f"Unexpected {label} DWM state: dark={item['dwm_dark']} backdrop={item['dwm_backdrop']}")
                print("[Track B] verifying Acrylic -> Mica corner restore...", flush=True)
                observe_corner_restore(args, proof, launchers, Path(folder) / "corner-restore")
                dark, light = by_label["dark-mica"], by_label["light-mica"]
        require(dark["origin"] == light["origin"] and dark["dpi"] == light["dpi"],
                "Foreground themes were not on the same background")
        proof["matched"] = True
        print(f"[Track B] PASS -> {args.out / 'material.json'}", flush=True)
    finally:
        save(args.out / "material.json", proof)


if __name__ == "__main__":
    main()
