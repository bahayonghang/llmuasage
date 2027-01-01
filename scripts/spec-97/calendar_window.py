"""Choose a custom time range in place, on a private non-input desktop.

The disposable copy of the #98 edge fixture holds 3,014 tokens on 2026-11-01 (UTC)
and 14 on 2026-11-02. Before any choice is made the copy gains 1,000 tokens behind the
application's back, so a report that is read too early shows a different total.

The composition, contrast and reads cases need the separate diagnostic build: F8 marks
the selected text, F9 commits it, CALENDAR_TWO_COLOURS injects system colours,
CALENDAR_READS names a log of overview reads, and CALENDAR_SLOW_DAY delays the read of
a range that ends on that day.
"""
import argparse
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path
import json
import sys
from tempfile import TemporaryDirectory
from time import sleep

import win32con as wc
import win32gui as gui

from popover_window import PopoverWindow, box, by_id, check_placement, rest_at, shown_part, whole
from reading_window import saved_document
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
from first_window import change_one_token

PANEL = "range-calendar"
TRIGGER = "custom"
PAGES = ("overview", "records", "sessions", "behavior", "usage", "status")
CONTROLS = ("range-since", "range-until", "range-previous-month", "range-next-month",
            "range-cancel", "range-apply")
PROFILE = dict(locale="zh", theme="dark", backdrop="solid", auto_refresh_ms=0, filter={"timezone": "UTC"})
BOTH, FIRST, SECOND, EARLY = "4,028", "4,014", "14", "3,028"


def day(date):
    return f"range-day-{date}"


class CalendarWindow(PopoverWindow):
    def __init__(self, *args):
        super().__init__(*args)
        kinds = "[System.Windows.Automation.ControlType]"
        query = self.query.replace("::ListItem) {", f"::ListItem -or $c.ControlType -eq {kinds}::DataItem) {{")
        require(query != self.query, "UIA query changed shape")
        self.query = query

    def opened(self, step, *_):
        """Snapshot the open calendar and check what must hold in every state."""
        nodes = self.see(step)
        ids = by_id(nodes)
        require(PANEL in ids and ids[PANEL]["name"], f"{step}: calendar is not open")
        require(ids[TRIGGER]["expanded"] == "Expanded", f"{step}: trigger reports {ids[TRIGGER]['expanded']}")
        side = check_placement(box(ids[PANEL]), box(ids[TRIGGER]), self.client(), self.dpi)
        focused = [n["id"] for n in nodes if n["focused"]]
        require(len(focused) == 1 and focused[0].startswith("range-"), f"{step}: focus on {focused}")
        for key in CONTROLS:
            require(min(ids[key]["width"], ids[key]["height"]) * 96 / self.dpi >= 44, f"Small target {key}")
        cells = self.days(ids)
        require(28 <= len(cells) <= 31, f"{step}: {len(cells)} days")
        # UIA truncates both edges to whole pixels, so a 44 DIP cell on a seam may read one short.
        small = [n["id"] for n in cells if (min(n["width"], n["height"]) + 1) * 96 / self.dpi < 44]
        require(not small, f"{step}: small days {small}")
        self.receipt.setdefault("placements", []).append(
            dict(step=step, side=side, panel=box(ids[PANEL]), trigger=box(ids[TRIGGER]), client=self.client()))
        return ids, focused[0]

    def days(self, ids):
        return [node for key, node in ids.items() if key.startswith("range-day-")]

    def closed(self, step, focus=TRIGGER, *required):
        nodes = self.see(step, *required)
        ids = by_id(nodes)
        require(PANEL not in ids, f"{step}: calendar still open")
        require(TRIGGER not in ids or ids[TRIGGER]["expanded"] in ("Collapsed", "LeafNode"),
                f"{step}: trigger still expanded")
        focused = [n["id"] for n in nodes if n["focused"]]
        require(focused == [focus], f"{step}: focus on {focused}")
        return ids

    def at(self, step, target, month=None, ends=None, message=None):
        ids, focused = self.opened(step)
        require(focused == target, f"{step}: focus on {focused} instead of {target}")
        if month:
            require(ids["range-month"]["name"] == month, f"{step}: shows {ids['range-month']['name']}")
        if ends:
            actual = tuple(ids[key]["value"] or "" for key in ("range-since", "range-until"))
            require(actual == ends, f"{step}: fields {actual} instead of {ends}")
        if message:
            require(message in ids["range-message"]["name"], f"{step}: says {ids['range-message']['name']}")
        return ids

    def open(self, step="open"):
        """The trigger already has focus, so open it from the keyboard."""
        self.key(wc.VK_RETURN)
        return self.at(step, "range-since")

    def press_id(self, key):
        node = by_id(self.snapshot())[key]
        self.press_at(node["x"], node["y"])

    def fill(self, key, value):
        self.press_id(key)
        self.ctrl("A")
        if value:
            self.enter(value)
        else:
            self.key(wc.VK_BACK)

    def back_tab(self):
        with self.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            self.key(wc.VK_TAB)

    def unread(self, step, total):
        """The report behind the calendar is still the one from before."""
        self.opened(step)
        ids = {n["name"] for n in self.receipt["steps"][-1]["uia"] if not n["offscreen"]}
        require(total in ids, f"{step}: the report changed before Apply")


@contextmanager
def opened(args, env, receipt, profile, width=1280, height=800, total=EARLY):
    save(Path(env["LLMUSAGE_HOME"]) / "desktop.json", profile)
    with launch(args.exe, env) as pid:
        win = CalendarWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("overview", total)
            win.private_input(args.desktop, profile["theme"], "auto")
            win.layout(width, height)
            yield win
            win.close()


def basic(args, env, receipt, db):
    """Choose, type, reject, cancel and apply at the default size."""
    file = db.parent / "desktop.json"
    with opened(args, env, receipt, PROFILE) as win:
        change_one_token(db, 1000)
        saved = file.read_bytes()
        before = by_id(win.snapshot())
        anchors = (TRIGGER, "all", "overview-viewport", "reading-sheet", "page")
        win.press_id(TRIGGER)
        today = datetime.now(timezone.utc).date()
        ids = win.at("open from the pointer", "range-since", f"{today.year} 年 {today.month} 月", ("", ""))
        require("今天" in ids[day(today)]["name"], "Today is not marked")
        require([n["id"] for n in win.days(ids) if "今天" in n["name"]] == [day(today)], "More than one today")
        require(all(box(ids[key]) == box(before[key]) for key in anchors), "Opening moved the page")
        require(ids["page"]["name"] == "总览", "The report is hidden")
        win.unread("report stays visible", EARLY)
        win.frame("basic-open")

        # Typing and Enter check one date and turn the calendar to it.
        win.enter("2026-02-29")
        win.key(wc.VK_RETURN)
        win.at("Enter rejects a date that does not exist", "range-since", message="请使用有效日期 YYYY-MM-DD。")
        win.frame("basic-invalid")
        win.ctrl("A")
        win.enter("2026-11-01")
        ids = win.at("editing clears the message", "range-since", message="留空表示不限")
        win.key(wc.VK_RETURN)
        win.at("Enter shows the month", "range-since", "2026 年 11 月", ("2026-11-01", ""))
        win.unread("Enter in a field does not read", EARLY)

        # The next day completes the typed end, the one after that starts again.
        win.press_id(day("2026-11-02"))
        ids = win.at("day completes the range", day("2026-11-02"), ends=("2026-11-01", "2026-11-02"))
        require([n["id"] for n in win.days(ids) if n["selected"]] == [day("2026-11-01"), day("2026-11-02")],
                "Wrong selected days")
        win.press_id(day("2026-11-20"))
        win.at("third pick starts again", day("2026-11-20"), ends=("2026-11-20", ""))
        win.press_id(day("2026-11-05"))
        ids = win.at("reverse order is swapped", day("2026-11-05"), ends=("2026-11-05", "2026-11-20"))
        require(len([n for n in win.days(ids) if n["selected"]]) == 16, "Days in between are not selected")
        win.unread("picking does not read", EARLY)
        win.frame("basic-range")
        require(file.read_bytes() == saved, "A draft reached the preferences")

        # Escape, a press outside and Cancel all keep the applied range.
        win.key(wc.VK_ESCAPE)
        win.closed("Esc", TRIGGER, EARLY, "全部时间")
        win.open()
        ids = win.at("a new draft is empty", "range-since", ends=("", ""))
        left, top, right, bottom = box(ids[PANEL])
        for target in ("7d", "nav-records", "all"):
            node = ids[target]
            require(not (left <= node["x"] <= right and top <= node["y"] <= bottom), f"{target} is not outside")
            win.press_at(node["x"], node["y"])
            win.closed(f"press outside on {target}", TRIGGER, EARLY, "全部时间", "总览")
            win.open(f"reopen after {target}")
        win.enter("2026-11-01")
        win.press_id("range-cancel")
        win.closed("Cancel", TRIGGER, EARLY, "全部时间")
        require(file.read_bytes() == saved, "A cancelled range was saved")

        # Only Apply reads and saves.
        win.open("open to apply")
        win.enter("2026-11-01")
        win.key(wc.VK_RETURN)
        win.fill("range-until", "2026-11-01")
        win.unread("complete range is still a draft", EARLY)
        win.press_id("range-apply")
        ids = win.closed("apply one day", TRIGGER, FIRST, "2026-11-01 → 2026-11-01")
        require(ids[TRIGGER]["value"] == "2026-11-01 → 2026-11-01", "Trigger does not carry the range")
        until("Range was not saved", lambda: saved_document(file).get("range_preset") == "custom")
        require({k: saved_document(file)["filter"][k] for k in ("since", "until", "timezone")} ==
                dict(since="2026-11-01", until="2026-11-01", timezone="UTC"), "Wrong saved range")
        win.frame("basic-applied")

        # One end is enough, on either side.
        win.open("open an applied range")
        win.at("fields start from the applied range", "range-since", "2026 年 11 月", ("2026-11-01",) * 2)
        win.fill("range-since", "2026-11-02")
        win.fill("range-until", "")
        win.press_id("range-apply")
        win.closed("only a start", TRIGGER, SECOND, "2026-11-02 → 不限")
        win.open("open to keep only an end")
        win.fill("range-since", "")
        win.fill("range-until", "2026-11-01")
        win.press_id("range-apply")
        win.closed("only an end", TRIGGER, FIRST, "不限 → 2026-11-01")

        # Rejected ranges stay open on the field to correct and never widen the query.
        rejected = [("2026-02-29", "2026-11-31", "range-since", "请使用有效日期 YYYY-MM-DD。"),
                    ("2026-11-01", "2026-11-31", "range-until", "请使用有效日期 YYYY-MM-DD。"),
                    ("2026-11-02", "2026-11-01", "range-until", "结束日期不能早于开始日期。")]
        win.open("open to reject")
        for since, until_, target, message in rejected:
            win.fill("range-since", since)
            win.fill("range-until", until_)
            win.press_id("range-apply")
            win.at(f"rejected {since} to {until_}", target, ends=(since, until_), message=message)
            win.unread("rejected range does not read", FIRST)
        win.frame("basic-order")
        win.key(wc.VK_ESCAPE)
        win.closed("Esc after a rejection", TRIGGER, FIRST, "不限 → 2026-11-01")

        # The complete filter form keeps its own fields and draft.
        win.open("open before Filters")
        win.ctrl("F")
        nodes = win.see("Filters replaces the calendar", "开始日期 · 不限", "结束日期 · 2026-11-01")
        require(PANEL not in by_id(nodes), "Calendar stayed over the form")
        win.press_id(TRIGGER)
        nodes = win.see("Custom in the form edits the draft", "开始日期 · 不限", "结束日期 · 2026-11-01")
        require(PANEL not in by_id(nodes), "The form opened the calendar")
        win.key(wc.VK_ESCAPE)
        win.closed("leaving the form returns to Custom", TRIGGER, FIRST)

        # The newest range wins even when two are applied back to back.
        for since, total in (("2026-11-01", BOTH), ("2026-11-02", SECOND)):
            win.open("open " + since)
            win.fill("range-since", since)
            win.fill("range-until", "")
            win.press_id("range-apply")
        win.closed("last applied range", TRIGGER, SECOND, "2026-11-02 → 不限")


def keyboard(args, env, receipt, db):
    """Every key on the calendar, the Tab order, and an application without a pointer."""
    profile = dict(PROFILE, range_preset="custom", filter=dict(timezone="UTC", since="2024-02-28", until=""))
    save(db.parent / "desktop.json", profile)
    with opened(args, env, receipt, profile) as win:
        change_one_token(db, 1000)
        for _ in range(30):
            win.key(wc.VK_TAB)
            if [n["id"] for n in win.snapshot() if n["focused"]] == [TRIGGER]:
                break
        win.open()
        for target in ("range-until", "range-previous-month", "range-next-month", day("2024-02-28")):
            win.key(wc.VK_TAB)
            win.at("Tab to " + target, target)
        for key, target in [
                (wc.VK_RIGHT, "2024-02-29"), (wc.VK_RIGHT, "2024-03-01"), (wc.VK_LEFT, "2024-02-29"),
                (wc.VK_UP, "2024-02-22"), (wc.VK_DOWN, "2024-02-29"), (wc.VK_HOME, "2024-02-26"),
                (wc.VK_END, "2024-03-03"), (wc.VK_LEFT, "2024-03-02"), (wc.VK_DOWN, "2024-03-09"),
                (wc.VK_END, "2024-03-10"), (wc.VK_RIGHT, "2024-03-11"), (wc.VK_PRIOR, "2024-02-11"),
                (wc.VK_NEXT, "2024-03-11")]:
            win.key(key)
            year, month, _ = target.split("-")
            win.at(f"key {key} to {target}", day(target), f"{year} 年 {int(month)} 月")
        for _ in range(2):
            win.key(wc.VK_TAB)
        win.at("Tab to Apply", "range-apply")
        for _ in range(3):
            win.back_tab()
        win.at("Shift+Tab to next month", "range-next-month")
        for _ in range(32):
            win.key(wc.VK_RETURN)
        ids = win.at("turning months keeps the button", "range-next-month", "2026 年 11 月")
        require(ids[day("2026-11-11")], "Turning months lost the day")
        win.key(wc.VK_TAB)
        win.at("the calendar is one Tab stop", day("2026-11-11"))
        for key in (wc.VK_UP, wc.VK_UP):
            win.key(key)
        ids = win.at("cursor before the pick", "range-day-2026-10-28")
        win.key(wc.VK_DOWN)
        win.key(wc.VK_LEFT)
        win.key(wc.VK_LEFT)
        # 2024-02-28 is still the start, so this completes the range.
        win.key(wc.VK_RETURN)
        win.at("Enter picks", day("2026-11-02"), ends=("2024-02-28", "2026-11-02"))
        win.key(wc.VK_SPACE)
        win.at("Space picks", day("2026-11-02"), ends=("2026-11-02", ""))
        win.unread("keys on the calendar do not read", EARLY)
        win.frame("keyboard-cursor")
        win.key(wc.VK_TAB)
        win.key(wc.VK_TAB)
        win.at("Apply from the keyboard", "range-apply")
        win.unread("focus on Apply does not read", EARLY)
        win.key(wc.VK_RETURN)
        win.closed("Enter on Apply", TRIGGER, SECOND, "2026-11-02 → 不限")
        win.open("open to leave")
        win.back_tab()
        win.closed("Shift+Tab leaves")
        win.open("open to leave forwards")
        for _ in range(6):
            win.key(wc.VK_TAB)
        win.at("last stop", "range-apply")
        win.key(wc.VK_TAB)
        ids = by_id(win.see("Tab leaves"))
        require(PANEL not in ids, "Calendar stayed open behind the focus")
        win.back_tab()
        win.open("open for Alt+Left")
        with win.hold(wc.VK_MENU, wc.VK_LMENU):
            win.key(wc.VK_LEFT)
        win.closed("Alt+Left closes", TRIGGER, SECOND)


def pages(args, env, receipt, db):
    """One calendar on every page with the time range bar, and none on Quota."""
    for locale, theme in (("zh", "dark"), ("en", "light")):
        profile = dict(PROFILE, locale=locale, theme=theme)
        if theme == "light":
            profile["filter"] = dict(timezone="America/New_York")
        with opened(args, env, receipt, profile) as win:
            zone = timezone.utc if theme == "dark" else timezone(timedelta(hours=-5))
            for page in PAGES:
                win.press_id("nav-" + page)
                sleep(.6)
                before = {k: box(n) for k, n in by_id(win.snapshot()).items() if not n["offscreen"]}
                win.press_id(TRIGGER)
                ids, focused = win.opened(f"{locale} {page}")
                require(focused == "range-since", f"{page}: focus on {focused}")
                # Winter dates only matter when this runs near midnight in New York.
                today = datetime.now(zone).date()
                if zone == timezone.utc or not 3 <= today.month <= 11:
                    note = "今天" if locale == "zh" else "today"
                    require(note in ids[day(today)]["name"], f"{page}: wrong today")
                missing = [k for k in before if k not in ids]
                require(not missing, f"{page}: opening hid {missing}")
                moved = [k for k in before if max(abs(a - b) for a, b in zip(before[k], box(ids[k]))) > 1.5]
                require(not moved, f"{page}: opening moved {moved}")
                win.frame(f"pages-{locale}-{page}")
                win.enter("2026-11-02")
                win.press_id("range-apply")
                ids = win.closed(f"{locale} {page} applied")
                expected = "2026-11-02 → " + ("不限" if locale == "zh" else "Any")
                require(ids[TRIGGER]["value"] == expected, f"{page}: trigger carries {ids[TRIGGER]['value']}")
                shown = [n["name"] for n in receipt["steps"][-1]["uia"] if expected in n["name"]]
                require(shown, f"{page}: applied range is not visible")
                win.press_id("all")
                sleep(.4)
            win.press_id("nav-quota")
            sleep(.4)
            require(TRIGGER not in by_id(win.snapshot()), "Quota shows the time range bar")


def inside(win, ids, key):
    """The focused control is fully visible within the calendar."""
    outer, inner = box(ids[PANEL]), box(ids[key])
    require(outer[1] - 1 <= inner[1] and inner[3] <= outer[3] + 1 and outer[0] <= inner[0] and inner[2] <= outer[2],
            f"{key} {inner} is clipped by {outer}")


def large(args, env, receipt, db):
    """Finish the same task in narrow, short and enlarged windows."""
    for locale, theme, size, scale in (("zh", "light", 14, 100), ("en", "dark", 20, 150), ("zh", "light", 20, 150)):
        for width, height in ((720, 800), (668, 480), (1280, 800)):
            profile = dict(PROFILE, locale=locale, theme=theme, text_size=size, ui_scale=scale)
            name = f"large-{locale}-{size}-{scale}-{width}x{height}"
            with opened(args, env, receipt, profile, width, height) as win:
                win.press_id(TRIGGER)
                ids, _ = win.opened(name)
                inside(win, ids, "range-since")
                win.frame(name)
                win.enter("2026-11-02")
                win.key(wc.VK_RETURN)
                for _ in range(4):
                    win.key(wc.VK_TAB)
                ids, focused = win.opened("calendar reached")
                require(focused == day("2026-11-02"), f"Focus on {focused}")
                inside(win, ids, focused)
                for target in ("2026-11-09", "2026-11-16", "2026-11-23", "2026-11-30"):
                    win.key(wc.VK_DOWN)
                    sleep(.1)
                    ids, focused = win.opened("down to " + target)
                    require(focused == day(target), f"Focus on {focused}")
                    inside(win, ids, focused)
                win.frame(name + "-last-week")
                win.key(wc.VK_RETURN)
                # The wheel reaches both ends without moving the page.
                bar = box(ids["all"])
                x, y = ids[PANEL]["x"], ids[PANEL]["y"]
                win.wheel_at(x, y, 10)
                ids, _ = win.opened("wheel up")
                inside(win, ids, "range-since")
                win.wheel_at(x, y, -10)
                ids, _ = win.opened("wheel down")
                inside(win, ids, "range-apply")
                require(box(ids["all"]) == bar, "The page scrolled behind the calendar")
                win.frame(name + "-end")
                win.key(wc.VK_TAB)
                win.key(wc.VK_TAB)
                ids, focused = win.opened("Apply reached")
                require(focused == "range-apply", f"Focus on {focused}")
                inside(win, ids, focused)
                win.key(wc.VK_RETURN)
                label = "2026-11-02 → 2026-11-30"
                ids = win.closed("applied")
                require(ids[TRIGGER]["value"] == label, f"Applied {ids[TRIGGER]['value']}")


def edges(args, env, receipt, db):
    """Custom at the edge of a scrolled page, or cut off by it, stays there from opening to closing."""
    # A new range replaces the report and its height, so Apply keeps the one in use.
    profile = dict(PROFILE, text_size=20, ui_scale=150, range_preset="custom",
                   filter=dict(timezone="UTC", since="2026-11-01", until=""))
    view = "reading-sheet"
    moves = receipt["moves"] = []
    with opened(args, env, receipt, profile, 720, 800) as win:
        # Records keeps its rows readable by scrolling the page, with the time range bar.
        win.press_id("nav-records")
        sleep(.6)

        def rest(gap):
            return rest_at(win, TRIGGER, view, gap, line=24 * 20 / 14 * 1.5)

        for gap in (0, 1, 2, 3, -6, -30, -52):
            for step in ("Esc", "outside", "Cancel", "Apply"):
                # The press also moves the focus here, from another control.
                win.press_id("nav-records")
                ids = rest(gap)
                start = box(ids[TRIGGER])[1]

                def unmoved(what, ids):
                    shift = box(ids[TRIGGER])[1] - start
                    if shift:
                        moves.append(dict(at=f"{gap} px from the top", step=what, shift=shift))
                    return start + shift

                win.press_at(*shown_part(ids, TRIGGER, view))
                ids, _ = win.opened(f"{gap} px: open for {step}")
                start = unmoved("press", ids)
                if step == "Esc":
                    win.key(wc.VK_ESCAPE)
                elif step == "outside":
                    # At this size the calendar covers Custom and leaves only a strip of the window.
                    win.press_at(box(ids[PANEL])[0] - 8, ids[PANEL]["y"])
                else:
                    for _ in range(5):
                        win.key(wc.VK_TAB)
                    if step == "Apply":
                        win.key(wc.VK_TAB)
                    win.key(wc.VK_RETURN)
                unmoved(step, win.closed(f"{gap} px: {step}"))

        # A window that changed while the calendar was open still shows the focus afterwards.
        win.press_id("nav-records")
        win.press_at(*shown_part(rest(-52), TRIGGER, view))
        win.opened("open before the resize")
        win.layout(668, 480)
        win.opened("resized while open")
        win.key(wc.VK_ESCAPE)
        require(whole(win.closed("closed after the resize"), TRIGGER, view), "Focus is out of view")
        # Tab brings a range that is cut off back into view.
        win.back_tab()
        rest(-30)
        win.key(wc.VK_TAB)
        require(whole(win.closed("Tab to Custom"), TRIGGER, view), "Tab left Custom cut off")
    require(not moves, f"The page moved {len(moves)} times, first {moves[:1]}")


def composition(args, env, receipt, db):
    """Enter and Esc belong to the input method until the composition ends."""
    receipt["simulated_composition"] = True
    with opened(args, env, receipt, PROFILE) as win:
        change_one_token(db, 1000)
        win.press_id(TRIGGER)
        win.key(wc.VK_F8)
        start = win.at("composing", "range-since", ends=("2026-11", ""))["range-month"]["name"]
        for key in (wc.VK_RETURN, wc.VK_ESCAPE):
            win.key(key)
            win.at(f"composing key {key}", "range-since", start, ("2026-11", ""), "留空表示不限")
        win.frame("composition")
        win.key(wc.VK_F9)
        win.at("committed", "range-since", start, ("2026-11-01", ""))
        win.key(wc.VK_RETURN)
        win.at("Enter after commit", "range-since", "2026 年 11 月")
        win.unread("composition does not read", EARLY)
        win.key(wc.VK_ESCAPE)
        win.closed("Esc after commit", TRIGGER, EARLY)


def contrast(args, env, receipt, db):
    """Two system colours still tell ends, the range between them, today and focus apart."""
    receipt["simulated_contrast"] = True
    env = dict(env, CALENDAR_TWO_COLOURS="1")
    today = datetime.now(timezone.utc).date()
    first = today.replace(day=8)
    for mode in ("dark", "light"):
        filters = dict(timezone="UTC", since=str(first), until=str(first + timedelta(days=4)))
        profile = dict(PROFILE, theme=mode, range_preset="all", filter=dict(timezone="UTC"))
        with opened(args, env, receipt, profile) as win:
            win.press_id(TRIGGER)
            win.enter(filters["since"])
            win.fill("range-until", filters["until"])
            win.key(wc.VK_RETURN)
            for _ in range(3):
                win.key(wc.VK_TAB)
            win.key(wc.VK_UP)
            win.key(wc.VK_DOWN)
            ids, focused = win.opened(f"{mode} range")
            require(focused == day(filters["until"]), f"Focus on {focused}")
            image = win.frame(f"contrast-{mode}").convert("L")
            left, top = win.client()[:2]
            background = 0 if mode == "dark" else 255

            def level(date, inset=8):
                x0, y0, x1, y1 = [round(v) for v in box(ids[day(date)])]
                area = image.crop((x0 - left + inset, y0 - top + inset, x1 - left - inset, y1 - top - inset))
                return area.histogram()[background] / (area.width * area.height)

            shares = [level(first + timedelta(days=n)) for n in range(5)]
            win.tell(f"{mode} background share", shares)
            require(shares[0] < .5 and shares[4] < .5 and min(shares[1:4]) > .5,
                    f"Ends and days between look alike: {shares}")


def themes(args, env, receipt, db):
    """A range across today in every palette."""
    today = datetime.now(timezone.utc).date()
    start, end = today.replace(day=10), today.replace(day=10) + timedelta(days=9)
    for name, palette in (("light", dict(theme="light")), ("dark", dict(theme="dark")),
                          ("oled", dict(theme="dark", oled_black=True))):
        profile = dict(PROFILE, **palette)
        with opened(args, env, receipt, profile) as win:
            win.press_id(TRIGGER)
            win.enter(str(start))
            win.fill("range-until", str(end))
            win.opened(name)
            win.frame("themes-" + name)


def reads(args, env, receipt, db):
    """Count overview reads, and let a slow earlier range finish after a newer one."""
    log = db.parent / "reads.txt"
    env = dict(env, CALENDAR_READS=str(log), CALENDAR_SLOW_DAY="2026-11-01")

    def count():
        return len(log.read_text("utf8").splitlines())

    with opened(args, env, receipt, PROFILE) as win:
        start = count()
        win.press_id(TRIGGER)
        win.enter("2026-11-01")
        win.key(wc.VK_RETURN)
        win.press_id(day("2026-11-02"))
        win.press_id(day("2026-11-02"))
        win.key(wc.VK_RETURN)
        win.key(wc.VK_SPACE)
        win.fill("range-since", "2026-11-31")
        win.press_id("range-apply")
        win.at("rejected", "range-since")
        win.key(wc.VK_ESCAPE)
        sleep(.5)
        require(count() == start, f"{count() - start} reads before Apply")
        win.open()
        win.enter("2026-11-02")
        win.press_id("range-apply")
        win.closed("applied", TRIGGER, SECOND)
        sleep(1)
        require(count() == start + 1, f"{count() - start} reads for one Apply")
        win.open()
        win.press_id("range-apply")
        win.closed("same range", TRIGGER, SECOND)
        sleep(.5)
        require(count() == start + 1, "Applying the same range read again")
        win.tell("reads for picks, Enter, rejection, one Apply", count() - start)

        win.open()
        win.fill("range-since", "")
        win.fill("range-until", "2026-11-01")
        win.press_id("range-apply")
        win.closed("slow range pending")
        require("3,014" not in {n["name"] for n in win.snapshot()}, "The slow range was not slow")
        win.open("open while the report loads")
        win.fill("range-since", "2026-11-02")
        win.fill("range-until", "")
        win.press_id("range-apply")
        win.closed("newer range", TRIGGER, SECOND, "2026-11-02 → 不限")
        sleep(7)  # longer than the delayed read
        win.closed("late result is dropped", TRIGGER, SECOND, "2026-11-02 → 不限")
        win.tell("log", log.read_text("utf8").splitlines())


CASES = dict(basic=basic, edges=edges, keyboard=keyboard, pages=pages, large=large, themes=themes, reads=reads,
             composition=composition, contrast=contrast)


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
