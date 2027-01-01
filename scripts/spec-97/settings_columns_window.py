"""Check the one and two column Settings layout on an isolated private desktop.

Widths are logical client widths. Columns are measured from UIA bounds, and anything
painted outside a card is looked for in the window pixels beside and between the cards.
"""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import shutil
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32con as wc
import win32gui as gui

from popover_window import PANEL, PopoverWindow, box, by_id
from reading_window import visible
from settings_window import clipped
from settings_forms_window import alt_left, focused, prepare_many
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
from ssh_cli import calls, invoke, prepare

# Left column, then right column. Both lists are also the order of the single column.
COLUMNS = {
    "general": [["language", "statistics-refresh"], ["quota-providers"]],
    "appearance": [["theme", "backdrop", "surface-wash", "reduce-transparency", "solid-cleartype",
                    "material-diagnostics"],
                   ["font-family-row", "number-font-row", "text-size", "ui-scale", "density",
                    "typography-preview"]],
    "data": [["local-sources", "remote-hosts"], ["sync-defaults", "scheduled-sync"]],
}
HEADERS = {"appearance": [("主题与配色", "Theme & colors"), ("字体与排版", "Typography")]}
CONTROLS = ("ControlType.Button", "ControlType.Edit", "ControlType.RadioButton", "ControlType.CheckBox",
            "ControlType.Slider")
ROWS = {"language", "statistics-refresh", "theme", "backdrop", "text-size", "ui-scale", "density"}
# Shell width where each size gains its second column: rail 232, insets 2 x 20, flow 1120.
DEFAULT = 1392
# 20 px at 150 % : rail 497.14, insets 2 x 30, flow 2400.
LARGE = 2958


class ColumnsWindow(PopoverWindow):
    def unit(self):
        return self.dpi / 96

    def category(self, key):
        self.choose_id(key)
        nodes = self.see("open " + key)
        require([n["id"] for n in nodes if n["selected"] and n["id"] in COLUMNS] == [key], "Wrong category")
        return nodes

    def ready(self):
        until("Forms are still loading", lambda: not any(
            "…" in (n["name"] or "") for n in self.snapshot() if n["role"] == "ControlType.StatusBar"))

    def resize_to(self, width, height=800):
        """Cross the threshold, then wait for the frames that restore the position."""
        self.layout(width, height)
        sleep(.3)

    def columns(self, step, category, expected):
        """Column count, edges, tops and width of the card flow."""
        nodes = self.see(step)
        ids = by_id(nodes)
        unit = self.unit()
        groups = [[ids[key] for key in side if key in ids] for side in COLUMNS[category]]
        require(all(groups), f"{step}: missing settings")
        require(not any(clipped(side[0], ids) for side in groups if expected == 2), f"{step}: scrolled away")
        # Bounds of rows outside the page may be stale. The flow is measured from the rest.
        groups = [[n for n in side if n is side[0] or not clipped(n, ids)] for side in groups]
        edges = [{(round(n["left"]), round(n["right"])) for n in side} for side in groups]
        for side in edges:
            require(max(e[0] for e in side) - min(e[0] for e in side) <= 2
                    and max(e[1] for e in side) - min(e[1] for e in side) <= 2, f"{step}: ragged column {side}")
        left, right = [(min(e[0] for e in side), max(e[1] for e in side)) for side in edges]
        found = 2 if right[0] > left[1] else 1
        require(found == expected, f"{step}: {found} columns instead of {expected}")
        total = (right[1] - left[0]) / unit + 2  # The measured rows sit inside 1 px card borders.
        tops = [round(side[0]["y"] - side[0]["height"] / 2) for side in groups]
        if category in HEADERS:
            heads = [next(n for n in nodes if n["name"] in names and n["role"] != "ControlType.TabItem")
                     for names in HEADERS[category]]
            for tops in ([n["y"] - n["height"] / 2 for n in heads], tops):
                require(expected == 1 or abs(tops[0] - tops[1]) <= 1, f"{step}: uneven tops {tops}")
        if expected == 2:
            require(abs(tops[0] - tops[1]) <= 1, f"{step}: columns start at {tops}")
            require(abs((left[1] - left[0]) - (right[1] - right[0])) <= 2, f"{step}: unequal columns")
        else:
            require(abs(left[0] - right[0]) <= 1 and tops[1] > tops[0], f"{step}: groups are not stacked")
        flow = dict(step=step, client=[v / unit for v in self.size()], columns=found, width=total,
                    card=(left[1] - left[0]) / unit + 2)
        self.receipt.setdefault("flows", []).append(flow)
        return ids, flow

    def gutters(self, name, ids, category):
        """Nothing may be painted between the cards, or right of them."""
        image = self.frame(name)
        unit = self.unit()
        origin = self.client()
        listed = box(ids["settings-list"])
        sides = [[ids[key] for key in side if key in ids] for side in COLUMNS[category]]
        left, right = [(min(n["left"] for n in side), max(n["right"] for n in side)) for side in sides]
        bands = [(max(left[1], right[1]), listed[2])]
        if right[0] > left[1]:
            bands.append((left[1], right[0]))
        for start, end in bands:
            area = image.crop((round(start - origin[0] + 3 * unit), round(listed[1] - origin[1] + 2),
                               round(end - origin[0] - 3 * unit), round(listed[3] - origin[1] - 2)))
            require(area.width > 4, f"{name}: no gutter")
            spread = max(high - low for low, high in area.getextrema())
            require(spread <= 6, f"{name}: painted outside the cards, spread {spread}")
        for node in ids.values():
            if node["offscreen"] or node["role"] not in CONTROLS or not node["focusable"]:
                continue
            if listed[0] <= node["left"] and listed[1] <= node["y"] <= listed[3]:
                column = left if node["left"] < left[1] else right
                require(column[0] - 2 <= node["left"] and node["right"] <= column[1] + 2,
                        f"{name}: {node['id']} leaves its card")


@contextmanager
def opened(args, env, receipt, theme, width=1280, height=800):
    with launch(args.exe, env) as pid:
        win = ColumnsWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("overview", "3,028")
            win.private_input(args.desktop, theme, "auto")
            win.ctrl(",")
            win.focus("settings", "settings-back")
            win.resize_to(width, height)
            yield win
            win.close()


def shown(win, target):
    def inside():
        try:
            visible(win.snapshot(), target, "settings-list")
            return True
        except RuntimeError:
            return False
    until(f"{target} stayed outside the visible page", inside, timeout=2)


def widths(args, env, receipt, db):
    """Both sides of 1120, the promised window widths, and wider windows."""
    expected = {1280: 1, 1360: 1, DEFAULT - 1: 1, DEFAULT: 2, 1440: 2, 1600: 2, 1920: 2, 2560: 2}
    for locale, theme in (("zh", "light"), ("en", "dark")):
        save(db.parent / "desktop.json", dict(locale=locale, theme=theme, backdrop="solid"))
        with opened(args, env, receipt, theme) as win:
            for width, count in expected.items():
                win.resize_to(width)
                for category in COLUMNS:
                    win.category(category)
                    win.ready()
                    step = f"{locale}-{category}-{width}"
                    ids, flow = win.columns(step, category, count)
                    available = width - 232 - 40
                    limit = min(available, 1440 if count == 2 else 980)
                    require(abs(flow["width"] - limit) <= 2, f"{step}: flow is {flow['width']}, not {limit}")
                    win.gutters(step, ids, category)


def large(args, env, receipt, db):
    """20 px text at 150 %. The threshold moves to 2400 available pixels."""
    for locale, theme in (("zh", "dark"), ("en", "light")):
        save(db.parent / "desktop.json", dict(locale=locale, theme=theme, backdrop="solid", text_size=20,
                                              ui_scale=150, schedule_minutes=15))
        with opened(args, env, receipt, theme) as win:
            for width, count in {720: 1, 1600: 1, LARGE - 1: 1, LARGE: 2, 3200: 2}.items():
                win.resize_to(width, 1200 if width > 2000 else 800)
                for category in COLUMNS:
                    win.category(category)
                    win.ready()
                    step = f"large-{locale}-{category}-{width}"
                    ids, flow = win.columns(step, category, count)
                    if width > 2000:
                        limit = 2160 if count == 2 else 1470
                        require(abs(flow["width"] - limit) <= 2, f"{step}: flow is {flow['width']}, not {limit}")
                    win.gutters(step, ids, category)


def stops(nodes):
    """Every Tab stop of the page in document order, which assistive technology follows."""
    start = next(i for i, n in enumerate(nodes) if n["id"] == "settings-list")
    return [n for n in nodes[start:] if n["id"] and n["focusable"]
            and (n["role"] in CONTROLS or n["id"] in ROWS)]


def walk(win, category, expected, count):
    """Tab from the category to the end of the page, then all the way back."""
    nodes = win.category(category)
    win.ready()
    step = f"{category} order in {count}"
    ids, _ = win.columns(step, category, count)
    found = stops(list(ids.values()))
    keys = [n["id"] for n in found]
    require(len(keys) == len(set(keys)), "Repeated stop")
    if count == 2:
        middle = ids[COLUMNS[category][1][0]]["left"] - 4
        sides = [n["left"] > middle for n in found]
        require(sides == sorted(sides) and True in sides and False in sides, f"{step}: right column is not last")
    # A change of side is the only way up. Controls on one line share a top edge.
    for before, after in zip(found, found[1:]):
        if count == 1 or (before["left"] > middle) == (after["left"] > middle):
            require(after["y"] + after["height"] / 2 >= before["y"] - before["height"] / 2, f"{step}: {after['id']} jumps up")
    expected(keys)
    # The last rail control before the page is the last category. Start there.
    win.key(wc.VK_TAB)
    while focused(win.snapshot())[0] in COLUMNS:
        win.key(wc.VK_TAB)
    walked = []
    for key in keys:
        now = focused(win.snapshot())
        require(now == [key], f"{step}: Tab went to {now} instead of {key}")
        shown(win, key)
        walked += now
        win.key(wc.VK_TAB)
    require(focused(win.snapshot())[0] not in keys, f"{step}: Tab did not leave the page")
    for key in reversed(keys):
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.key(wc.VK_TAB)
        now = focused(win.snapshot())
        require(now == [key], f"{step}: Shift+Tab went to {now} instead of {key}")
        shown(win, key)
    with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
        win.key(wc.VK_TAB)
    require(focused(win.snapshot()) == ["data"], f"{step}: Shift+Tab did not return to the rail")
    receipt = win.receipt.setdefault("tab_order", [])
    receipt.append(dict(category=category, columns=count, stops=walked))


def order(args, env, receipt, db):
    """Left column first, forwards and backwards, with 20 hosts and extra folders."""
    prepare_many(env, db)

    def general(keys):
        require(keys[0] == "language" and keys[-1] == "quota-reset"
                and keys.index("statistics-refresh-2") + 1 == keys.index("quota-reload"), f"General order {keys}")

    def appearance(keys):
        left = ["theme", "appearance-reset", "backdrop", "surface-wash-slider", "reduce-transparency-switch",
                "solid-cleartype-switch"]
        right = ["typography-reset", "font-family", "number-font", "text-size", "ui-scale", "density"]
        places = [keys.index(key) for key in left + right]
        require(places == sorted(places), f"Appearance order {keys}")
        require(keys.index("typography-reset") == keys.index("solid-cleartype-switch") + 1,
                "The typography reset is not the first stop of the right column")

    def data(keys):
        hosts = [key for key in keys if key.startswith("ssh-") and key[4].isdigit()]
        require(len(hosts) == 40, f"{len(hosts)} host controls instead of 40")
        places = [keys.index(key) for key in
                  ("source-reload", "ssh-label", "ssh-0-toggle", "ssh-19-remove", "sync-days", "scheduled-sync-0")]
        require(places == sorted(places), f"Data order {keys}")

    checks = dict(general=general, appearance=appearance, data=data)
    for width, count, theme in ((1440, 2, "light"), (1280, 1, "dark")):
        save(db.parent / "desktop.json", dict(locale="zh", theme=theme, backdrop="solid", schedule_minutes=15))
        with opened(args, env, receipt, theme, width) as win:
            for category, check in checks.items():
                walk(win, category, check, count)
                win.frame(f"order-{category}-{count}")
    require(not calls(env), "Walking the forms contacted SSH")


def resize(args, env, receipt, db):
    """Cross the threshold both ways with a position, drafts, a focus and a popover."""
    prepare_many(env, db)
    save(db.parent / "desktop.json", dict(locale="zh", theme="light", backdrop="solid", schedule_minutes=15))

    def top(ids, key):
        return round(box(ids[key])[1] - box(ids["settings-list"])[1])

    with opened(args, env, receipt, "light", DEFAULT - 1) as win:
        unit = win.unit()
        win.category("data")
        win.ready()
        # A setting in the right column stays where it was when there is room.
        win.locate("scheduled-sync")
        before = top(by_id(win.see("scrolled single")), "scheduled-sync")
        win.frame("resize-position-1")
        win.resize_to(DEFAULT)
        ids = by_id(win.see("scrolled double"))
        shown(win, "scheduled-sync")
        now = top(ids, "scheduled-sync")
        win.frame("resize-position-2")
        win.resize_to(DEFAULT - 1)
        after = top(by_id(win.see("scrolled back")), "scheduled-sync")
        win.tell("position", [before, now, after])
        require(abs(before - after) <= 3, f"Position {before} -> {now} -> {after}")

        # Drafts, selection and focus live through several crossings.
        win.choose_id("ssh-label")
        win.enter("draft-label")
        win.choose_id("sync-days")
        win.enter("45")
        for width in (DEFAULT, DEFAULT - 1, 1600, 1280):
            win.resize_to(width)
            nodes = win.focus(f"draft at {width}", "sync-days")
            values = {n["id"]: n["value"] for n in nodes if n["id"] in ("ssh-label", "sync-days")}
            require(values == {"ssh-label": "draft-label", "sync-days": "45"}, f"Lost drafts: {values}")
            require([n["id"] for n in nodes if n["selected"] and n["id"] in COLUMNS] == ["data"], "Lost category")
            shown(win, "sync-days")
            win.frame(f"resize-draft-{width}")
        win.enter("6")
        win.see("typing goes on")
        require(by_id(win.snapshot())["sync-days"]["value"] == "456", "Typing did not continue in the field")

        # A control in the left column, far below the first screen.
        win.resize_to(1440)
        win.choose_id("ssh-12-toggle")
        for width in (1280, 1440):
            win.resize_to(width)
            win.focus(f"host at {width}", "ssh-12-toggle")
            shown(win, "ssh-12-toggle")
        # Another category was left in two columns and comes back in one.
        win.category("appearance")
        win.resize_to(1440)
        win.columns("appearance double", "appearance", 2)
        win.category("data")
        win.resize_to(1280)
        win.category("appearance")
        win.columns("appearance single", "appearance", 1)

        # The open font list follows its button into the other layout.
        for key, height in (("font-family", 800), ("number-font", 800), ("number-font", 560)):
            win.resize_to(1440, height)
            win.choose_id(key)
            win.opened(f"{key} open", key)
            win.enter("con")
            for width in (1280, DEFAULT, DEFAULT - 1, 1600):
                win.resize_to(width, height)
                ids, side = win.opened(f"{key} at {width}x{height}", key)
                require(ids["font-filter" if key == "font-family" else "number-font-filter"]["focused"]
                        and (side != "over" or height < 800), f"Popover lost its focus or trigger at {width}: {side}")
                shown(win, key)
                if side == "over":  # Neither side of the trigger has room in a low window.
                    win.frame(f"resize-{key}-{height}-{width}")
                    continue
                gap = (box(ids[PANEL[key]])[1] - box(ids[key])[3] if side == "below"
                       else box(ids[key])[1] - box(ids[PANEL[key]])[3]) / unit
                require(0 <= gap <= 8, f"Popover is {gap} px away from its trigger")
                win.frame(f"resize-{key}-{height}-{width}")
            win.key(wc.VK_ESCAPE)
            win.closed(f"{key} closed", key)
    require(not calls(env), "Resizing contacted SSH")


def jump(args, env, receipt, db):
    """Results stay in one column. Opening one scrolls to either column and marks the setting."""
    prepare_many(env, db)
    targets = [("等宽数字", "number-font", "number-font-row"), ("密度", "density", "density"),
               ("定时同步", "scheduled-sync", "scheduled-sync"), ("额度", "quota-providers", "quota-providers"),
               ("同步", "sync-defaults", "sync-defaults"), ("SSH", "remote-hosts", "remote-hosts"),
               ("主题", "theme", "theme")]
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid", schedule_minutes=15))
    for width, height in ((1440, 800), (1600, 560)):
        with opened(args, env, receipt, "dark", width, height) as win:
            for query, focus, row in targets:
                win.ctrl("F")
                win.ctrl("A")
                win.enter(query)
                nodes = win.see("find " + query, "搜索结果")
                found = [n for n in stops(nodes) if n["role"] == "ControlType.Button"]
                require(found and len({round(n["left"]) for n in found}) == 1
                        and all(n["width"] / win.unit() <= 980 for n in found), "Results are not one column")
                if height == 800 and query == "同步":
                    win.frame("jump-results")
                win.key(wc.VK_RETURN)
                win.ready()
                nodes = win.focus(f"land on {query} {width}x{height}", focus)
                lit = win.frame(f"jump-{row}-{height}-lit")
                ids = by_id(nodes)
                shown(win, focus)
                left, top, right, _ = box(ids[row])
                view = box(ids["settings-list"])
                side = next(i for category in COLUMNS.values() for i, rows in enumerate(category) if row in rows)
                require((left > (view[0] + view[2]) / 2 - 40) == bool(side), f"{row} is in the wrong column")
                sleep(2)
                plain = win.frame(f"jump-{row}-{height}-plain")
                origin = win.client()
                x = round((left + right) / 2 - origin[0])
                edge = [y for y in range(round(top - origin[1]) - 4, round(top - origin[1]) + 3)
                        if lit.getpixel((x, y)) != plain.getpixel((x, y))]
                require(edge, f"{query} was not highlighted briefly")
                win.receipt.setdefault("landings", []).append(
                    dict(query=query, size=[width, height], top=round((top - view[1]) / win.unit()), column=side))


def content(args, env, receipt, db):
    """Long names, warnings and missing fonts in the narrowest cards of both layouts."""
    policy = db.parent / "sync-policy.json"
    home = Path(env["USERPROFILE"])
    folders = [home / "Documents" / (f"long-{n}-" + "nested-folder-" * 8) for n in range(5)]
    for folder in folders:
        folder.mkdir()
    save(policy, dict(version=1, sources=dict(enabled=["pi"], paths=dict(
        pi=dict(folders=[str(folder) for folder in folders])))))
    for label in ("unbroken" + "x" * 120, "机房甲区长标题主机" * 4 + "7", "many short words " * 7 + "end"):
        invoke(env, "remote", "add", label, "host-" + "name-" * 8 + "end.invalid")
    (Path(env["SSH_FIXTURE"]) / "calls").write_text("")
    sizes = [(14, 100, DEFAULT, 800, 2), (14, 100, 720, 800, 1), (20, 100, 1971, 1000, 1), (20, 100, 1972, 1000, 2),
             (20, 150, LARGE, 1200, 2), (20, 150, 720, 800, 1)]
    for locale, theme in (("zh", "light"), ("en", "dark")):
        for text, scale, width, height, count in sizes:
            save(db.parent / "desktop.json", dict(
                locale=locale, theme=theme, backdrop="solid", text_size=text, ui_scale=scale,
                font_family="Unavailable Fixture With A Very Long Family Name Indeed",
                number_font="Unavailable Monospace Fixture With A Very Long Family Name", schedule_minutes=15))
            with opened(args, env, receipt, theme, width, height) as win:
                for category in COLUMNS:
                    win.category(category)
                    win.ready()
                    step = f"content-{locale}-{category}-{text}-{scale}-{width}"
                    ids, _ = win.columns(step, category, count)
                    win.gutters(step, ids, category)
                    if category == "data":
                        for key in ("ssh-0-remove", "ssh-2-remove", "source-pi-toggle"):
                            win.locate(key)
                            sleep(.2)
                            win.gutters(f"{step}-{key}", by_id(win.see(step + key)), category)
                            if key == "ssh-0-remove":
                                win.choose_id(key)
                                win.focus("confirmation", "ssh-keep")
                                shown(win, "ssh-keep")
                                win.gutters(f"{step}-confirm", by_id(win.see(step + " confirm")), category)
                                win.key(wc.VK_ESCAPE)
        # The page warning lines up with the cards in both layouts.
        (db.parent / "desktop.json").write_bytes(b'{"theme":')
        for width, count in ((1280, 1), (1600, 2)):
            with opened(args, env, receipt, "dark", width) as win:
                if locale == "en":
                    win.ctrl("L")
                ids, flow = win.columns(f"warning-{locale}-{width}", "general", count)
                button = ids["recover-preferences"]
                right = max(ids[key]["right"] for side in COLUMNS["general"] for key in side)
                require(abs(button["right"] - right) <= 3 * win.unit(), "The warning does not line up with the cards")
                win.gutters(f"warning-{locale}-{width}", ids, "general")
    require(not calls(env), "Layout contacted SSH")


def layers(args, env, receipt, db):
    """Returning from a jump still closes one layer at a time after a change of columns."""
    save(db.parent / "desktop.json", dict(locale="zh", theme="light", backdrop="solid"))
    with opened(args, env, receipt, "light", 1440) as win:
        for back in (lambda: win.key(wc.VK_ESCAPE), lambda: alt_left(win)):
            win.ctrl("F")
            win.ctrl("A")
            win.enter("等宽数字")
            win.key(wc.VK_RETURN)
            win.closed("jumped", "number-font")
            win.key(wc.VK_RETURN)
            win.opened("list", "number-font")
            win.resize_to(1280)
            win.opened("list in one column", "number-font")
            back()
            win.closed("list closed", "number-font")
            win.resize_to(1440)
            win.focus("still on the trigger", "number-font")
            back()
            win.focus("results", "edit-value", "搜索结果")
            back()
            win.focus("search cleared", "edit-value", absent=["搜索结果"])


CASES = dict(widths=widths, large=large, order=order, resize=resize, jump=jump, content=content, layers=layers)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "ssh", "db", "out"):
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
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop", case=args.case,
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), cli_sha256=digest(args.cli),
                   ssh_sha256=digest(args.ssh))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            base = Path(work) / "bin"
            prepare(base, args.cli, args.ssh, env)
            args.exe = Path(shutil.copy(args.exe, base))
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                CASES[args.case](args, env, receipt, db)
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
