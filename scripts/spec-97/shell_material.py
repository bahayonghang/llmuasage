"""Track B evidence for an already active, controlled GPUI fixture window.

Call capture(win, theme, backdrop, output, ...) from the foreground harness
with its spec-77 first_window.Window. Never activate a window here. Read only
the composited client area of this unobstructed app.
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


def expected_dwm_backdrops(backdrop, *, solid_cleartype=False, reduce_transparency=False,
                           oled=False, high_contrast=False, win11_supported=True, effects_on=True):
    """Return allowed DWMWA_SYSTEMBACKDROP_TYPE (38) values for the R1 matrix."""
    if not win11_supported:
        return (0, 1)
    if high_contrast:
        return (0, 1)
    if oled:
        return (0, 1) if solid_cleartype else (0, 1, 2)
    if reduce_transparency or backdrop == "solid":
        return (0, 1) if solid_cleartype else (2,)
    if not effects_on:
        return (0, 1, 2)
    return {
        "auto": (2,),
        "mica": (2,),
        "mica_alt": (4,),
        "acrylic": (3,),
    }[backdrop]


def client_geometry(win, expected_width=1280, expected_height=800):
    require_input_desktop()
    require(win.interactive and win.owned() and win.unobscured() and all(win.input_state()),
            "Need an active, owned, unobstructed client")
    require(win.dpi > 0 and USER.GetDpiForWindow(win.hwnd) == win.dpi, "DPI changed")
    origin = gui.ClientToScreen(win.hwnd, (0, 0))
    size = win.size()
    expected = (round(expected_width * win.dpi / 96), round(expected_height * win.dpi / 96))
    require(size == expected, f"Expected {expected_width} × {expected_height} client, got {size}")
    # Check hit ownership as well as z-order. Some transient surfaces may
    # not appear in the same top-level enumeration.
    x, y = origin
    w, h = size
    inset = math.ceil(10 * win.dpi / 96)
    for dx in (inset, w // 4, w // 2, 3 * w // 4, w - inset - 1):
        for dy in (inset, h // 4, h // 2, 3 * h // 4, h - inset - 1):
            require(gui.WindowFromPoint((x + dx, y + dy)) == win.hwnd, "Client hit belongs elsewhere")
    return origin, size


def pixels(win, expected_width=1280, expected_height=800):
    win.check()
    geometry = client_geometry(win, expected_width, expected_height)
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
            require(client_geometry(win, expected_width, expected_height) == geometry,
                    "Client moved before capture")
            gui.BitBlt(target, left, top, width, height, dc, x + left, y + top, wc.SRCCOPY)
        require(client_geometry(win, expected_width, expected_height) == geometry,
                "Client moved during capture")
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


def palette_for(theme):
    """Return neutral Fluent shell tokens matching theme.rs."""
    if theme == "oled":
        return dict(rail=(0, 0, 0), sheet=(0, 0, 0), ink=(0xf0, 0xf4, 0xf8),
                    secondary=(0xcb, 0xd6, 0xe1), wash=(0x16, 0x24, 0x33), blue=(0x82, 0xc0, 0xff))
    if theme == "dark":
        return dict(rail=(0x20, 0x20, 0x20), sheet=(0x24, 0x24, 0x24), ink=(0xe7, 0xed, 0xf3),
                    secondary=(0xcb, 0xd6, 0xe1), wash=(0x23, 0x32, 0x42), blue=(0x82, 0xc0, 0xff))
    if theme == "light":
        return dict(rail=(0xf3, 0xf3, 0xf3), sheet=(0xff, 0xff, 0xff), ink=(0x24, 0x30, 0x3a),
                    secondary=(0x2e, 0x3b, 0x46), wash=(0xeb, 0xf5, 0xff), blue=(0x1f, 0x6c, 0xb0))
    raise RuntimeError(f"Unknown theme: {theme}")


def shell_contrast(image, theme, backdrop, dpi, *, hovered=False, active=True,
                   legacy_baseline=False, width=1280, height=800):
    """Verify ink contrast against local neighbouring support across the unified shell.

    No 0.82 local patch assumption is made on the candidate unified glass shell:
    translucent strip ink is checked against the actual adjacent sampled pixels,
    while solid/OLED/reduce-transparency strips must equal the exact opaque rail tone.
    """
    require(theme in ("light", "dark", "oled"), "Unknown theme")
    require(backdrop in ("auto", "mica", "mica_alt", "acrylic", "solid"), "Unknown backdrop")
    px = lambda n: round(n * dpi / 96)
    require(image.size == (px(width), px(height)), f"Expected {width} × {height} Overview")
    if legacy_baseline:
        tok = dict(
            rail=(0x12, 0x1a, 0x22) if theme == "dark" else (0xf3, 0xf8, 0xfc),
            ink=(0xe7, 0xed, 0xf3) if theme == "dark" else (0x24, 0x30, 0x3a),
            secondary=(0xcb, 0xd6, 0xe1) if theme == "dark" else (0x36, 0x49, 0x58),
            wash=(0x23, 0x32, 0x42) if theme == "dark" else (0xeb, 0xf5, 0xff),
            blue=(0x82, 0xc0, 0xff) if theme == "dark" else (0x1f, 0x6c, 0xb0),
        )
    else:
        tok = palette_for(theme)
    rail, ink, secondary, blue = tok["rail"], tok["ink"], tok["secondary"], tok["blue"]
    opaque_shell = backdrop == "solid" or theme == "oled"
    results = {}

    def check(role, rect, fg, support, minimum):
        box = tuple(map(px, rect))
        region = image.crop(box)
        colors = region.getcolors(region.width * region.height)
        counts = {color: n for n, color in colors}
        require(counts.get(fg, 0) >= 4, f"{role}: missing solid foreground pixels {fg} in {box}")
        sx, sy = map(px, support)
        actual = sorted({image.getpixel((sx + dx, sy + dy)) for dx in range(2) for dy in range(2)})
        if opaque_shell and active and role not in ("focus", "marker", "selected-icon", "selected-text"):
            require(all(color == rail for color in actual),
                    f"{role}: expected opaque rail {rail}, got {actual}")
        worst = min(ratio(fg, color) for color in actual)
        require(worst >= minimum, f"{role}: {worst:.4f} < {minimum} ({fg} on {actual})")
        results[role] = dict(box_px=box, fg=fg, solid_pixels=counts[fg], sample_px=(sx, sy),
                             actual=actual, minimum=minimum, worst=worst)

    caption = ink if active else secondary
    check("brand", (51, 11, 117, 36), caption, (119, 22), 4.5)
    for name, x in (("minimize", width - 115), ("maximize", width - 69), ("close", width - 23)):
        check(name, (x - 13, 5, x + 13, 27), caption, (x - 15, 16), 3.)
    check("page", (248, 61, 294, 89), ink, (243, 74), 4.5)
    check("rail-toggle", (20, 63, 41, 85), ink, (13, 74), 3.)
    check("group", (20, 105, 65, 127), secondary, (15, 116), 4.5)
    for name, rect, minimum in [
        ("focus", (25, 132, 209, 135), 3.),
        ("marker", (10, 143, 16, 164), 3.),
        ("selected-icon", (21, 141, 40, 166), 3.),
        ("selected-text", (47, 141, 113, 166), 4.5),
    ]:
        selected_ink = ink if hovered and name != "focus" else blue
        check(name, rect, selected_ink, (19, 155), minimum)
    check("destination", (47, 186, 138, 210), ink, (43, 198), 4.5)
    check("sync-status", (20, height - 98, 42, height - 74), ink, (15, height - 86), 3.)
    check("sync-action", (20, height - 46, 42, height - 22), ink, (15, height - 34), 3.)
    return results


def check_sheet_margins(image, theme, dpi, *, flush=True, backdrop="solid"):
    """Verify either legacy inset margins or candidate flush 0px right/bottom edges."""
    px = lambda n: round(n * dpi / 96)
    w, h = image.size
    if not flush:
        sheet = (24, 33, 43) if theme == "dark" else (255, 255, 255)
        for rect in [
            (px(239), px(120), px(242), h - px(32)),
            (w - px(19), px(120), w - px(16), h - px(21)),
            (px(252), h - px(19), w - px(23), h - px(16)),
        ]:
            area = image.crop(rect)
            require(area.getcolors(1) == [(area.width * area.height, sheet)],
                    "Sheet margin obscured or wrong theme")
        return
    tok = palette_for(theme)
    opaque = backdrop == "solid" or theme == "oled"
    # Right edge (flush x = w - 2) and bottom edge (flush y = h - 2) must sit
    # inside the content sheet rather than showing an exposed 12px rail gap.
    right_strip = image.crop((w - px(4), px(140), w - px(1), h - px(24)))
    bottom_strip = image.crop((px(260), h - px(4), w - px(24), h - px(1)))
    if opaque:
        for label, area in (("right-flush", right_strip), ("bottom-flush", bottom_strip)):
            require(area.getcolors(1) == [(area.width * area.height, tok["sheet"])],
                    f"{label}: expected flush opaque content sheet {tok['sheet']}")
    else:
        def median_rgb(area):
            raw = list(area.getdata())
            require(raw, "Empty edge sample")
            return tuple(sorted(c[i] for c in raw)[len(raw) // 2] for i in range(3))

        right_inner = image.crop((w - px(20), px(140), w - px(16), h - px(24)))
        bottom_inner = image.crop((px(260), h - px(20), w - px(24), h - px(16)))
        for label, outer, inner in (
            ("right-flush", right_strip, right_inner),
            ("bottom-flush", bottom_strip, bottom_inner),
        ):
            edge_rgb, inner_rgb = median_rgb(outer), median_rgb(inner)
            delta = max(abs(a - b) for a, b in zip(edge_rgb, inner_rgb))
            require(delta <= 6,
                    f"{label}: edge {edge_rgb} diverges from inner content {inner_rgb} (possible seam gap)")


def capture(win, theme, backdrop, output, *, label=None, width=1280, height=800,
            solid_cleartype=False, reduce_transparency=False, legacy_baseline=False):
    """Record the free title strip, header and rail gaps separately from ink."""
    require(theme in ("light", "dark", "oled"), "Unknown theme")
    require(backdrop in ("auto", "mica", "mica_alt", "acrylic", "solid"), "Unknown material")
    dpi = USER.GetDpiForWindow(win.hwnd)
    expected = (round(width * dpi / 96), round(height * dpi / 96))
    require(dpi == win.dpi and win.size() == expected, f"Expected {width} × {height} client")
    enabled = effects()
    geometry = client_geometry(win, width, height)
    image = pixels(win, width, height)
    require(client_geometry(win, width, height) == geometry, "Client changed before saving")
    origin, _ = geometry
    stem = label or f"{theme}-{backdrop}"
    target = output / f"{stem}.png"
    require(not target.exists(), f"Would overwrite capture {target.name}")
    effective_backdrop = "solid" if reduce_transparency or theme == "oled" else backdrop
    check_sheet_margins(image, theme, dpi, flush=not legacy_baseline, backdrop=effective_backdrop)
    px = lambda n: round(n * dpi / 96)
    samples = {}
    for name, line in {
        "title": ((x, 20) for x in range(240, max(241, width - 180))),
        "header": ((x, 49) for x in range(240, max(241, width - 280))),
        "rail": ((2, y) for y in range(100, max(101, height - 100))),
    }.items():
        colors = sorted({image.getpixel((px(x), px(y))) for x, y in line})
        samples[name] = colors
    controls = {}
    if width >= 1280:
        controls = shell_contrast(
            image, theme, effective_backdrop, dpi,
            legacy_baseline=legacy_baseline, width=width, height=height,
        )
    sheet = {} if theme == "oled" else contrast(image, theme, series=False) if legacy_baseline else {}
    image.save(target)
    return dict(controls=controls, image=target.name, sha256=hashlib.sha256(target.read_bytes()).hexdigest(),
                origin=origin, client=image.size, dpi=dpi, foreground_clear=True,
                foreground_unobstructed=True, corner_mask_px=math.ceil(10 * dpi / 96),
                theme=theme, backdrop=backdrop, effective_backdrop=effective_backdrop,
                solid_cleartype=solid_cleartype, reduce_transparency=reduce_transparency,
                advanced_effects=enabled, dwm_dark=attribute(win.hwnd, 20),
                dwm_backdrop=attribute(win.hwnd, 38), dwm_corner=attribute(win.hwnd, 33),
                samples=samples, sheet=sheet)


def contrast_neutral(image, mode, *, series=True):
    """Verify neutral Fluent foreground ink against the actual rendered sheet surface.

    Translucent Mica/MicaAlt/Acrylic sheets blend slightly over DWM (~0.90-0.94 alpha),
    so pick the dominant rendered backing near the sheet token while keeping the
    unrounded >= 4.5:1 contrast threshold strict.
    """
    require(mode in ("dark", "light", "oled"), f"Unknown theme mode: {mode}")
    if mode == "oled":
        palette = "000000 f0f4f8 a3afbd 162433 82c0ff 14291a 7cd18f"
    elif mode == "dark":
        palette = "242424 e7edf3 a3afbd 233242 82c0ff 233527 7cd18f"
    else:
        palette = "ffffff 24303a 52616b ebf5ff 1f6cb0 ebf8ec 317a45"
    sheet, ink, muted, blue_wash, blue, green_wash, green = [
        tuple(bytes.fromhex(c)) for c in palette.split()
    ]
    counts = image.getcolors(image.width * image.height)
    require(counts is not None, "Image exceeded color histogram limit")
    by_color = {color: n for n, color in counts}

    def nearest(target, max_dist):
        candidates = [(n, c) for c, n in by_color.items()
                      if max(abs(a - b) for a, b in zip(c, target)) <= max_dist]
        return max(candidates, default=(0, None))[1]

    ratios = {}
    for label, fg, bg in [
        ("text", ink, sheet),
        ("secondary", muted, sheet),
        ("input", blue, blue_wash),
        ("output", green, green_wash),
    ]:
        if not series and label in ("input", "output") and not (fg in by_color and bg in by_color):
            continue
        actual_fg = fg if fg in by_color else nearest(fg, 2)
        actual_bg = bg if bg in by_color else nearest(bg, 16 if mode != "oled" else 2)
        require(actual_fg is not None and actual_bg is not None,
                f"{label} palette missing in {mode} capture (fg={fg} bg={bg})")
        score = ratio(actual_fg, actual_bg)
        require(score >= 4.5, f"{label} lacks contrast: {actual_fg} on {actual_bg} = {score:.4f}")
        ratios[label] = round(score, 3)
    return ratios


def verify_pair(translucent, solid, *, legacy_baseline=False):
    expected_roles = {
        "brand", "minimize", "maximize", "close", "page", "rail-toggle", "group",
        "focus", "marker", "selected-icon", "selected-text", "destination",
        "sync-status", "sync-action",
    }
    for item in (translucent, solid):
        require(item.get("foreground_unobstructed"), "Need two unobscured windows")
        controls = item.get("controls", {})
        roles = controls.keys()
        missing = sorted(expected_roles - roles)
        extra = sorted(roles - expected_roles)
        require(roles == expected_roles,
                controls.get("error", f"Missing controls: {missing}, unexpected: {extra}"))
    for key in ("theme", "origin", "client", "dpi"):
        require(translucent[key] == solid[key], f"Material comparisons differ in {key}")
    allowed_solid = expected_dwm_backdrops(
        solid["backdrop"],
        solid_cleartype=solid.get("solid_cleartype", legacy_baseline),
        reduce_transparency=solid.get("reduce_transparency", False),
        oled=solid["theme"] == "oled",
    )
    require(solid["dwm_backdrop"] in allowed_solid,
            f"Unexpected solid dwm_backdrop {solid['dwm_backdrop']}, expected {allowed_solid}")
    allowed_tr = expected_dwm_backdrops(
        translucent["backdrop"], effects_on=translucent["advanced_effects"],
    )
    require(translucent["advanced_effects"] and translucent["dwm_backdrop"] in allowed_tr,
            f"Unexpected translucent dwm_backdrop {translucent['dwm_backdrop']}, expected {allowed_tr}")
    require(all(item["dwm_dark"] == int(translucent["theme"] in ("dark", "oled"))
                for item in (translucent, solid)),
            "Immersive caption polarity mismatch")
    if legacy_baseline:
        fallback = (18, 26, 34) if translucent["theme"] == "dark" else (243, 248, 252)
    else:
        fallback = palette_for(translucent["theme"])["rail"]
    for name in ("title", "header", "rail"):
        require({tuple(c) for c in solid["samples"][name]} == {fallback},
                f"Expected a solid {name} matching {fallback}, got {solid['samples'][name][:5]}")
        require(len(translucent["samples"][name]) > 1,
                f"Cannot establish wallpaper translucency in {name}")
