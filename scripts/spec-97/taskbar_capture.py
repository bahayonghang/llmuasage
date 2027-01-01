"""Record this application's own button on the real taskbar, and its Alt+Tab entry.

Needs --foreground and the user's consent. Nothing is pressed for the user: Alt+Tab is held
by hand during a countdown. Only the button's rectangle is read from the screen. UI Automation
is asked for our AppUserModelID alone, so no other application's title is read or stored.
"""
import argparse
import ctypes
from contextlib import ExitStack
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import monotonic, sleep

from PIL import Image, ImageChops, ImageStat
import win32con as wc
import win32gui as gui

import shell_material as material
from first_window import GET_BITS
from shell_foreground import interactive_launcher
from shell_window import USER, ShellWindow, check_exe, digest, fixture, launch, require, save, until

APP = "com.bahayonghang.llmusage"
ICON = Path(__file__).resolve().parents[2] / "desktop/native/packaging/icon.ico"
# Logical icon sizes: small and normal taskbars, then the Alt+Tab caption.
SIZES = (16, 20, 24, 32)
LIMIT = 24  # Mean channel difference, as in icon_window.py.

FIND = r"""
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Native {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string name, string title);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
}
'@
[void][Native]::SetThreadDpiAwarenessContext([IntPtr](-4))
$key = [System.Windows.Automation.AutomationElement]::__KEY__Property
$condition = [System.Windows.Automation.PropertyCondition]::new($key, '__VALUE__')
$found = foreach ($class in '__CLASSES__'.Split(',')) {
  $window = [IntPtr]::Zero
  while (($window = [Native]::FindWindowEx([IntPtr]::Zero, $window, $class, $null)) -ne [IntPtr]::Zero) {
    if (-not [Native]::IsWindowVisible($window)) { continue }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $bounds = $root.Current.BoundingRectangle
    $items = @()
    foreach ($node in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)) {
      $r = $node.Current.BoundingRectangle
      if (-not $r.IsEmpty -and $r.Width -gt 0) { $items += ,@($r.Left, $r.Top, $r.Right, $r.Bottom) }
    }
    [ordered]@{class=$class; bounds=@($bounds.Left, $bounds.Top, $bounds.Right, $bounds.Bottom); items=$items}
  }
}
ConvertTo-Json -InputObject @($found) -Depth 5 -Compress
"""


def say(text):
    print("[任务栏取证] " + text, flush=True)


def find(key, value, classes):
    """Rectangles of exactly matching elements. Other names never leave the query."""
    script = FIND.replace("__KEY__", key).replace("__VALUE__", value).replace("__CLASSES__", ",".join(classes))
    raw = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script], capture_output=True,
                         timeout=15, creationflags=subprocess.CREATE_NO_WINDOW)
    require(not raw.returncode, "UIA 查询失败：" + raw.stderr.decode("utf-8", "replace")[:300])
    return json.loads(raw.stdout.decode("utf-8-sig") or "[]")


def taskbar_buttons():
    return [item for bar in find("AutomationId", "Appid: " + APP, ("Shell_TrayWnd", "Shell_SecondaryTrayWnd"))
            for item in bar["items"]]


def screen(box):
    """Composited pixels of one small rectangle."""
    left, top, right, bottom = [round(v) for v in box]
    width, height = right - left, bottom - top
    require(0 < width <= 2000 and 0 < height <= 1200, f"不合理的截取范围 {box}")
    material.require_input_desktop()
    with ExitStack() as resources:
        dc = gui.GetDC(0)
        resources.callback(gui.ReleaseDC, 0, dc)
        target = gui.CreateCompatibleDC(dc)
        resources.callback(gui.DeleteDC, target)
        bitmap = gui.CreateCompatibleBitmap(dc, width, height)
        resources.callback(gui.DeleteObject, bitmap)
        resources.callback(gui.SelectObject, target, gui.SelectObject(target, bitmap))
        gui.BitBlt(target, 0, 0, width, height, dc, left, top, wc.SRCCOPY)
        data = ctypes.create_string_buffer(width * height * 4)
        require(GET_BITS(int(bitmap), len(data), data) == len(data), "Expected 32-bit screen pixels")
        return Image.frombytes("RGB", (width, height), data, "raw", "BGRX")


def source_icon(size):
    with Image.open(ICON) as file:
        # Take the exact size when it exists, otherwise the next larger one like the shell.
        sizes = sorted(s for s, _ in file.info["sizes"])
        file.size = (next((s for s in sizes if s >= size), sizes[-1]),) * 2
        return file.convert("RGBA").resize((size, size), Image.Resampling.LANCZOS)


def match(image, dpi, icon=source_icon):
    """Find the packaged icon anywhere in a small picture. Lower is closer."""
    image = image.convert("RGB")
    best = None
    for logical in SIZES:
        size = round(logical * dpi / 96)
        if size > min(image.size):
            continue
        drawn = icon(size)
        solid = drawn.getchannel("A").point(lambda v: 255 if v > 200 else 0)
        for left in range(image.width - size + 1):
            for top in range(image.height - size + 1):
                region = image.crop((left, top, left + size, top + size))
                difference = ImageStat.Stat(ImageChops.difference(region, drawn.convert("RGB")), solid)
                mean = sum(difference.mean) / 3
                if best is None or mean < best["difference"]:
                    best = dict(difference=round(mean, 2), size=size, at=[left, top])
    return best


def icon_strip(image, dpi):
    """The icon is centred in the button. Limiting the search keeps it fast."""
    side = min(round(52 * dpi / 96), image.width), min(round(52 * dpi / 96), image.height)
    left = (image.width - side[0]) // 2 if image.width < 2 * side[0] else 0
    top = (image.height - side[1]) // 2
    return image.crop((left, top, left + side[0], top + side[1]))


def taskbar(args, win, receipt):
    buttons = until("任务栏上没有出现 llmusage 按钮", taskbar_buttons, timeout=15)
    sleep(1)  # The button slides in.
    receipt["taskbar"] = []
    for index, box in enumerate(taskbar_buttons()):
        monitor_dpi = ctypes.c_uint()
        import win32api
        monitor = win32api.MonitorFromPoint((round(box[0]) + 4, round(box[1]) + 4))
        ctypes.WinDLL("shcore").GetDpiForMonitor(ctypes.c_void_p(int(monitor)), 0, ctypes.byref(monitor_dpi),
                                                 ctypes.byref(ctypes.c_uint()))
        picture = screen(box)
        file = args.out / f"taskbar-{index + 1}.png"
        picture.save(file)
        picture.resize((picture.width * 4, picture.height * 4), Image.Resampling.NEAREST).save(
            args.out / f"taskbar-{index + 1}-4x.png")
        result = dict(file=file.name, sha256=digest(file), button=box, dpi=monitor_dpi.value,
                      match=match(icon_strip(picture, monitor_dpi.value), monitor_dpi.value))
        receipt["taskbar"].append(result)
        say(f"任务栏按钮 {index + 1}：与源图标平均通道差 {result['match']['difference']}（上限 {LIMIT}）")
    require(buttons and receipt["taskbar"], "任务栏按钮在采集前消失")


def switcher(args, receipt):
    say("请按住 Alt 再按一下 Tab，并一直按住 Alt，直到看到“已采集”。")
    for left in range(args.countdown, 0, -1):
        print(f"  {left}…", flush=True)
        sleep(1)
    classes = ("XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "TaskSwitcherWnd")
    views = []
    deadline = monotonic() + 12
    while monotonic() < deadline and not views:
        views = [v for v in find("Name", "llmusage", classes) if v["bounds"][2] > v["bounds"][0]]
    require(views, "没有发现任务切换界面。请确认一直按住 Alt")
    items = [item for view in views for item in view["items"]]
    dpi = receipt["dpi"]
    if items:
        box = max(items, key=lambda i: (i[2] - i[0]) * (i[3] - i[1]))
        picture = screen(box)
        say("已采集自己窗口的那一项，可以松开 Alt。")
    elif args.switcher_region:
        picture = screen(views[0]["bounds"])
        say("已采集整个切换器，可以松开 Alt。图中可能含其他窗口的标题，只留在本机，提交前请先裁剪。")
    else:
        raise RuntimeError("切换器里找不到 llmusage 一项。可加 --switcher-region 采集整个切换器，图中会含其他窗口标题")
    file = args.out / ("alt-tab.png" if items else "alt-tab-region-private.png")
    picture.save(file)
    # The caption with the icon is the top strip of the entry.
    head = picture.crop((0, 0, min(picture.width, round(72 * dpi / 96)), min(picture.height, round(56 * dpi / 96))))
    receipt["alt_tab"] = dict(file=file.name, sha256=digest(file), own_entry=bool(items),
                              match=match(head, dpi) if items else None)
    if items:
        say(f"Alt+Tab：与源图标平均通道差 {receipt['alt_tab']['match']['difference']}（上限 {LIMIT}）")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--foreground", action="store_true", required=True,
                        help="The user agreed to open a window and read its taskbar button")
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--skip-alt-tab", action="store_true")
    parser.add_argument("--switcher-region", action="store_true",
                        help="Keep the whole switcher if our entry cannot be found. May show other titles")
    parser.add_argument("--countdown", type=int, default=5)
    args = parser.parse_args()
    check_exe(args.exe)
    require(not args.out.is_relative_to(Path(__file__).resolve().parents[2]), "Save raw images outside the worktree")
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    material.require_input_desktop()
    require(not taskbar_buttons(), "任务栏上已有 llmusage（正在运行或已固定）。请先退出或取消固定，否则看到的可能是另一份程序的图标")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, lane="foreground", windows=sys.getwindowsversion().build, exe_sha256=digest(args.exe),
                   icon_sha256=digest(ICON), limit=LIMIT, launches=[], steps=[], images=[])
    try:
        with TemporaryDirectory() as folder, interactive_launcher(None, wait_timeout=90):
            env, _ = fixture(args.db, Path(folder))
            with launch(args.exe, env) as pid:
                win = ShellWindow(pid, env, args.out, receipt)
                receipt["dpi"] = win.dpi
                win.see("started", "3,028")
                taskbar(args, win, receipt)
                if not args.skip_alt_tab:
                    try:
                        switcher(args, receipt)
                    except (RuntimeError, subprocess.TimeoutExpired) as error:
                        receipt["alt_tab"] = dict(error=str(error)[:300])
                        say(str(error)[:300])
                # The user may still be in the switcher. Closing needs no focus.
                gui.PostMessage(win.hwnd, wc.WM_CLOSE, 0, 0)
        shots = [*receipt["taskbar"], *([] if args.skip_alt_tab else [receipt["alt_tab"]])]
        receipt["passed"] = all((shot.get("match") or {}).get("difference", 255) < LIMIT for shot in shots)
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        say("提前结束：" + receipt["error"][:300])
    finally:
        receipt["steps"] = [step["step"] for step in receipt["steps"]]
        save(args.out / "receipt.json", receipt)
    say("通过。" if receipt["passed"] else "需要人工查看，见 " + os.path.basename(args.out) + "/receipt.json。")
    return 0 if receipt["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
