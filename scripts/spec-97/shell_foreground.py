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
        require(after_corner in (0, None), f"Expected DWMWCP_DEFAULT (0) after leaving Acrylic, got {after_corner}")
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
        with TemporaryDirectory() as folder, foreground_launcher(args.cua_socket) as launchers:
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
            for theme, backdrop, opts in specs:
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
                observe_corner_restore(args, proof, launchers, Path(folder) / "corner-restore")
                dark, light = by_label["dark-mica"], by_label["light-mica"]
        require(dark["origin"] == light["origin"] and dark["dpi"] == light["dpi"],
                "Foreground themes were not on the same background")
        proof["matched"] = True
    finally:
        save(args.out / "material.json", proof)


if __name__ == "__main__":
    main()
