"""Run one of the private desktop window scripts on an attached monitor with another DPI.

    python -B at_dpi.py 144 overview_window.py --exe ... --case matrix

Windows does the scaling. No display setting changes: every window of the script is moved
to the monitor that already runs at this DPI, before the script measures anything.
"""
from pathlib import Path
import runpy
import sys

import win32con as wc
import win32gui as gui

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spec-77"))
import first_window
import scope_window
from first_window import USER, require, until, work_area

# Windows PowerShell is only aware of the primary monitor and would report scaled bounds.
AWARE = r"""
Add-Type -Namespace AtDpi -Name User -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern System.IntPtr SetThreadDpiAwarenessContext(System.IntPtr value);
'@
[void][AtDpi.User]::SetThreadDpiAwarenessContext([IntPtr](-4))
"""


def main():
    wrapper, dpi, script, *rest = sys.argv
    dpi, target = int(dpi), Path(__file__).resolve().parent / script
    require(target.is_file() and target != Path(__file__).resolve(), "Name a window script in this directory")
    start, launch_private = first_window.Window.__init__, scope_window.private_desktop

    def moved(self, *args, **options):
        start(self, *args, **options)
        require(not self.interactive, "Only for windows on a private desktop")
        left, top, _, _ = work_area(dpi)
        gui.SetWindowPos(self.hwnd, 0, left + 24, top + 24, 0, 0,
                         wc.SWP_NOSIZE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        until(f"The window did not adopt {dpi} DPI", lambda: USER.GetDpiForWindow(self.hwnd) == dpi)
        self.dpi, self.query = dpi, AWARE + self.query
        self.receipt["launches"][-1]["verified_dpi"] = dpi

    def relaunch():
        # The child process on the private desktop has to pass through here again.
        sys.argv = [wrapper, str(dpi), script, *rest]
        return launch_private()

    first_window.Window.__init__, scope_window.private_desktop = moved, relaunch
    sys.path.insert(0, str(target.parent))
    sys.argv = [str(target), *rest]
    runpy.run_path(str(target), run_name="__main__")


if __name__ == "__main__":
    main()
