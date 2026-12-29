"""Track B evidence for an already active, controlled GPUI fixture window.

Call capture(win, "light" | "dark", "auto" | "solid", output) from the
foreground harness with its spec-77 first_window.Window. Never activate a
window here. Read only the composited client area of this unobstructed app.
"""
from contextlib import ExitStack
import ctypes
import hashlib
import math
from pathlib import Path
import subprocess
import sys
import threading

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


def require_input_desktop():
    """A locked or non-interactive desktop cannot supply foreground evidence."""
    USER.OpenInputDesktop.restype = USER.GetThreadDesktop.restype = ctypes.c_void_p
    desktop = USER.OpenInputDesktop(0, False, 1)  # DESKTOP_READOBJECTS
    require(desktop, "Input desktop unavailable")
    try:
        for handle in (desktop, USER.GetThreadDesktop(threading.get_native_id())):
            name, size = ctypes.create_unicode_buffer(128), ctypes.c_ulong()
            require(handle and USER.GetUserObjectInformationW(
                ctypes.c_void_p(handle), 2, name, ctypes.sizeof(name), ctypes.byref(size)
            ) and name.value.casefold() == "default", "Not on the unlocked input desktop")
    finally:
        USER.CloseDesktop(ctypes.c_void_p(desktop))


def client_geometry(win):
    require_input_desktop()
    require(win.interactive and win.owned() and win.unobscured() and all(win.input_state()),
            "Need an active, owned, unobstructed client")
    require(win.dpi > 0 and USER.GetDpiForWindow(win.hwnd) == win.dpi, "DPI changed")
    origin = gui.ClientToScreen(win.hwnd, (0, 0))
    size = win.size()
    require(size == win.pixels(1280), "Expected 1280 × 800 client")
    # Check hit ownership as well as z-order. Some transient surfaces may
    # not appear in the same top-level enumeration.
    x, y = origin
    w, h = size
    inset = math.ceil(10 * win.dpi / 96)
    for dx in (inset, w // 4, w // 2, 3 * w // 4, w - inset - 1):
        for dy in (inset, h // 4, h // 2, 3 * h // 4, h - inset - 1):
            require(gui.WindowFromPoint((x + dx, y + dy)) == win.hwnd, "Client hit belongs elsewhere")
    return origin, size


def pixels(win):
    win.check()
    geometry = client_geometry(win)
    (x, y), (w, h) = geometry
    # The GPUI swap chain can return black through GetDC(hwnd). Copy only
    # the composed client pixels, leaving the four rounded corners unread.
    inset = math.ceil(10 * win.dpi / 96)
    require(w > 2 * inset and h > 2 * inset, "Client too small to mask corners")
    with ExitStack() as resources:
        dc = gui.GetDC(0)
        resources.callback(gui.ReleaseDC, 0, dc)
        target = gui.CreateCompatibleDC(dc)
        resources.callback(gui.DeleteDC, target)
        bitmap = gui.CreateCompatibleBitmap(dc, w, h)
        resources.callback(gui.DeleteObject, bitmap)
        previous = gui.SelectObject(target, bitmap)
        resources.callback(gui.SelectObject, target, previous)
        gui.PatBlt(target, 0, 0, w, h, wc.BLACKNESS)
        for left, top, width, height in (
            (inset, 0, w - 2 * inset, inset),
            (0, inset, w, h - 2 * inset),
            (inset, h - inset, w - 2 * inset, inset),
        ):
            require(client_geometry(win) == geometry, "Client moved before capture")
            gui.BitBlt(target, left, top, width, height, dc, x + left, y + top, wc.SRCCOPY)
        require(client_geometry(win) == geometry, "Client moved during capture")
        data = ctypes.create_string_buffer(w * h * 4)
        require(GET_BITS(int(bitmap), len(data), data) == len(data), "Expected 32-bit client pixels")
        image = Image.frombytes("RGB", (w, h), data, "raw", "BGRX")
        require(image.getbbox() is not None, "Black foreground capture")
        return image


def ratio(ink, background):
    def channel(v):
        v /= 255
        return v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4

    def luminance(color):
        return sum(channel(c) * w for c, w in zip(color, (.2126, .7152, .0722)))

    low, high = sorted((luminance(ink), luminance(background)))
    return (high + .05) / (low + .05)


def shell_contrast(image, theme, backdrop, dpi, *, hovered=False, active=True):
    """Check the focused Overview at startup. Coordinates are client DIPs.

    For each ink sample record the real neighbouring open root and a clean
    patch of the actual support under this control. The root is a local proxy
    for the Mica gradient, not a measurement through an opaque surface.
    """
    require(theme in ("light", "dark") and backdrop in ("auto", "solid"), "Unknown palette")
    px = lambda n: round(n * dpi / 96)
    require(image.size == (px(1280), px(800)), "Expected a full size Overview")
    palette = ("121a22 202020 e7edf3 cbd6e1 233242 82c0ff" if theme == "dark"
               else "f3f8fc f3f3f3 24303a 364958 ebf5ff 1f6cb0")
    rail, neutral, ink, secondary, wash, blue = [tuple(bytes.fromhex(s)) for s in palette.split()]
    if hovered:
        wash = (24, 33, 43) if theme == "dark" else (255, 255, 255)
    results = {}

    def check(role, rect, fg, support, root, minimum, selected=False):
        box = tuple(map(px, rect))
        region = image.crop(box)
        counts = {color: n for n, color in region.getcolors(region.width * region.height)}
        require(counts.get(fg, 0) >= 4, f"{role}: missing solid foreground pixels")
        adjacent = image.getpixel(tuple(map(px, root)))
        if selected:
            tint, opacity = wash, 1.
        elif backdrop == "solid":
            require(adjacent == rail, f"{role}: unexpected solid root")
            tint, opacity = rail, 1.
        else:
            tint, opacity = neutral, .82
        expected = tuple(round(a * opacity + b * (1 - opacity)) for a, b in zip(tint, adjacent))
        sx, sy = map(px, support)
        actual = sorted({image.getpixel((sx + x, sy + y)) for x in range(2) for y in range(2)})
        # Allow a few RGB levels for DWM gradient variation between adjacent
        # points and raster quantisation. No tolerance on the contrast ratio.
        tolerance = 0 if opacity == 1. else 4
        require(all(max(abs(a - b) for a, b in zip(color, expected)) <= tolerance for color in actual),
                f"{role}: unexpected support {actual} vs {expected}")
        worst = min(ratio(fg, color) for color in actual)
        require(worst >= minimum, f"{role}: {worst} < {minimum}")
        results[role] = dict(box_px=box, fg=fg, solid_pixels=counts[fg], sample_px=(sx, sy),
                             adjacent_px=tuple(map(px, root)), adjacent=adjacent, tint=tint,
                             opacity=opacity, expected=expected, actual=actual, minimum=minimum, worst=worst)

    caption = ink if active else secondary
    check("brand", (51, 11, 117, 36), caption, (119, 22), (129, 22), 4.5)
    for name, x in (("minimize", 1165), ("maximize", 1211), ("close", 1257)):
        check(name, (x - 13, 5, x + 13, 27), caption, (x - 15, 16), (x, 40), 3.)
    check("page", (248, 61, 294, 89), ink, (243, 74), (236, 74), 4.5)
    check("rail-toggle", (20, 63, 41, 85), ink, (13, 74), (4, 74), 3.)
    check("group", (20, 105, 65, 127), secondary, (15, 116), (5, 116), 4.5)
    for name, rect, minimum in [
        ("focus", (25, 132, 209, 135), 3.),
        ("marker", (10, 143, 16, 164), 3.),
        ("selected-icon", (21, 141, 40, 166), 3.),
        ("selected-text", (47, 141, 113, 166), 4.5),
    ]:
        selected_ink = ink if hovered and name != "focus" else blue
        check(name, rect, selected_ink, (19, 155), (4, 155), minimum, selected=True)
    check("destination", (47, 186, 138, 210), ink, (43, 198), (4, 198), 4.5)
    check("sync-status", (20, 702, 42, 726), ink, (15, 714), (4, 714), 3.)
    check("sync-action", (20, 754, 42, 778), ink, (15, 766), (4, 766), 3.)
    return results


def check_sheet_margins(image, theme, dpi):
    # A shell notification can be composited without an HWND in our
    # z-order enumeration. The Overview sheet has solid, empty margins.
    px = lambda n: round(n * dpi / 96)
    w, h = image.size
    sheet = (24, 33, 43) if theme == "dark" else (255, 255, 255)
    for rect in [
        (px(239), px(120), px(242), h - px(32)),
        (w - px(19), px(120), w - px(16), h - px(21)),
        (px(252), h - px(19), w - px(23), h - px(16)),
    ]:
        area = image.crop(rect)
        require(area.getcolors(1) == [(area.width * area.height, sheet)],
                "Sheet margin obscured or wrong theme")


def capture(win, theme, backdrop, output):
    """Record the free title strip, header and rail gaps separately from ink."""
    require(theme in ("light", "dark") and backdrop in ("auto", "solid"), "Unknown material")
    dpi = USER.GetDpiForWindow(win.hwnd)
    require(dpi == win.dpi and win.size() == win.pixels(1280), "Expected 1280 × 800 client")
    enabled = effects()
    geometry = client_geometry(win)
    image = pixels(win)
    require(client_geometry(win) == geometry, "Client changed before saving")
    origin, _ = geometry
    target = output / f"{theme}-{backdrop}.png"
    require(not target.exists(), "Would overwrite capture")
    check_sheet_margins(image, theme, dpi)
    px = lambda n: round(n * dpi / 96)
    samples = {}
    for name, line in {
        "title": ((x, 20) for x in range(240, 1100)),
        "header": ((x, 49) for x in range(240, 1000)),
        "rail": ((2, y) for y in range(100, 700)),
    }.items():
        colors = sorted({image.getpixel((px(x), px(y))) for x, y in line})
        samples[name] = colors
    controls = shell_contrast(image, theme, backdrop, dpi)
    sheet = contrast(image, theme, series=False)
    image.save(target)
    return dict(controls=controls, image=target.name, sha256=hashlib.sha256(target.read_bytes()).hexdigest(),
                origin=origin, client=image.size, dpi=dpi, foreground_unobstructed=True,
                corner_mask_px=math.ceil(10 * dpi / 96),
                theme=theme, backdrop=backdrop, advanced_effects=enabled,
                dwm_dark=attribute(win.hwnd, 20), dwm_backdrop=attribute(win.hwnd, 38),
                samples=samples, sheet=sheet)


def verify_pair(auto, solid):
    expected_roles = {
        "brand", "minimize", "maximize", "close", "page", "rail-toggle", "group",
        "focus", "marker", "selected-icon", "selected-text", "destination",
        "sync-status", "sync-action",
    }
    for item in (auto, solid):
        require(item.get("foreground_unobstructed"), "Need two unobscured windows")
        controls = item.get("controls", {})
        roles = controls.keys()
        missing = sorted(expected_roles - roles)
        extra = sorted(roles - expected_roles)
        require(roles == expected_roles,
                controls.get("error", f"Missing controls: {missing}, unexpected: {extra}"))
    for key in ("theme", "origin", "client", "dpi"):
        require(auto[key] == solid[key], f"Material comparisons differ in {key}")
    require(auto["backdrop"] == "auto" and solid["backdrop"] == "solid", "Missing control")
    require(solid["dwm_backdrop"] in (0, 1), "Control still has a backdrop")
    require(auto["advanced_effects"] and auto["dwm_backdrop"] == 2, "Mica unavailable")
    require(all(item["dwm_dark"] == int(auto["theme"] == "dark") for item in (auto, solid)),
            "Immersive caption polarity mismatch")
    fallback = (18, 26, 34) if auto["theme"] == "dark" else (243, 248, 252)
    for name in ("title", "header", "rail"):
        require({tuple(c) for c in solid["samples"][name]} == {fallback},
                f"Expected a solid {name}")
        require(len(auto["samples"][name]) > 1, f"Cannot establish Mica in {name}")
