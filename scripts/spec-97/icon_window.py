"""#126. Check the running window's icons and title bar on a private desktop.

Works with debug and Release builds. Never switches desktops or reads the real
taskbar; that needs a separate foreground capture with the user's consent.
"""
import argparse
import ctypes
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from PIL import Image
import win32con as wc
import win32gui as gui

from shell_material import palette_for, ratio
from first_window import GET_BITS
from shell_window import (USER, ShellWindow, assert_private, check_exe, digest,
                          fixture, launch, private_desktop, require, save)

ICON = Path(__file__).resolve().parents[2] / "desktop/native/packaging/icon.ico"
THEMES = ("light", "dark", "oled")
GCLP_HICON, GCLP_HICONSM = -14, -34
USER.GetClassLongPtrW.restype = ctypes.c_void_p
USER.GetClassLongPtrW.argtypes = (ctypes.c_void_p, ctypes.c_int)


def draw(icon, size):
    """Render an icon handle over a colour it does not use, so alpha is compared too."""
    screen = gui.GetDC(0)
    target = gui.CreateCompatibleDC(screen)
    bitmap = gui.CreateCompatibleBitmap(screen, size, size)
    previous = gui.SelectObject(target, bitmap)
    brush = gui.CreateSolidBrush(0xFF00FF)
    try:
        gui.DrawIconEx(target, 0, 0, icon, size, size, 0, brush, wc.DI_NORMAL)
        data = ctypes.create_string_buffer(size * size * 4)
        require(GET_BITS(int(bitmap), len(data), data) == len(data), "Expected 32-bit icon pixels")
        return Image.frombytes("RGB", (size, size), data, "raw", "BGRX")
    finally:
        gui.SelectObject(target, previous)
        gui.DeleteObject(bitmap)
        gui.DeleteObject(brush)
        gui.DeleteDC(target)
        gui.ReleaseDC(0, screen)


def icon_size(icon):
    _, _, _, mask, color = gui.GetIconInfo(icon)
    try:
        return gui.GetObject(color or mask).bmWidth
    finally:
        for bitmap in (mask, color):
            if bitmap:
                gui.DeleteObject(bitmap)


def window_icons(win):
    """Resolve big and small icons in the order the shell does: window, then class."""
    win.check()
    found = {}
    for name, message, class_index in [("big", wc.ICON_BIG, GCLP_HICON),
                                       ("small", 2, GCLP_HICONSM)]:  # 2 is ICON_SMALL2
        sent = gui.SendMessage(win.hwnd, wc.WM_GETICON, message, win.dpi)
        owned = USER.GetClassLongPtrW(win.hwnd, class_index)
        icon = sent or owned
        require(icon, f"The window has no {name} icon")
        size = icon_size(icon)
        actual = draw(icon, size)
        source = gui.LoadImage(0, str(ICON), wc.IMAGE_ICON, size, size, wc.LR_LOADFROMFILE)
        try:
            expected = draw(source, size)
        finally:
            gui.DestroyIcon(source)
        default = draw(gui.LoadIcon(0, wc.IDI_APPLICATION), size)
        different = lambda image: sum(a != b for a, b in zip(actual.getdata(), image.getdata()))
        found[name] = dict(wm_geticon=bool(sent), class_icon=bool(owned), size=size,
                           pixels_different_from_source=different(expected),
                           pixels_different_from_default=different(default))
        actual.save(win.out / f"{win.receipt['build']}-window-{name}.png")
        require(found[name]["pixels_different_from_default"] > size * size // 4,
                f"The {name} icon is the system default")
        # Windows may scale the class icon to make the small one. Allow for
        # resampling, but not for a different drawing.
        mean = sum(abs(a - b) for x, y in zip(actual.getdata(), expected.getdata())
                   for a, b in zip(x, y)) / (size * size * 3)
        found[name]["mean_channel_difference"] = round(mean, 2)
        require(mean < 24, f"The {name} icon differs from packaging/icon.ico: {mean:.1f}")
    return found


def title_mark(image, theme, dpi):
    """The mark occupies 24 logical px at (12, 12), directly before the product name."""
    scale = lambda n: round(n * dpi / 96)
    region = image.crop((scale(12), scale(12), scale(36), scale(36))).convert("RGB")
    rail = palette_for(theme)["rail"]
    pixels = list(region.getdata())
    plate = sorted((p for p in pixels if ratio(p, (0, 0, 0)) < 3 and p[2] > p[0] + 40), key=sum)
    require(len(plate) > len(pixels) // 3, f"{theme}: no application icon in the title bar")
    plate = plate[len(plate) // 2]
    bars = sum(ratio(p, plate) >= 3 for p in pixels if p != rail) / len(pixels)
    visible = sum(ratio(p, rail) >= 3 for p in pixels) / len(pixels)
    require(bars >= .1 and visible >= bars / 3, f"{theme}: illegible mark {bars:.3f} {visible:.3f}")
    return region, dict(plate=plate, distinct_from_plate=round(bars, 3),
                        distinct_from_title_bar=round(visible, 3))


def exercise(args, env, db, receipt):
    preferences = db.parent / "desktop.json"
    for theme in THEMES:
        document = dict(theme="light" if theme == "light" else "dark", backdrop="solid",
                        solid_cleartype=True)
        if theme == "oled":
            document["oled_black"] = True
        preferences.write_text(json.dumps(document), encoding="utf-8")
        with launch(args.exe, env) as pid:
            win = ShellWindow(pid, env, args.out, receipt)
            win.layout(1280)
            win.see(f"{theme} overview", "3,028", "最大化")
            if "icons" not in receipt:
                receipt["icons"] = window_icons(win)
            # A labelled capture does not look for the tinted chart colours the bars no longer use.
            win.capture(1280, theme, "icon")
            shot = receipt["images"][-1]
            with Image.open(args.out / shot["file"]) as image:
                region, shot["title_mark"] = title_mark(image, theme, win.dpi)
            region.save(args.out / f"mark-{theme}.png")
            # The icon stays part of the drag area, and the buttons keep their places.
            for x, y, code in [(24, 24, wc.HTCAPTION), (300, 16, wc.HTCAPTION),
                               (1165, 16, wc.HTMINBUTTON), (1211, 16, wc.HTMAXBUTTON),
                               (1257, 16, wc.HTCLOSE)]:
                win.hit(x, y, code)
            win.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if (args.out / "receipt.json").exists():
            receipt = json.loads((args.out / "receipt.json").read_bytes())
            print(receipt.get("error") or json.dumps(receipt["icons"]))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   build=args.exe.parent.name, launches=[], steps=[], images=[],
                   exe_sha256=digest(args.exe), icon_sha256=digest(ICON))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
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
