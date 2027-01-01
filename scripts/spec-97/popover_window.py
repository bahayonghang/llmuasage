"""Exercise the shared popover through the two font pickers on a private desktop.

Everything is read from UIA bounds, saved preferences and window pixels. The
composition, contrast and loading cases need the separate diagnostic build: F8 marks
the selected text, F9 commits it, POPOVER_TWO_COLOURS injects system colours and
POPOVER_SLOW_FONTS delays reading the installed fonts.
"""
import argparse
from contextlib import contextmanager
from pathlib import Path
import json
import sys
from tempfile import TemporaryDirectory
from time import sleep

from PIL import Image
import win32api
import win32con as wc
import win32gui as gui

from reading_window import ReadingWindow, saved_document, visible
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
from status_window import pixels

MARGIN = 8
CAPTION = 48
PANEL = {"font-family": "font-picker", "number-font": "number-font-picker"}
PAGE = ("font-family-row", "number-font-row", "text-size", "ui-scale", "density",
        "typography-preview", "settings-list")


def box(node):
    half = node["height"] / 2
    return node["left"], node["y"] - half, node["right"], node["y"] + half


def by_id(nodes):
    return {node["id"]: node for node in nodes if node["id"]}


def check_placement(panel, trigger, client, dpi):
    """The panel stays in the window, clear of the caption, next to its trigger."""
    unit = dpi / 96
    left, top, right, bottom = panel
    require(left >= client[0] + MARGIN * unit - 1.5 and right <= client[2] - MARGIN * unit + 1.5
            and top >= client[1] + CAPTION * unit - 1.5 and bottom <= client[3] - MARGIN * unit + 1.5,
            f"Popover {panel} leaves the window {client}")
    if top >= trigger[3] - 1:
        return "below"
    if bottom <= trigger[1] + 1:
        return "above"
    return "over"


class PopoverWindow(ReadingWindow):
    def __init__(self, *args):
        super().__init__(*args)
        pattern = "[System.Windows.Automation.ExpandCollapsePattern]::ExpandCollapseStateProperty"
        self.query = (self.query
                      .replace("$cache.Push()", f"$cache.Add({pattern})\n$cache.Push()")
                      .replace("name=$c.Name;", f"name=$c.Name; expanded=[string]$node.GetCachedPropertyValue({pattern});"))

    def capture_overview(self, *_, **__):
        """Startup frames belong to the shell checks."""

    def client(self):
        left, top = gui.ClientToScreen(self.hwnd, (0, 0))
        width, height = self.size()
        return left, top, left + width, top + height

    def frame(self, name):
        """Keep every frame, whatever the client size."""
        self.check()
        require(not self.interactive, "Popover frames belong to the private desktop")
        with pixels(self) as read:
            image = Image.frombytes("RGB", self.size(), read().tobytes(), "raw", "BGRX")
        path = self.out / f"{name}.png"
        require(not path.exists(), "Repeated popover frame " + name)
        image.save(path)
        self.receipt["images"].append(dict(file=path.name, sha256=digest(path), client_px=self.size(),
                                           step_count=len(self.receipt["steps"])))
        return image

    def press_at(self, x, y):
        """Left click at a screen point, whatever control is there."""
        self.check()
        point = gui.ScreenToClient(self.hwnd, (round(x), round(y)))
        width, height = self.size()
        require(0 <= point[0] < width and 0 <= point[1] < height, "Click outside test window")
        where = win32api.MAKELONG(*point)
        for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON), (wc.WM_LBUTTONUP, 0)]:
            gui.PostMessage(self.hwnd, msg, state, where)
            sleep(.06)
        sleep(.15)

    def wheel_at(self, x, y, notches):
        left, top, right, bottom = self.client()
        self.scroll(notches, (x - left) / (right - left), (y - top) / (bottom - top))
        sleep(.25)

    def page(self, nodes):
        ids = by_id(nodes)
        return {key: (round(ids[key]["y"]), round(ids[key]["height"])) for key in PAGE if key in ids}

    def opened(self, step, key):
        """Snapshot an open picker and check everything that must always hold."""
        nodes = self.see(step)
        ids = by_id(nodes)
        panel = PANEL[key]
        require(panel in ids, f"{step}: {panel} is not open")
        require([k for k in PANEL.values() if k in ids] == [panel], f"{step}: more than one popover")
        require(ids[key]["expanded"] == "Expanded", f"{step}: trigger reports {ids[key]['expanded']}")
        require(ids[panel]["name"] and ids[panel]["role"] == "ControlType.Group", "Unnamed popover")
        side = check_placement(box(ids[panel]), box(ids[key]), self.client(), self.dpi)
        self.receipt.setdefault("placements", []).append(
            dict(step=step, side=side, panel=box(ids[panel]), trigger=box(ids[key]), client=self.client()))
        return ids, side

    def closed(self, step, key, focus=None):
        nodes = self.see(step)
        ids = by_id(nodes)
        require(not set(PANEL.values()) & ids.keys(), f"{step}: popover still open")
        require(key not in ids or ids[key]["expanded"] == "Collapsed", f"{step}: trigger still expanded")
        focused = [n["id"] for n in nodes if n["focused"]]
        require(focused == [focus or key], f"{step}: focus on {focused}")
        return nodes

    def tell(self, step, value):
        self.receipt.setdefault("observations", []).append([step, value])


@contextmanager
def opened(args, env, receipt, theme, width=1280, height=800):
    with launch(args.exe, env) as pid:
        win = PopoverWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("overview", "3,028")
            win.private_input(args.desktop, theme, "auto")
            win.ctrl(",")
            nodes = win.see("settings")
            win.click(by_id(nodes)["appearance"]["name"], nodes)
            win.layout(width, height)
            yield win
            win.close()


def bring(win, key, low=False):
    """Scroll until the trigger is whole, near the top or the bottom of the list."""
    for attempt in range(40):
        ids = by_id(win.snapshot())
        top, bottom = box(ids[key])[1::2]
        view = box(ids["settings-list"])
        whole = view[1] <= top and bottom <= view[3]
        near = view[3] - bottom if low else top - view[1]
        # Enlarged lines move more than one trigger per notch. Settle for a whole one.
        if whole and (near < (bottom - top) * 1.6 or attempt > 12):
            return
        # The list ends before some rows can reach the top of it.
        before = win.page(ids.values())
        down = top > view[1] if not low else bottom > view[3]
        left, right = view[0], view[2]
        win.wheel_at(left + (right - left) * .6, (view[1] + view[3]) / 2, -1 if down else 1)
        if win.page(win.snapshot()) == before and whole:
            return
    raise RuntimeError("Could not place " + key)


def rest_at(win, key, view, gap, low=False, line=24):
    """Scroll until the control's edge is `gap` logical pixels inside the same edge of `view`.

    A negative gap hides part of the control. One notch scrolls three lines of text."""
    rate = 3 * line * win.dpi / 96
    for _ in range(40):
        ids = by_id(win.snapshot())
        top, bottom = box(ids[key])[1::2]
        edge = box(ids[view])
        off = (edge[3] - bottom if low else top - edge[1]) - gap * win.dpi / 96
        if abs(off) <= 1.6:
            return ids
        # Hold the wheel over the row itself. Something below it may scroll on its own.
        x, y = shown_part(ids, key, view) if edge[1] < bottom and top < edge[3] else (ids[view]["x"], ids[view]["y"])
        if abs(off) > rate:
            off = rate if off > 0 else -rate
        # A whole notch is 120. Anything less scrolls by the same share of it.
        delta = round(off / rate * 120) * (1 if low else -1)
        where = gui.ScreenToClient(win.hwnd, (round(x), round(y)))
        gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(*where))
        gui.PostMessage(win.hwnd, wc.WM_MOUSEWHEEL, win32api.MAKELONG(0, delta & 65535),
                        win32api.MAKELONG(round(x), round(y)))
        sleep(.25)
    raise RuntimeError(f"Could not rest {key} {gap} px inside {view}")


def shown_part(ids, key, view):
    """The middle of what a clipped control still shows."""
    left, top, right, bottom = box(ids[key])
    edge = box(ids[view])
    return (left + right) / 2, (max(top, edge[1]) + min(bottom, edge[3])) / 2


def whole(ids, key, view):
    top, bottom = box(ids[key])[1::2]
    edge = box(ids[view])
    return edge[1] - 1 <= top and bottom <= edge[3] + 1


def options(ids, prefix):
    return [n for key, n in ids.items() if key.startswith(prefix + "-") and n["role"] == "ControlType.ListItem"]


def basic(args, env, receipt, file):
    """Every closing rule, the unmoved page and live font changes at the default size."""
    zh = dict(locale="zh", theme="dark", backdrop="solid", filter={"timezone": "America/New_York"})
    save(file, zh)
    with opened(args, env, receipt, "dark") as win:
        bring(win, "font-family")
        before = win.page(win.snapshot())
        require({"font-family-row", "settings-list"} <= before.keys(), "Missing page anchors")

        def unmoved(step, nodes):
            require(win.page(nodes) == before, f"{step}: page moved {before} -> {win.page(nodes)}")

        win.choose_id("font-family")
        ids, side = win.opened("open below", "font-family")
        require(side == "below" and ids["font-filter"]["focused"], "Expected the search box below the trigger")
        require(ids["font-family"]["value"] == "Segoe UI" and ids["font-family"]["name"] == "字体", "Trigger value")
        unmoved("open", ids.values())
        panel = box(ids["font-picker"])
        count = options(ids, "font-option")
        require(0 < len(count) <= 9, f"List is not virtual: {len(count)} options")
        total = int(ids["font-count"]["name"].split()[0])
        win.tell("installed body fonts", total)
        require(total > len(count), "Fixture needs more fonts than the list shows")
        win.frame("basic-open")

        win.enter("consol")
        ids, _ = win.opened("search", "font-family")
        require(box(ids["font-picker"]) == panel, "Search resized the popover")
        unmoved("search", ids.values())
        win.frame("basic-search")
        win.enter("zzz")
        ids, _ = win.opened("no match", "font-family")
        require(ids["font-list-status"]["name"] == "没有匹配的字体。", "Missing empty state")
        require(box(ids["font-picker"]) == panel, "Empty state resized the popover")
        unmoved("no match", ids.values())
        win.frame("basic-empty")
        win.key(wc.VK_ESCAPE)
        unmoved("esc", win.closed("Esc closes one layer", "font-family"))
        win.key(wc.VK_RETURN)
        win.opened("open for Alt+Left", "font-family")
        with win.hold(wc.VK_MENU, wc.VK_LMENU):
            win.key(wc.VK_LEFT)
        unmoved("alt+left", win.closed("Alt+Left closes one layer", "font-family"))
        win.see("still in settings", "外观与排版", contains=["字号 ·"])

        # The press over another control closes the popover and does nothing else.
        for target in ("general", "density-2", "typography-reset", "font-family"):
            win.key(wc.VK_RETURN)
            ids, _ = win.opened("open for outside click", "font-family")
            left, top, right, bottom = box(ids["font-picker"])
            node = ids.get(target)
            require(node and not node["offscreen"] and not (left <= node["x"] <= right and top <= node["y"] <= bottom),
                    f"{target} is not outside the popover")
            win.press_at(node["x"], node["y"])
            unmoved("outside", win.closed(f"outside click on {target}", "font-family"))
            win.see("same category", contains=["字号 ·", "密度 ·"])
        require("density" not in saved_document(file), "An outside click reached the page")

        win.key(wc.VK_RETURN)
        ids, _ = win.opened("open for wheel", "font-family")
        view = box(ids["settings-list"])
        for x, y in [(view[0] + 30, view[1] + 30), (view[0] + 30, view[3] - 30)]:
            for notches in (-3, 3, -3):
                win.wheel_at(x, y, notches)
        ids, _ = win.opened("wheel over background", "font-family")
        unmoved("wheel over background", ids.values())
        rows = {n["id"] for n in options(ids, "font-option")}
        listed = ids["font-list"]
        win.wheel_at(listed["x"], listed["y"], -5)
        ids, _ = win.opened("wheel over list", "font-family")
        require({n["id"] for n in options(ids, "font-option")} != rows, "The list did not scroll")
        for _ in range(4):
            win.wheel_at(listed["x"], listed["y"], 10)
        ids, _ = win.opened("wheel past the end", "font-family")
        unmoved("wheel past the end of the list", ids.values())
        # The caption buttons are outside too. They must not act through the popover.
        for x in (1165, 1211, 1257, 300):
            win.hit(x, 16, wc.HTCLIENT)

        # Arrows preview nothing. Enter applies and keeps the popover where it is.
        saved = file.read_bytes()
        win.key(wc.VK_DOWN)
        for _ in range(2):
            win.key(wc.VK_DOWN)
        ids, _ = win.opened("highlight only", "font-family")
        require(file.read_bytes() == saved and ids["font-family"]["value"] == "Segoe UI", "Arrow keys applied a font")
        fonts = []
        for step in range(3):
            win.key(wc.VK_RETURN)
            ids, _ = win.opened(f"applied {step}", "font-family")
            chosen = ids["font-family"]["value"]
            until("Font was not saved", lambda value=chosen: saved_document(file).get("font_family") == value)
            fonts.append(chosen)
            focused, = [n for n in ids.values() if n["focused"]]
            require(focused["name"] == chosen and focused["role"] == "ControlType.ListItem",
                    f"Highlight {focused['name']} is not the applied {chosen}")
            visible(ids.values(), focused["id"], "font-list")
            require(max(abs(a - b) for a, b in zip(box(ids["font-picker"]), panel)) <= 1.5,
                    f"Popover moved after {chosen}")
            heights = {round(n["height"]) for n in options(ids, "font-option")}
            require(max(heights) - min(heights) <= 1, f"Uneven rows with {chosen}: {heights}")
            win.frame(f"basic-applied-{step}")
            win.key(wc.VK_DOWN)
            win.key(wc.VK_DOWN)
        require(len(set(fonts)) == 3, f"Expected three fonts, got {fonts}")
        win.tell("applied in one popover", fonts)
        ids, _ = win.opened("before click", "font-family")
        pick = options(ids, "font-option")[1]
        win.press_at(pick["x"], pick["y"])
        ids, _ = win.opened("click applies", "font-family")
        require(ids["font-family"]["value"] == pick["name"], "Click did not apply the font")

        # Focus order: trigger, search, list, then the next control on the page.
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        ids, _ = win.opened("Shift+Tab stays inside", "font-family")
        require(ids["font-filter"]["focused"], "Expected the search box")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        win.closed("Shift+Tab leaves", "font-family")
        win.key(wc.VK_RETURN)
        win.opened("open for Tab", "font-family")
        win.key(wc.VK_TAB)
        win.opened("Tab to list", "font-family")
        win.key(wc.VK_TAB)
        win.closed("Tab leaves", "font-family", "number-font")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        win.focus("back on trigger", "font-family")
        win.key(wc.VK_RETURN)
        win.opened("open for resize", "font-family")
        # Another window taking over is not leaving the popover.
        for active in (wc.WA_INACTIVE, wc.WA_ACTIVE):
            gui.PostMessage(win.hwnd, wc.WM_ACTIVATE, active, 0)
            sleep(.3)
            win.opened("window deactivated" if not active else "window reactivated", "font-family")
        for width, height in ((720, 800), (1600, 800), (668, 480), (1280, 800)):
            win.layout(width, height)
            win.opened(f"resized to {width}x{height}", "font-family")
        win.key(wc.VK_ESCAPE)
        win.closed("Esc after resize", "font-family")

        bring(win, "number-font", low=True)
        win.layout(1280, 560)
        bring(win, "number-font", low=True)
        at_rest = win.page(win.snapshot())
        win.choose_id("number-font")
        ids, side = win.opened("flip above", "number-font")
        require(side == "above", f"Expected the popover above the trigger, got {side}")
        require(win.page(ids.values()) == at_rest, "Flipped popover moved the page")
        require(ids["number-font"]["value"].startswith("自动 · "), "Missing automatic value")
        first, = [n for n in ids.values() if n["id"] == "number-font-option-0"]
        require(first["name"].startswith("自动 (") and first["selected"], "Automatic option is not current")
        win.frame("basic-flip")
        # The automatic option matches by the face it resolves to, so it stays first.
        win.enter("cascadia mono")
        win.key(wc.VK_RETURN)
        ids, _ = win.opened("Enter in search applies", "number-font")
        until("Number font was not saved", lambda: saved_document(file).get("number_font") == "Cascadia Mono")
        require(win.page(ids.values()) == at_rest and ids["number-font"]["value"] == "Cascadia Mono", "Number font value")
        win.key(wc.VK_ESCAPE)
        require(win.page(win.closed("Esc keeps the choice", "number-font")) == at_rest, "Closing moved the page")
        require(saved_document(file).get("number_font") == "Cascadia Mono", "Closing undid the choice")

        # Search results lead to the row. They never open the popover by themselves.
        win.layout(1280)
        win.ctrl("F")
        win.enter("等宽数字")
        win.key(wc.VK_RETURN)
        win.closed("jump highlights the row", "number-font")
        win.frame("basic-jump")
        landed = win.page(win.snapshot())
        win.key(wc.VK_RETURN)
        ids, _ = win.opened("open after jump", "number-font")
        win.key(wc.VK_ESCAPE)
        require(win.page(win.closed("one Esc per layer", "number-font")) == landed, "Jump moved twice")
        win.key(wc.VK_ESCAPE)
        win.focus("second Esc returns to results", "edit-value")


def large(args, env, receipt, file):
    """20 px text at 150 %, narrow and minimum windows, both languages and themes."""
    for locale, theme in (("zh", "light"), ("en", "dark")):
        save(file, dict(locale=locale, theme=theme, backdrop="solid", text_size=20, ui_scale=150,
                        font_family="Unavailable Fixture", number_font="Unavailable Mono",
                        filter={"timezone": "America/New_York"}))
        with opened(args, env, receipt, theme, 720) as win:
            for width, height in ((720, 800), (668, 480), (1280, 800)):
                win.layout(width, height)
                for key in ("font-family", "number-font"):
                    bring(win, key)
                    before = win.page(win.snapshot())
                    win.choose_id(key)
                    ids, side = win.opened(f"{locale} {key} {width}x{height}", key)
                    require(win.page(ids.values()) == before, "Opening moved the page")
                    notice = "字体不可用" if locale == "zh" else "ont unavailable"
                    left, top, right, bottom = box(ids[PANEL[key]])
                    inside = [n["name"] for n in receipt["steps"][-1]["uia"] if n["role"] == "ControlType.Text"
                              and left <= n["left"] and n["right"] <= right and top <= box(n)[1] < bottom
                              and notice in n["name"]]
                    require(inside, f"No fallback notice in {key} at {width}x{height}")
                    for node in ids.values():
                        if node["role"] in ("ControlType.ListItem", "ControlType.Edit") and not node["offscreen"]:
                            require(node["height"] * 96 / win.dpi >= 44, f"Small target {node['id']}")
                    win.frame(f"large-{locale}-{key}-{width}x{height}-{side}")
                    win.key(wc.VK_ESCAPE)
                    require(win.page(win.closed("closed", key)) == before, "Closing moved the page")


def edges(args, env, receipt, file):
    """A trigger at the edge of the list, or cut off by it, stays there from opening to closing."""
    save(file, dict(locale="zh", theme="dark", backdrop="solid", filter={"timezone": "America/New_York"}))
    key, view = "font-family", "settings-list"
    moves = receipt["moves"] = []
    with opened(args, env, receipt, "dark", 1280, 560) as win:
        for gap, low in [(gap, low) for low in (False, True) for gap in (0, 1, 2, 3, -6, -22, -36)]:
            where = f"{gap} px from the {'bottom' if low else 'top'}"
            seen = {}

            def rest():
                ids = rest_at(win, key, view, gap, low)
                seen.update(win.page(ids.values()))
                return ids

            def unmoved(step, nodes):
                page = win.page(nodes)
                shift = page[key + "-row"][0] - seen[key + "-row"][0]
                if page != seen:
                    moves.append(dict(at=where, step=step, shift=shift))
                seen.update(page)

            # The press also moves the focus here, from the control before.
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.key(wc.VK_TAB)
            win.press_at(*shown_part(rest(), key, view))
            unmoved("press", win.opened(f"{where}: press", key)[0].values())
            win.enter("consol")
            unmoved("search", win.opened(f"{where}: search", key)[0].values())
            win.key(wc.VK_ESCAPE)
            unmoved("Esc", win.closed(f"{where}: Esc", key))
            for name, target in (("outside", "general"), ("the trigger", key)):
                rest()
                win.key(wc.VK_RETURN)
                ids = win.opened(f"{where}: Enter", key)[0]
                unmoved("Enter", ids.values())
                win.press_at(*(shown_part(ids, key, view) if target == key else (ids[target]["x"], ids[target]["y"])))
                unmoved("press " + name, win.closed(f"{where}: press {name}", key))
            rest()
            win.key(wc.VK_RETURN)
            win.opened(f"{where}: open to choose", key)
            win.key(wc.VK_DOWN)
            win.key(wc.VK_DOWN)
            win.key(wc.VK_RETURN)
            unmoved("choose", win.opened(f"{where}: choose", key)[0].values())
            win.key(wc.VK_ESCAPE)
            unmoved("Esc after choosing", win.closed(f"{where}: Esc after choosing", key))

        # Moving the focus by keyboard still brings a control that is cut off into view.
        for low in (False, True):
            win.focus("on the trigger", key)
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.key(wc.VK_TAB)
            rest_at(win, key, view, -22, low)
            win.key(wc.VK_TAB)
            require(whole(by_id(win.focus("Tab to the trigger", key)), key, view), "Tab left the trigger cut off")

        # So does closing once the window no longer shows a trigger that it did show.
        for width, height, smaller in ((1280, 800, (1280, 480)), (1600, 800, (720, 480))):
            win.layout(width, height)
            if width == 1280:
                rest_at(win, key, view, 8, low=True)
            else:
                # Two columns become one. The right column starts with this section.
                bring(win, key)
            win.key(wc.VK_RETURN)
            win.opened(f"open at {width}x{height}", key)
            win.layout(*smaller)
            ids = win.opened("resized while open", key)[0]
            win.tell(f"{width}x{height} to {smaller}: still in view while open", whole(ids, key, view))
            win.key(wc.VK_ESCAPE)
            ids = by_id(win.closed("closed after the resize", key))
            require(whole(ids, key, view), f"Focus is out of view after {smaller}")
    require(not moves, f"The page moved {len(moves)} times, first {moves[:1]}")


def failure(args, env, receipt, file):
    """A choice that cannot be saved still applies, and the popover says so."""
    import win32file

    save(file, dict(locale="zh", theme="light", backdrop="solid", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "light") as win:
        bring(win, "font-family")
        win.choose_id("font-family")
        win.opened("open", "font-family")
        lock = win32file.CreateFile(str(file), wc.GENERIC_READ, wc.FILE_SHARE_READ, None,
                                    wc.OPEN_EXISTING, 0, None)
        try:
            win.enter("arial")
            win.key(wc.VK_RETURN)
            win.see("save failed", "保存失败，更改仅本次生效。")
            ids, _ = win.opened("save failed in place", "font-family")
            require(ids["font-family"]["value"].startswith("Arial"), "Unsaved font is not in use")
            win.frame("failure-unsaved")
        finally:
            lock.Close()
        win.key(wc.VK_ESCAPE)
        win.closed("closed", "font-family")
        win.click("重试保存")
        until("Retry lost the font", lambda: str(saved_document(file).get("font_family")).startswith("Arial"))
    file.write_bytes(b'{"theme":')
    damaged = file.read_bytes()
    with opened(args, env, receipt, "dark") as win:
        win.choose_id("font-family")
        win.opened("open read-only", "font-family")
        win.see("read-only notice", "偏好只读，更改仅本次生效。")
        win.frame("failure-read-only")
        win.key(wc.VK_ESCAPE)
        win.closed("closed", "font-family")
        require(file.read_bytes() == damaged, "Overwrote damaged preferences")


def composition(args, env, receipt, file):
    """Esc belongs to the input method until the composition ends."""
    receipt["simulated_composition"] = True
    save(file, dict(locale="zh", theme="dark", backdrop="solid", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "dark") as win:
        win.choose_id("font-family")
        win.enter("ari")
        win.ctrl("A")
        win.key(wc.VK_F8)
        for key in (wc.VK_ESCAPE, wc.VK_RETURN):
            win.key(key)
            ids, _ = win.opened("composing", "font-family")
            require(ids["font-filter"]["focused"] and ids["font-family"]["value"] == "Segoe UI",
                    "A composing key reached the picker")
        win.frame("composition")
        win.key(wc.VK_F9)
        win.opened("committed", "font-family")
        win.key(wc.VK_ESCAPE)
        win.closed("Esc after commit", "font-family")


def contrast(args, env, receipt, file):
    """Only system colours, a dashed focus ring and an opaque panel."""
    receipt["simulated_contrast"] = True
    env = dict(env, POPOVER_TWO_COLOURS="1")
    for mode in ("dark", "light"):
        save(file, dict(locale="zh", theme=mode, backdrop="mica", filter={"timezone": "America/New_York"}))
        with opened(args, env, receipt, mode) as win:
            bring(win, "font-family")
            win.choose_id("font-family")
            win.key(wc.VK_DOWN)
            win.key(wc.VK_DOWN)
            ids, _ = win.opened("focused option", "font-family")
            image = win.frame(f"contrast-{mode}").convert("L")
            left, top = win.client()[:2]
            panel = [round(v) for v in box(ids["font-picker"])]
            area = image.crop((panel[0] - left + 2, panel[1] - top + 2, panel[2] - left - 2, panel[3] - top - 2))
            levels = area.histogram()
            background = 0 if mode == "dark" else 255
            require(levels[background] > area.width * area.height * .6 and levels[255 - background] > 500,
                    "Popover does not use the system colours")
            focused, = [n for n in ids.values() if n["focused"]]
            x0, y0, x1, _ = [round(v) for v in box(focused)]
            # Fractional scaling blurs the dashes and moves them by up to one pixel.
            edges = [[image.getpixel((x, y0 - top + dy)) for x in range(x0 - left + 20, x1 - left - 20)]
                     for dy in range(4)]
            require(any(min(sum(v < 64 for v in edge), sum(v > 191 for v in edge)) > len(edge) * .2
                        for edge in edges), "Missing dashed focus ring")
            other = [n for n in options(ids, "font-option") if n["id"] != focused["id"]][1]
            gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(
                *gui.ScreenToClient(win.hwnd, (round(other["x"]), round(other["y"])))))
            sleep(.25)
            win.frame(f"contrast-{mode}-hover")


def loading(args, env, receipt, file):
    """Open before the fonts are read. The same popover then shows the current font."""
    env = dict(env, POPOVER_SLOW_FONTS="1")
    save(file, dict(locale="zh", theme="dark", oled_black=True, font_family="Verdana",
                    filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "dark") as win:
        win.choose_id("font-family")
        ids, _ = win.opened("loading", "font-family")
        require(ids["font-list-status"]["name"] == "正在读取本机字体…", "Missing loading state")
        panel = box(ids["font-picker"])
        win.frame("loading")
        until("Fonts never arrived", lambda: "font-list" in by_id(win.snapshot()), timeout=20)
        ids, _ = win.opened("loaded", "font-family")
        require(box(ids["font-picker"]) == panel, "Loading resized the popover")
        current, = [n for n in options(ids, "font-option") if n["selected"]]
        require(current["name"] == "Verdana", f"Current font is {current['name']}")
        visible(ids.values(), current["id"], "font-list")
        win.frame("loaded")
        win.key(wc.VK_ESCAPE)
        win.closed("closed", "font-family")


CASES = dict(basic=basic, edges=edges, large=large, failure=failure, composition=composition, contrast=contrast,
             loading=loading)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", choices=CASES, required=True)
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
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), case=args.case)
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                CASES[args.case](args, env, receipt, db.parent / "desktop.json")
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
