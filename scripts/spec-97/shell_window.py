"""Verify the GPUI shell on a private non-input desktop with the sealed edge DB.

Never switches desktops or injects global input. WM_* probes exercise owned
windows only. Real foreground Mica, Snap and keyboard input are separate checks.
"""
from pathlib import Path
import sys
from time import sleep

import win32api
import win32con as wc
import win32gui as gui

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spec-77"))
from first_window import launch, require, until
from scope_window import ScopeWindow, main


class ShellWindow(ScopeWindow):
    def __init__(self, *args):
        super().__init__(*args)
        self.query = (self.query
                      .replace("'Name','ControlType'", "'Name','AutomationId','AcceleratorKey','ControlType'")
                      .replace("name=$c.Name;", """name=$c.Name; id=$c.AutomationId; key=$c.AcceleratorKey;
                         width=$c.BoundingRectangle.Width; height=$c.BoundingRectangle.Height;"""))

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

    def nonclient(self, x, y, code, *, double=False):
        position = self.hit(x, y, code)
        gui.PostMessage(self.hwnd, wc.WM_NCLBUTTONDBLCLK if double else wc.WM_NCLBUTTONDOWN,
                        code, position)
        gui.PostMessage(self.hwnd, wc.WM_NCLBUTTONUP, code, position)

    def layout(self, width, height=800):
        self.check()
        w, h = round(width * self.dpi / 96), round(height * self.dpi / 96)
        cw, ch = self.size()
        ow, oh = self.outer()
        gui.SetWindowPos(self.hwnd, 0, 0, 0, w + ow - cw, h + oh - ch,
                         wc.SWP_NOMOVE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        until("Client did not resize", lambda: self.size() == (w, h))
        sleep(.2)


def exercise(args, env, db, receipt):
    with launch(args.exe, env) as pid:
        win = ShellWindow(pid, env, args.out, receipt)
        win.layout(1280)
        nodes = win.see("cold start", "3,028", "刷新")
        win.capture(1280, "dark", "overview")
        for x, y, code in [(400, 1, wc.HTTOP), (300, 16, wc.HTCAPTION), (1240, 40, wc.HTCAPTION),
                           (1165, 16, wc.HTMINBUTTON), (1211, 16, wc.HTMAXBUTTON),
                           (1257, 16, wc.HTCLOSE), (24, 68, wc.HTCLIENT), (800, 220, wc.HTCLIENT)]:
            win.hit(x, y, code)
        for name in ("最小化", "最大化", "关闭"):
            button, = [n for n in nodes if n["role"] == "ControlType.Button" and n["name"] == name]
            require(button["focusable"] and button["enabled"], f"Inaccessible {name}")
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


if __name__ == "__main__":
    sys.exit(main(exercise, __doc__))
