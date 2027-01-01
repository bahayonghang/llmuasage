"""Verify the GPUI shell on a private non-input desktop with the sealed edge DB.

Never switches desktops or injects global input. WM_* probes exercise owned
windows only. Real foreground Mica, Snap and keyboard input are separate checks.
"""
import argparse
import ctypes
from contextlib import closing, contextmanager
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import sys
from time import sleep

import win32api
import win32con as wc
import win32event
import win32gui as gui
import win32process

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spec-77"))
from first_window import USER, check_exe, launch, require, until, windows as owned_windows
from scope_window import ScopeWindow, assert_private, private_desktop
from workload import check_folders, digest, isolate, save
from shell_material import contrast_neutral, shell_contrast


class ShellWindow(ScopeWindow):
    def __init__(self, *args):
        super().__init__(*args)
        self.query = (self.query
                      .replace("'Name','ControlType'", "'Name','AutomationId','AcceleratorKey','ControlType'")
                      .replace("name=$c.Name;", """name=$c.Name; id=$c.AutomationId; key=$c.AcceleratorKey;
                         width=$c.BoundingRectangle.Width; height=$c.BoundingRectangle.Height;"""))

    def post_click(self, name, nodes):
        def named(node):
            label = node["name"] or ""
            return label == name or label.startswith(name + " · Ctrl+")
        node, = [n for n in nodes if named(n) and n["enabled"] and not n["offscreen"]
                 and n["role"] in ("ControlType.Button", "ControlType.TabItem",
                                   "ControlType.RadioButton", "ControlType.ListItem",
                                   "ControlType.CheckBox")]
        x, y = gui.ScreenToClient(self.hwnd, (round(node["x"]), round(node["y"])))
        w, h = self.size()
        require(self.owned() and 0 <= x < w and 0 <= y < h, "Control left the target client")
        pos = win32api.MAKELONG(x, y)
        for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                           (wc.WM_LBUTTONUP, 0)]:
            gui.PostMessage(self.hwnd, msg, state, pos)

    def capture(self, width, mode, panel=None):
        from PIL import Image, ImageStat
        from first_window import GET_BITS, attribute

        # Multiple private launches share one receipt and output directory.
        # Preserve every inactive frame, even for the same size and theme.
        label = panel
        sequence = 1
        while (self.out / f"{label + '-' if label else ''}{mode}-{width}x800.png").exists():
            require(panel, "Duplicate unlabelled screenshot")
            sequence += 1
            label = f"{panel}-{sequence}"
        self.check()
        w, h = self.pixels(width)
        require(self.size() == (w, h), f"Expected {w} x {h} client, got {self.size()}")
        clear = self.interactive and self.unobscured()
        backdrop = attribute(self.hwnd, 38)
        caption = attribute(self.hwnd, 20)
        dc = gui.GetWindowDC(self.hwnd)
        target = gui.CreateCompatibleDC(dc)
        bitmap = gui.CreateCompatibleBitmap(dc, w, h)
        previous = gui.SelectObject(target, bitmap)
        try:
            require(self.owned(), "Window lost before capture")
            require(USER.PrintWindow(self.hwnd, target, 3), "PrintWindow failed")
            data = ctypes.create_string_buffer(w * h * 4)
            require(GET_BITS(int(bitmap), len(data), data) == len(data), "Expected 32-bit device pixels")
            image = Image.frombytes("RGB", (w, h), data, "raw", "BGRX")
        finally:
            gui.SelectObject(target, previous)
            gui.DeleteObject(bitmap)
            gui.DeleteDC(target)
            gui.ReleaseDC(self.hwnd, dc)
        levels = ImageStat.Stat(image.convert("L"))
        require(levels.stddev[0] > 5, "Blank window capture")
        require((levels.mean[0] > 128) == (mode == "light"), f"Expected rendered {mode} theme")
        prefix = f"{label}-" if label else ""
        name = f"{prefix}{mode}-{width}x800.png"
        image.save(self.out / name)
        self.receipt["images"].append({
            "file": name, "client_px": [w, h], "mean_luma": levels.mean[0],
            "contrast": contrast_neutral(image, mode, series=panel is None),
            "foreground_clear": clear and self.unobscured(),
            "dwm_backdrop": backdrop, "dwm_dark_caption": caption,
            "sha256": digest(self.out / name),
            "step_count": len(self.receipt["steps"]),
        })

    def capture_overview(self, theme, backdrop, *, hovered=False, active=True):
        from PIL import Image

        panel = "solid" if backdrop == "solid" else "overview"
        require(self.input_state() == (active, active), "Unexpected input queue state")
        suffix = "-hover" if hovered else ("" if active else "-inactive")
        self.capture(1280, theme, panel + suffix)
        shot = self.receipt["images"][-1]
        path = self.out / shot["file"]
        shot["active"] = active
        with Image.open(path) as image:
            # A private non-input desktop can lack a live Mica renderer.
            mode = "auto" if shot["dwm_backdrop"] == 2 and backdrop == "auto" else "solid"
            shot["controls"] = shell_contrast(image, theme, mode, self.dpi, hovered=hovered, active=active)
        if hovered:
            self.check()
            gui.PostMessage(self.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(400, 100))
            sleep(.2)
            self.capture_overview(theme, backdrop)

    def private_input(self, desktop, theme, backdrop):
        # Windows can leave a new private UI queue inactive. Preserve that
        # observation before setting up keyboard tests on only this desktop.
        assert_private(desktop)
        require(not self.interactive, "Never take focus on the input desktop")
        if self.input_state() == (True, True):
            return
        self.capture_overview(theme, backdrop, active=False)
        self.check()
        caller = win32api.GetCurrentThreadId()
        win32process.AttachThreadInput(caller, self.thread, True)
        try:
            gui.SetActiveWindow(self.hwnd)
            gui.SetFocus(self.hwnd)
        finally:
            win32process.AttachThreadInput(caller, self.thread, False)
        until("Private input queue did not activate", lambda: self.input_state() == (True, True))
        sleep(.2)

    @contextmanager
    def hold(self, modifier, left):
        # Attach only two owned input queues on our private, non-input desktop.
        self.check()
        caller = win32api.GetCurrentThreadId()
        gui.PeekMessage(0, 0, 0, 0)
        win32process.AttachThreadInput(caller, self.thread, True)
        try:
            require(gui.GetFocus() == self.hwnd, "Wrong private focus target")
            state = (ctypes.c_ubyte * 256)()
            require(USER.GetKeyboardState(state), "Cannot read private input state")
            held = (ctypes.c_ubyte * 256)(*state)
            held[modifier] |= 128
            held[left] |= 128
            require(USER.SetKeyboardState(held), "Cannot set modifier")
            try:
                yield
            finally:
                require(USER.SetKeyboardState(state), "Cannot restore private input state")
        finally:
            # Alt+F4 can terminate the other queue while the modifier is held.
            if self.app.is_running():
                win32process.AttachThreadInput(caller, self.thread, False)

    def hit(self, x, y, expected):
        require(self.owned(), "Wrong target")
        pt = round(x * self.dpi / 96), round(y * self.dpi / 96)
        # GPUI v0.3.0 hit boxes use the position from the last pointer move.
        gui.SendMessage(self.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(*pt))
        screen = win32api.MAKELONG(*gui.ClientToScreen(self.hwnd, pt))
        actual = gui.SendMessage(self.hwnd, wc.WM_NCHITTEST, 0, screen)
        self.receipt.setdefault("hits", []).append([x, y, expected, actual])
        require(actual == expected, f"WM_NCHITTEST({x}, {y}) = {actual}, expected {expected}")
        return screen

    def resize_edges(self):
        self.check()
        left, top, right, bottom = gui.GetWindowRect(self.hwnd)
        mid_x, mid_y = (left + right) // 2, (top + bottom) // 2
        for x, y, code in [
            (left + 1, mid_y, wc.HTLEFT), (right - 2, mid_y, wc.HTRIGHT),
            (mid_x, top + 1, wc.HTTOP), (mid_x, bottom - 2, wc.HTBOTTOM),
        ]:
            actual = gui.SendMessage(self.hwnd, wc.WM_NCHITTEST, 0, win32api.MAKELONG(x, y))
            self.receipt.setdefault("edges", []).append([x - left, y - top, code, actual])
            require(actual == code, f"Edge {code} yielded {actual}")

    def nonclient(self, x, y, code, *, double=False):
        position = self.hit(x, y, code)
        gui.PostMessage(self.hwnd, wc.WM_NCLBUTTONDBLCLK if double else wc.WM_NCLBUTTONDOWN,
                        code, position)
        gui.PostMessage(self.hwnd, wc.WM_NCLBUTTONUP, code, position)

    def system_menu(self, keyboard):
        self.check()
        def menu():
            return any(gui.IsWindowVisible(h) and gui.GetClassName(h) == "#32768"
                       for h in owned_windows(self.app.pid))

        require(not menu(), "Stale popup before system menu")
        if keyboard:
            with self.hold(wc.VK_MENU, wc.VK_LMENU):
                flags = 1 | (win32api.MapVirtualKey(wc.VK_SPACE, 0) << 16) | (1 << 29)
                gui.PostMessage(self.hwnd, wc.WM_SYSKEYDOWN, wc.VK_SPACE, flags)
                gui.PostMessage(self.hwnd, wc.WM_SYSKEYUP, wc.VK_SPACE, flags | 0xC0000000)
                until("Alt+Space menu", menu, timeout=3)
        else:
            point = self.hit(300, 16, wc.HTCAPTION)
            gui.PostMessage(self.hwnd, wc.WM_NCRBUTTONDOWN, wc.HTCAPTION, point)
            gui.PostMessage(self.hwnd, wc.WM_NCRBUTTONUP, wc.HTCAPTION, point)
            until("Caption menu", menu, timeout=3)
        gui.PostMessage(self.hwnd, wc.WM_CANCELMODE, 0, 0)
        until("Popup did not close", lambda: not menu(), timeout=3)
        self.receipt.setdefault("menus", []).append("Alt+Space" if keyboard else "right click")

    def invoke(self, control, *, expanded=None):
        self.check()
        script = self.query.split("# A refresh")[0] + """
$key = [System.Windows.Automation.AutomationElement]::AutomationIdProperty
$condition = [System.Windows.Automation.PropertyCondition]::new($key, '__CONTROL__')
$nodes = $element.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
if ($nodes.Count -ne 1) { throw 'Nonunique AutomationId' }
$button = $nodes[0]
if ($button.Current.ProcessId -ne $element.Current.ProcessId) { throw 'Foreign control' }
if ('__EXPAND__') {
    $pattern = $button.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ('__EXPAND__' -eq 'Expand') { $pattern.Expand() } else { $pattern.Collapse() }
} else {
    $pat = $null
    if ($button.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pat)) {
        $pat.Select()
    } elseif ($button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pat)) {
        $pat.Toggle()
    } else {
        $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
}
""".replace("__CONTROL__", control)
        script = script.replace("__EXPAND__", "" if expanded is None else "Expand" if expanded else "Collapse")
        subprocess.run([self.ps, "-NoProfile", "-NonInteractive", "-Command", script],
                       cwd=self.env["USERPROFILE"], env=self.env, check=True, timeout=8,
                       creationflags=subprocess.CREATE_NO_WINDOW)

    def layout(self, width, height=800):
        self.check()
        w, h = round(width * self.dpi / 96), round(height * self.dpi / 96)
        cw, ch = self.size()
        ow, oh = self.outer()
        gui.SetWindowPos(self.hwnd, 0, 0, 0, w + ow - cw, h + oh - ch,
                         wc.SWP_NOMOVE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        until("Client did not resize", lambda: self.size() == (w, h))
        sleep(.2)


PAGES = ("总览", "用量记录", "会话", "行为分析", "用量分析", "运行状态", "额度")


def target_dip(win, node):
    """The smaller side in DIP. UIA truncates both edges to whole pixels, so it may read one short."""
    return (min(node["width"], node["height"]) + 1) * 96 / win.dpi


def navigation(win):
    def check_tabs(step, folded, page):
        nodes = win.see(step, *PAGES)
        tabs = [n for n in nodes if n["role"] == "ControlType.TabItem" and n["name"] in PAGES]
        require(tuple(n["name"] for n in tabs) == PAGES, "Lost or duplicate destinations")
        require([n["name"] for n in tabs if n["selected"]] == [page], f"{step}: unexpected selection")
        ids = [n["id"] for n in nodes if n["id"]]
        require(len(ids) == len(set(ids)), f"{step}: conflicting UIA IDs")
        commands = {"toggle-navigation", "sync-status", "toolbar-sync", "refresh", "settings",
                    "filters", "export"}
        for item in nodes:
            if item["id"] in commands:
                require(item["name"] and item["focusable"], f"{step}: missing command semantics")
                require(target_dip(win, item) >= 44,
                        f"{step}: command target under 44 DIP")
        for item in tabs:
            require(item["id"] and item["focusable"] and item["enabled"], "Inaccessible navigation")
            width = item["width"] * 96 / win.dpi
            require((item["height"] + 1) * 96 / win.dpi >= 44, "Short navigation row")
            require((44 <= width <= 56 if folded else 200 <= width <= 232), "Wrong rail width")
        return nodes

    check_tabs("expanded", False, "总览")
    win.press(wc.VK_TAB)
    nodes = check_tabs("Tab keeps Overview", False, "总览")
    require([n["name"] for n in nodes if n["focused"]] == ["用量记录"], "Unexpected Tab target")
    with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
        win.press(wc.VK_TAB)
        nodes = check_tabs("Shift+Tab keeps Overview", False, "总览")
        require([n["id"] for n in nodes if n["focused"]] == ["nav-overview"], "Unexpected reverse Tab")
    win.press(wc.VK_TAB)
    win.press(wc.VK_RETURN)
    check_tabs("Enter opens records", False, "用量记录")
    win.click("收起导航")
    check_tabs("manual icon rail", True, "用量记录")
    win.click("展开导航")
    check_tabs("restore expanded rail", False, "用量记录")
    win.layout(720)
    nodes = check_tabs("narrow", True, "用量记录")
    win.click("总览", nodes)
    win.see("Overview from narrow rail", "3,028")
    win.capture(720, "dark", "rail")
    win.layout(668, 480)
    check_tabs("minimum", True, "总览")
    for _ in PAGES[1:]:
        win.press(wc.VK_TAB)
        sleep(.08)
    sleep(.4)
    nodes = check_tabs("last tab in short rail", True, "总览")
    item, = [n for n in nodes if n["focused"]]
    rail, = [n for n in nodes if n["id"] == "navigation"]
    from first_window import GET_BITS
    from PIL import Image
    w, h = win.size()
    dc = gui.GetWindowDC(win.hwnd)
    target = gui.CreateCompatibleDC(dc)
    bmp = gui.CreateCompatibleBitmap(dc, w, h)
    previous = gui.SelectObject(target, bmp)
    try:
        data = ctypes.create_string_buffer(w*h*4)
        require(USER.PrintWindow(win.hwnd, target, 3), "No window pixels")
        GET_BITS(int(bmp), len(data), data)
        image = Image.frombytes("RGB", (w, h), data, "raw", "BGRX")
        image.save(win.out / "minimum.png")
    finally:
        gui.SelectObject(target, previous)
        gui.DeleteObject(bmp)
        gui.DeleteDC(target)
        gui.ReleaseDC(win.hwnd, dc)
    require(item["id"] == "nav-quota"
            and item["y"] + item["height"] / 2 <= rail["y"] + rail["height"] / 2 + 1,
            "Keyboard focus was clipped")
    # At minimum size Tab must leave the scroller, cross each command
    # exactly once and land on the first control in the document.
    for expected in ("settings", "sync-status", "toolbar-sync", "refresh",
                     "filters", "export", "今天"):
        win.press(wc.VK_TAB)
        nodes = check_tabs(f"Tab to {expected}", True, "总览")
        require([(n["name"] if expected == "今天" else n["id"]) for n in nodes if n["focused"]] == [expected],
                f"Unexpected focus at {expected}")
    with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
        win.press(wc.VK_TAB)
        nodes = check_tabs("Shift+Tab back to export", True, "总览")
        require([n["id"] for n in nodes if n["focused"]] == ["export"], "Skipped export")
    win.scroll(8, .04, .5)
    sleep(.2)
    win.click("用量记录")
    check_tabs("minimum navigation", True, "用量记录")
    win.layout(1280)
    win.click("总览")
    win.see("restored", "3,028")
    win.english_theme()
    win.see("English", "Overview", "Usage records", "Behavior analysis", "Settings",
            "Sync idle", "Sync", "Filters", "Refresh", "Export CSV", "Maximize", "Close")
    win.see("live theme", "Settings", "3,028")
    win.click("Overview")
    win.see("light overview focus", "Overview", "3,028")
    win.capture_overview("light", "auto", hovered=True)
    win.layout(720)
    win.click("Usage records")
    win.see("English narrow", "Usage records", "Filters", "Export CSV")
    win.capture(720, "light", "records")
    win.click("Overview")
    win.see("English overview", "3,028")
    win.layout(1280)
    with win.hold(wc.VK_CONTROL, wc.VK_LCONTROL):
        win.press(ord("T"))
        win.press(ord("L"))
        win.see("return to Chinese", "设置", "总览", "3,028")


def caption_keys(args, env, receipt):
    """A keyboard-only cold start. Check the selected page separately from focus."""
    assert_private(args.desktop)
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        win.see("keyboard cold start", "3,028", "最大化")
        win.private_input(args.desktop, "dark", "auto")
        size = win.size()

        def check(step, target, name, state):
            nodes = win.see(step, name, "3,028")
            focused = [(n["id"], n["name"]) for n in nodes if n["focused"]]
            require(focused == [(target, name)], f"{step}: unexpected focus {focused}")
            selected = [n["id"] for n in nodes if n["id"].startswith("nav-") and n["selected"]]
            require(selected == ["nav-overview"], f"{step}: changed destination")
            placement = gui.GetWindowPlacement(win.hwnd)[1]
            require(placement == state, f"{step}: wrong window state")
            receipt["steps"][-1].update(placement=placement, client_px=win.size())

        check("initial focus", "nav-overview", "总览", wc.SW_SHOWNORMAL)
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            for target, name in [("toggle-navigation", "收起导航"),
                                 ("caption-close", "关闭"), ("caption-maximize", "最大化")]:
                win.press(wc.VK_TAB)
                check(f"Shift+Tab to {target}", target, name, wc.SW_SHOWNORMAL)
        win.press(wc.VK_RETURN)
        check("Enter maximizes", "caption-maximize", "还原", wc.SW_SHOWMAXIMIZED)
        win.press(wc.VK_SPACE)
        check("Space restores", "caption-maximize", "最大化", wc.SW_SHOWNORMAL)
        require(win.size() == size, "Keyboard restore changed client dimensions")
        # Open the process before posting, so an immediate exit cannot lose
        # the status code. Both queues are on the disposable desktop.
        with closing(win32api.OpenProcess(wc.SYNCHRONIZE | wc.PROCESS_QUERY_INFORMATION,
                                          False, pid)) as process:
            with win.hold(wc.VK_MENU, wc.VK_LMENU):
                flags = 1 | (win32api.MapVirtualKey(wc.VK_F4, 0) << 16) | (1 << 29)
                gui.PostMessage(win.hwnd, wc.WM_SYSKEYDOWN, wc.VK_F4, flags)
                require(win32event.WaitForSingleObject(process, 4000) == win32event.WAIT_OBJECT_0,
                        "Alt+F4 did not close the owned process")
            code = win32process.GetExitCodeProcess(process)
            require(code == 0 and not gui.IsWindow(win.hwnd), f"Alt+F4 exit {code}")
            receipt["steps"].append(dict(step="Alt+F4 closes", exit_code=code))


def exercise(args, env, db, receipt):
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        nodes = win.see("cold start", "3,028", "刷新")
        win.private_input(args.desktop, "dark", "auto")
        win.capture_overview("dark", "auto")
        win.resize_edges()
        for x, y, code in [(400, 1, wc.HTTOP), (300, 16, wc.HTCAPTION), (1240, 40, wc.HTCAPTION),
                           (1165, 16, wc.HTMINBUTTON), (1211, 16, wc.HTMAXBUTTON),
                           (1257, 16, wc.HTCLOSE), (24, 68, wc.HTCLIENT), (800, 220, wc.HTCLIENT)]:
            win.hit(x, y, code)
        for name in ("最小化", "最大化", "关闭"):
            button, = [n for n in nodes if n["role"] == "ControlType.Button" and n["name"] == name]
            require(button["focusable"] and button["enabled"], f"Inaccessible {name}")
        navigation(win)
        win.nonclient(1211, 16, wc.HTMAXBUTTON)
        win.see("maximize once", "还原", absent=["最大化"])
        require(gui.GetWindowPlacement(win.hwnd)[1] == wc.SW_SHOWMAXIMIZED, "Not maximized")
        win.nonclient(300, 16, wc.HTCAPTION, double=True)
        win.see("double click restores", "最大化", absent=["还原"])
        require(win.size() == win.pixels(1280), "Restore changed client")
        win.nonclient(1165, 16, wc.HTMINBUTTON)
        until("Window did not minimize", lambda: gui.IsIconic(win.hwnd))
        with launch(args.exe, env) as second:
            receipt["second_pid"] = second
        until("Second invocation did not wake original HWND", win.owned)
        win.see("single instance", "最大化", "3,028")
        win.nonclient(1257, 16, wc.HTCLOSE)
    prefs = db.parent / "desktop.json"
    document = json.loads(prefs.read_bytes())
    document["backdrop"] = "solid"
    prefs.write_text(json.dumps(document), encoding="utf-8")
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        win.see("explicit solid", "设置", "3,028")
        win.private_input(args.desktop, "dark", "solid")
        win.capture_overview("dark", "solid")
        with win.hold(wc.VK_CONTROL, wc.VK_LCONTROL):
            win.press(ord("T"))
            sleep(.2)
            win.see("solid remains after switch", "设置")
        win.click("总览")
        win.see("light solid overview focus", "总览", "3,028")
        win.capture_overview("light", "solid", hovered=True)
        win.invoke("caption-maximize")
        win.see("UIA maximize", "还原")
        win.invoke("caption-maximize")
        win.see("UIA restore", "最大化")
        win.system_menu(False)
        win.system_menu(True)
        win.close()


def fixture(db, work):
    # #98 rebuilds the edge fixture from source. Validate its own seal, not
    # the bytes of an older SQLite file from a different environment.
    manifest = json.loads((db.parents[1] / "manifest.json").read_bytes())
    require(manifest["revision"] == "22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9"
            and manifest["expected"]["edge"]["all"]["tokens"] == 3028
            and manifest["sha256"]["edge/llmusage.db"] == digest(db), "Unknown fixture")
    env = isolate(work / "profile")
    check_folders(env)
    home = Path(env["LLMUSAGE_HOME"])
    require("," not in str(home), "Cindy fixture path contains a comma")
    for key in ("CODEX_HOME", "CLAUDE_CONFIG_DIR", "OPENCODE_CONFIG_DIR", "LLMUSAGE_CINDY_SESSION_DIRS"):
        (home / key).mkdir()
        env[key] = str(home / key)
    target = home / "llmusage.db"
    target.write_bytes(db.read_bytes())
    require(digest(target) == manifest["sha256"]["edge/llmusage.db"], "Input changed")
    return env, target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--caption-keys", action="store_true", help="Only test keyboard caption paths")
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
                if args.caption_keys:
                    caption_keys(args, env, receipt)
                else:
                    exercise(args, env, db, receipt)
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
