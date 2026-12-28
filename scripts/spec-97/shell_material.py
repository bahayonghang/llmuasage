"""Track B evidence for an already active, controlled GPUI fixture window.

Call capture(win, "light" | "dark", "auto" | "solid", output) from the
foreground harness with its spec-77 first_window.Window. Never activate a
window here. Only sample its client DC, never another window or the desktop.
"""
import ctypes
import hashlib
from pathlib import Path
import subprocess
import sys

from PIL import Image
import win32con as wc
import win32gui as gui

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spec-77"))
from first_window import GET_BITS, USER, attribute, contrast, require


def effects():
    command = ("$ErrorActionPreference='Stop'; "
               "$s=[Windows.UI.ViewManagement.UISettings,Windows.UI.ViewManagement,"
               "ContentType=WindowsRuntime]::new(); $s.AdvancedEffectsEnabled")
    value = subprocess.check_output(["powershell.exe", "-NoProfile", "-NonInteractive",
                                     "-Command", command], timeout=8, text=True,
                                    creationflags=subprocess.CREATE_NO_WINDOW).strip()
    require(value in ("True", "False"), "Unknown AdvancedEffectsEnabled")
    return value == "True"


def pixels(win):
    win.check()
    require(win.interactive and win.unobscured(), "Need foreground unobstructed client")
    w, h = win.size()
    dc = gui.GetDC(win.hwnd)
    target = gui.CreateCompatibleDC(dc)
    bitmap = gui.CreateCompatibleBitmap(dc, w, h)
    previous = gui.SelectObject(target, bitmap)
    try:
        gui.BitBlt(target, 0, 0, w, h, dc, 0, 0, wc.SRCCOPY)
        require(win.unobscured() and (w, h) == win.size(), "Changed visibility or geometry")
        data = ctypes.create_string_buffer(w * h * 4)
        require(GET_BITS(int(bitmap), len(data), data) == len(data), "Expected 32-bit client pixels")
        return Image.frombytes("RGB", (w, h), data, "raw", "BGRX")
    finally:
        gui.SelectObject(target, previous)
        gui.DeleteObject(bitmap)
        gui.DeleteDC(target)
        gui.ReleaseDC(win.hwnd, dc)


def capture(win, theme, backdrop, output):
    """Record the free title strip, header and rail gaps separately from ink."""
    require(theme in ("light", "dark") and backdrop in ("auto", "solid"), "Unknown material")
    dpi = USER.GetDpiForWindow(win.hwnd)
    require(dpi == win.dpi and win.size() == win.pixels(1280), "Expected 1280 × 800 client")
    enabled = effects()
    image = pixels(win)
    origin = gui.ClientToScreen(win.hwnd, (0, 0))
    target = output / f"{theme}-{backdrop}.png"
    require(not target.exists(), "Would overwrite capture")
    image.save(target)
    px = lambda n: round(n * dpi / 96)
    samples = {}
    for name, line in {
        "title": ((x, 20) for x in range(240, 1100)),
        "header": ((x, 49) for x in range(240, 1000)),
        "rail": ((2, y) for y in range(100, 700)),
    }.items():
        colors = sorted({image.getpixel((px(x), px(y))) for x, y in line})
        samples[name] = colors
    return dict(image=target.name, sha256=hashlib.sha256(target.read_bytes()).hexdigest(),
                origin=origin, client=image.size, dpi=dpi, foreground_unobstructed=True,
                theme=theme, backdrop=backdrop, advanced_effects=enabled,
                dwm_dark=attribute(win.hwnd, 20), dwm_backdrop=attribute(win.hwnd, 38),
                samples=samples, sheet=contrast(image, theme, series=False))


def verify_pair(auto, solid):
    for key in ("theme", "origin", "client", "dpi"):
        require(auto[key] == solid[key], f"Material comparisons differ in {key}")
    require(auto["backdrop"] == "auto" and solid["backdrop"] == "solid", "Missing control")
    require(auto["advanced_effects"] and auto["dwm_backdrop"] == 2, "Mica unavailable")
    require(all(item["dwm_dark"] == int(auto["theme"] == "dark") for item in (auto, solid)),
            "Immersive caption polarity mismatch")
    fallback = (18, 26, 34) if auto["theme"] == "dark" else (243, 248, 252)
    for name in ("title", "header", "rail"):
        require({tuple(c) for c in solid["samples"][name]} == {fallback},
                f"Expected a solid {name}")
        require(len(auto["samples"][name]) > 1, f"Cannot establish Mica in {name}")
