"""Reading preferences. Only isolated private-desktop windows and disposable #98 copies."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import sleep

from PIL import Image
import pywintypes
import win32api
import win32con as wc
import win32gui as gui
from winerror import ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION

from records_window import (capture_private_startup, check_disclosure, check_layout,
                            check_model_end, detail_field, stress)
from settings_window import SettingsWindow, clipped, read_preferences
from first_window import attribute
from reading_contrast import ENLARGED, samples
from status_window import pixels
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)


def outline_edges(win, image, node):
    """Sample the 2 px strokes at the center of the UIA target. A fractional height may add a row."""
    height = node["height"]
    x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"] - height / 2)))
    return [image.getpixel((x, y + dy))[:3] for dy in (1, round(height) - 1)]


def visible(nodes, key, viewport):
    ids = {node["id"]: node for node in nodes if node["id"]}
    view, item = ids[viewport], ids[key]
    require(item["left"] >= view["left"] and item["right"] <= view["right"]
            and abs(item["y"] - view["y"]) + item["height"] / 2 <= view["height"] / 2 + 1,
            f"{key} outside {viewport} at {item['x']},{item['y']}")


def rank_bounds(nodes):
    sheet = next(n for n in nodes if n["id"] == "reading-sheet")
    ranks = [n for n in nodes if n["role"] == "ControlType.Button"
             and n["name"].startswith("Model · ")]
    require(ranks and all(sheet["left"] <= n["left"] and n["right"] <= sheet["right"]
                          for n in ranks), "Rank extends outside the reading sheet")
    long_rank, = [n for n in ranks if "model-end" in n["name"]]
    return long_rank["id"]


def stacked_columns(win, text_size=18, ui_scale=150):
    """Check solid ink in the numeric line, parameterized by (text_size, ui_scale)."""
    shot = win.receipt["images"][-1]
    nodes = win.receipt["steps"][-1]["uia"]
    ids = {node["id"]: node for node in nodes if node["id"]}
    pane, = [n for n in nodes if n["role"] == "ControlType.Pane"]
    scale = win.dpi / 96
    ratio = (text_size / 14) * (ui_scale / 100)
    with Image.open(win.out / shot["file"]) as raw:
        image = raw.convert("L")
    edges = []
    for key in ("records-header", "event-row-0", "event-row-1"):
        node = ids[key]
        leading = 24 * ratio
        shift = leading / 2 if key == "records-header" else leading
        y = round(node["y"] - pane["y"] + image.height / 2 + shift * scale)
        start = round(node["left"] - pane["left"] + 80 * scale)
        end = round(node["right"] - pane["left"] - 8 * scale)
        boundary = end - round(104 * ratio * scale)
        dy = round(12 * scale)
        ink = [x for x in range(start, end)
               if min(image.getpixel((x, i)) for i in range(y - dy, y + dy)) < 170]
        pairs = [[x for x in ink if x < boundary], [x for x in ink if x >= boundary]]
        require(all(pairs), "Missing stacked units on " + key)
        edges.append([max(side) for side in pairs])
    shot["stacked_edges_px"] = edges
    for column in zip(*edges):
        require(max(column) - min(column) <= 5 * scale, "Right edges disagree: " + str(edges))


class ReadingWindow(SettingsWindow):
    def tab_to(self, key, viewport):
        for index in range(24):
            self.key(wc.VK_TAB)
            nodes = self.see(f"Tab to {key} #{index}")
            focused = [n for n in nodes if n["focused"]]
            if len(focused) == 1 and focused[0]["id"] == key:
                visible(nodes, key, viewport)
                return
        raise RuntimeError(f"Could not tab to {key}")

    def capture_overview(self, theme, backdrop, *, hovered=False, active=True):
        # The #99 material sampler assumes the default scale and offsets.
        # Record other sizes without labelling them material measurements.
        require(not active and not hovered, "Expected startup before private input")
        capture_private_startup(self, theme, "startup")

    def capture_zoom(self, name, width, nodes):
        self.check()
        size = self.size()
        require(size == self.pixels(width) and not self.interactive, "Wrong private sample")
        with pixels(self) as read:
            frame = Image.frombytes("RGB", size, read().tobytes(), "raw", "BGRX")
        path = self.out / f"{name}-light-{width}x800.png"
        require(not path.exists(), "Repeated zoom sample name")
        frame.save(path)
        readings = samples(frame, nodes, name)
        self.receipt["images"].append(dict(file=path.name, sha256=digest(path),
            client_px=size, foreground_clear=False, dwm_backdrop=attribute(self.hwnd, 38),
            local_samples=readings, step_count=len(self.receipt["steps"])))

    def shot(self, name, width, theme, *required):
        nodes = self.see(name, *required)
        if name in ENLARGED and theme == "light":
            self.capture_zoom(name, width, nodes)
        else:
            self.capture(width, theme, name)
        image = self.receipt["images"][-1]
        ids = {n["id"]: n for n in nodes if n["id"]}
        require(len(ids) == sum(bool(n["id"]) for n in nodes), "Duplicate automation ID")
        for node in nodes:
            if node["offscreen"] or clipped(node, ids) or node["id"].startswith("caption-") or node["role"] not in (
                    "ControlType.Button", "ControlType.TabItem", "ControlType.Edit",
                    "ControlType.RadioButton", "ControlType.Slider", "ControlType.CheckBox",
                    "ControlType.ListItem"):
                continue
            require(node["name"] and min(node["width"], node["height"]) * 96 / self.dpi >= 44,
                    f"Small or unnamed control {node['id']}: {node['width']} × {node['height']}")
        image["focus"] = [n["id"] or n["name"] for n in nodes if n["focused"]]
        if "page" in ids:
            image["title_height_px"] = ids["page"]["height"]
        if "records-table" in ids:
            table, header = ids["records-table"], ids["records-header"]
            top = header["y"] + header["height"] / 2
            bottom = min(table["y"] + table["height"] / 2,
                         gui.ClientToScreen(self.hwnd, self.size())[1])
            rows = [n for key, n in ids.items() if key.startswith("event-row-")]
            image["complete_rows"] = sum(n["y"] - n["height"] / 2 >= top
                                         and n["y"] + n["height"] / 2 <= bottom for n in rows)
        return ids

    def rank(self, name):
        rank = rank_bounds(self.receipt["steps"][-1]["uia"])
        self.tab_to(rank, "record-breakdown")
        ids = self.shot(name, 720, "light")
        visible(ids.values(), rank, "reading-sheet")
        amount = rank + "-amount"
        visible(ids.values(), amount, rank)
        expected = "8" if name == "big-rank-tokens" else "<$0.00000001 · Priced 1/1"
        require(ids[amount]["name"] == ids[rank]["value"] == expected,
                "Rank value or automation text differs from the original measurement")

    def locate(self, key):
        # Data & Sync lists every source and host on one page.
        for _ in range(80):
            nodes = self.snapshot()
            ids = {n["id"]: n for n in nodes if n["id"]}
            node = ids[key]
            viewport = ids.get("settings-list")
            if not viewport or key == "settings-back" or node["role"] == "ControlType.TabItem":
                return node, nodes
            offset = node["y"] - viewport["y"]
            if abs(offset) + node["height"] / 2 <= viewport["height"] / 2 + 1:
                return node, nodes
            notches = 1 + min(7, int(abs(offset) / viewport["height"]) * 3)
            self.scroll(-notches if offset > 0 else notches, x=.58, y=.67)
            sleep(.1)
        raise RuntimeError("Could not scroll to " + key)

    def choose_id(self, key):
        """Click by ID. Forms on one page may repeat a name such as Reload."""
        node, _ = self.locate(key)
        self.check()
        x, y = gui.ScreenToClient(self.hwnd, (round(node["x"]), round(node["y"])))
        width, height = self.size()
        require(self.owned() and node["enabled"] and not node["offscreen"]
                and 0 <= x < width and 0 <= y < height, "Inactive or clipped control " + key)
        for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON), (wc.WM_LBUTTONUP, 0)]:
            gui.PostMessage(self.hwnd, msg, state, win32api.MAKELONG(x, y))
        sleep(.26)

    def find(self, query, key, name):
        self.ctrl("F")
        self.focus("search box", "edit-value")
        self.enter(query)
        self.see("find " + query, name, "Search results")
        self.key(wc.VK_RETURN)
        self.focus("reveal " + key, key, contains=[name])


@contextmanager
def opened(args, env, receipt, theme):
    with launch(args.exe, env) as pid:
        win = ReadingWindow(pid, env, args.out, receipt)
        win.query = win.query.replace("::ListItem) {", """::ListItem -or
            $c.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton) {""")
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("initial overview", "3,028")
            win.private_input(args.desktop, theme, "auto")
            yield win
            win.close()


def matrix(args, env, receipt, file):
    for language, theme in [("en", "light"), ("zh", "dark"), ("en", "dark"), ("zh", "light")]:
        en = language == "en"
        save(file, dict(locale=language, theme=theme, filter={"timezone": "America/New_York"}))
        with opened(args, env, receipt, theme) as win:
            win.key(wc.VK_TAB)
            win.focus("Tab to records", "nav-records", "3,028")
            win.key(wc.VK_RETURN)
            win.see("records", contains=["Expand record" if en else "展开记录"])
            for width in (1280, 1600, 720):
                check_layout(win, language, theme, width)
            win.invoke("records-next")
            win.focus("paging focus", "event-row-0", "Previous page" if en else "上一页")
            win.click("Previous page" if en else "上一页")
            win.focus("back to first", "event-row-0")
            win.key(wc.VK_RETURN)
            win.see("original values", contains=["Collapse record" if en else "收起记录"])
            win.shot(language + "-detail", 720, theme)
            check_disclosure(win, receipt["steps"][-1]["uia"], language)
            win.key(wc.VK_ESCAPE)
            win.focus("disclosure returned", "event-row-0")
            win.ctrl(",")
            win.focus("shortcut to settings", "settings-back")
            for width in (720, 1280, 1600):
                win.layout(width)
                win.shot(language + "-settings", width, theme)
            win.key(wc.VK_ESCAPE)
            win.focus("records restored", "event-row-0")


def saved_document(file):
    try:
        return read_preferences(file)
    except pywintypes.error as error:
        if error.winerror not in (ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION):
            raise
        # Only the caller's existing deadline may allow time for an atomic replacement.
        return {}


def changed(file, receipt, **fields):
    expected = receipt["reading"][-1] | fields
    keys = expected.keys()

    def persisted():
        actual = saved_document(file)
        return all(actual.get(key) == expected[key] for key in keys)

    until("Reading values changed together or were not saved: " + str(fields), persisted)
    receipt["reading"].append(expected)


def geometry(win, nodes, scale):
    dpi = win.dpi / 96
    # The physical button and caption are measured by UIA, checked against
    # logical design units and exercised by client-relative pointer messages.
    for key in ("settings", "refresh", "filters", "export", "today", "all"):
        node = nodes[key]
        # GPUI 0.3 taffy pre-rounds the length and snaps the two edges
        # independently. Keep the actual 44 logical px minimum unconditional.
        target = max(44, 44 * scale) * dpi
        measured = node["height"]
        win.receipt.setdefault("geometry", []).append([key, target, measured])
        require(measured >= 44 * dpi and abs(measured - target) <= 1.5,
                f"{key} measures {measured} physical px for target {target}")
    win.resize_edges()
    for x, y, code in [(300, 16, wc.HTCAPTION), (605, 16, wc.HTMINBUTTON),
                       (651, 16, wc.HTMAXBUTTON), (697, 16, wc.HTCLOSE)]:
        win.hit(x, y, code)


def journey(args, env, receipt, file):
    values = dict(locale="en", theme="light", filter={"timezone": "America/New_York"},
                  font_family="Unavailable Fixture", text_size=14, ui_scale=100, density="standard")
    receipt["reading"] = [values]
    save(file, values)
    with opened(args, env, receipt, "light") as win:
        win.click("Usage records")
        win.see("default records", contains=["Expand record"])
        default_ids = win.shot("default-records", 1280, "light")
        default_img = win.receipt["images"][-1]
        require(default_img.get("complete_rows", 0) >= 6,
                f"Expected >= 6 complete rows at 1280x800, got {default_img.get('complete_rows')}")
        win.ctrl(",")
        win.see("appearance category", "Appearance & Typography", timeout=3)
        win.click("Appearance & Typography")
        win.shot("reading", 1280, "light", "Font family", "Number font",
                 "Text size · 14 px", "App scale · 100%", "Density · Standard")
        win.see("missing face is temporary", contains=["Font unavailable", "Segoe UI"])
        win.find("18 px", "text-size", "Text size")
        for step_size in (15, 16, 17, 18):
            win.choose_id("text-size-stepper-inc")
            until(f"Text size did not step to {step_size}",
                  lambda s=step_size: saved_document(file).get("text_size") == s)
        changed(file, receipt, text_size=18)
        win.shot("larger", 1280, "light")
        win.find("宽松", "density", "Density")
        win.choose_id("density-2")
        changed(file, receipt, density="relaxed")
        win.shot("roomy", 1280, "light")
        win.find("150%", "ui-scale", "App scale")
        win.choose_id("ui-scale-8")
        changed(file, receipt, ui_scale=150)
        win.shot("zoom", 1280, "light")

    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        nodes = win.shot("restart", 720, "light")
        geometry(win, nodes, 1.5)
        win.click("Usage records")
        win.see("large type records", contains=["Expand record"])
        nodes = win.shot("big-records", 720, "light")
        visible(nodes.values(), "custom", "reading-sheet")
        win.tab_to("custom", "reading-sheet")
        win.shot("big-custom", 720, "light")
        win.tab_to("trend-tab", "reading-sheet")
        win.key(wc.VK_RETURN)
        win.see("metric buttons", "Estimated cost")
        win.tab_to("metric-5", "reading-sheet")
        win.shot("big-trend", 720, "light")
        win.rank("big-rank-tokens")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("metric-5", "reading-sheet")
        win.key(wc.VK_RETURN)
        win.see("show cost", contains=["Estimated cost · By model"])
        win.shot("big-cost", 720, "light")
        # 趋势区由 Tab 自动滚动到下一焦点；PageDown 只绑定在事件表和详情上。
        win.tab_to("record-period-0", "record-breakdown")
        win.key(wc.VK_TAB)
        before = win.shot("big-period-head", 720, "light")
        win.key(wc.VK_TAB)
        after = win.shot("big-period-tail", 720, "light")
        require(before["record-period-1"]["focused"] and after["record-rank-0"]["focused"],
                "Expected November then the first rank")
        visible(after.values(), "record-rank-0", "record-breakdown")
        head, tail = before["record-period-1"], after["record-period-1"]
        view = after["record-breakdown"]
        require(head["y"] > tail["y"] and "Unpriced · Priced 0/84" in tail["value"],
                "Missing November pricing coverage after scrolling")
        # 放大后时段可高于视口，两帧须连起来覆盖首尾。
        top, bottom = view["y"] - view["height"] / 2, view["y"] + view["height"] / 2
        require(top <= head["y"] - head["height"] / 2 < bottom
                and top < tail["y"] + tail["height"] / 2 <= bottom
                and head["y"] - tail["y"] <= view["height"], "Clipped cost period")
        win.rank("big-rank-cost")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("events-tab", "reading-sheet")
        win.key(wc.VK_RETURN)
        win.see("reopened events", "Next page")
        win.tab_to("records-next", "reading-sheet")
        win.key(wc.VK_RETURN)
        win.see("new cursor", "2 / 5")
        nodes = win.focus("large paging", "event-row-0", "Previous page")
        visible(nodes, "event-row-0", "reading-sheet")
        win.shot("big-next", 720, "light")
        visible(nodes, "records-prev", "reading-sheet")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("records-prev", "reading-sheet")
        win.invoke("records-prev")
        win.see("original cursor", "1 / 5")
        nodes = win.focus("large previous", "event-row-0")
        visible(nodes, "event-row-0", "reading-sheet")
        win.shot("big-rows", 720, "light")
        reading = receipt["reading"][-1]
        stacked_columns(win, reading["text_size"], reading["ui_scale"])
        win.key(wc.VK_RETURN)
        win.see("large disclosure", contains=["Collapse record 1 ·"])
        win.shot("big-details", 720, "light")
        opened_detail = receipt["steps"][-1]["uia"]
        check_disclosure(win, opened_detail, "en")
        win.key(wc.VK_NEXT)
        win.shot("big-details-scrolled", 720, "light")
        scrolled = receipt["steps"][-1]["uia"]
        require(detail_field(scrolled, "model-end")["y"] < detail_field(opened_detail, "model-end")["y"],
                "PageDown did not move the model into view")
        # 先保留原始 PageDown 对比帧，再横滚；Esc 收起时一并丢弃详情的滚动位置。
        for _ in range(16):
            win.press(wc.VK_RIGHT)
            sleep(.08)
        win.shot("big-details-model-end", 720, "light")
        reading = receipt["reading"][-1]
        check_model_end(win, scrolled, receipt["steps"][-1]["uia"],
                        body=reading["text_size"] * reading["ui_scale"] / 100)
        win.key(wc.VK_ESCAPE)
        win.focus("large disclosure closed", "event-row-0")
        for index in range(1, 5):
            win.tab_to(f"event-row-{index}", "reading-sheet")
        ids = win.shot("big-row-focus", 720, "light")
        # The first row is above the table. Its ExpandCollapse action must still target record 1.
        row, table = ids["event-row-0"], ids["records-table"]
        require(row["y"] + row["height"] / 2 <= table["y"] - table["height"] / 2,
                "Expected the first row to be clipped")
        win.invoke("event-row-0", expanded=True)
        event = "Event ID · codex:boundary:3"
        nodes = win.focus("expand clipped record", "event-row-0", event)
        visible(nodes, "event-row-0", "records-table")
        visible(nodes, "event-row-0", "reading-sheet")
        win.invoke("event-row-0", expanded=False)
        closed = win.see("collapse record", contains=["Expand record 1 ·"], absent=[event])
        require([n["id"] for n in closed if n["focused"]] == ["event-row-0"], "Lost record focus")
        # A simulated click at the clipped tab's center would hit Export.
        ids = {n["id"]: n for n in closed if n["id"]}
        tab, sheet, export = (ids[key] for key in ("trend-tab", "reading-sheet", "export"))
        require(tab["y"] + tab["height"] / 2 <= sheet["y"] - sheet["height"] / 2
                and export["left"] < tab["x"] < export["right"]
                and abs(tab["y"] - export["y"]) < export["height"] / 2,
                "Need a clipped trend tab over Export")
        win.invoke("trend-tab")
        nodes = win.focus("direct tab selection", "trend-tab", "Estimated cost")
        visible(nodes, "trend-tab", "reading-sheet")
        require([n["id"] for n in nodes if n["selected"] and n["id"].endswith("-tab")] == ["trend-tab"]
                and not any(n["id"].startswith("csv-") or n["id"] == "records-table" for n in nodes),
                "Selection reached another control")
        win.invoke("events-tab")
        win.focus("return to events", "events-tab", "Next page")
        win.click("Settings")
        win.focus("settings at 150%", "settings-back")
        win.click("Appearance & Typography")
        win.shot("big-reading", 720, "light")
        win.see("missing face after restart", contains=["Font unavailable", "Segoe UI"])
        win.click("Search settings")
        win.enter("Reading")
        win.see("reading search", "Font family", "Density")
        win.tab_to("density", "settings-list")
        win.shot("big-result-focus", 720, "light")
        win.key(wc.VK_ESCAPE)
        win.click("Appearance & Typography")
        win.choose_id("font-family")
        win.focus("picker opens on its search box", "font-filter")
        win.tab_to("font-option-0", "font-list")
        win.key(wc.VK_DOWN)
        win.key(wc.VK_DOWN)
        win.shot("big-font-focus", 720, "light")
        win.key(wc.VK_HOME)
        win.key(wc.VK_END)
        win.ctrl("F")
        win.enter("compact")
        win.shot("big-search", 720, "light", "Search results", "Density")
        win.key(wc.VK_RETURN)
        win.focus("jump in narrow settings", "density")
        win.key(wc.VK_TAB)
        nodes = win.focus("keyboard to compact", "density-0")
        visible(nodes, "density-0", "settings-list")
        win.key(wc.VK_SPACE)
        changed(file, receipt, density="compact")
        win.shot("big-change", 720, "light")
        win.choose_id("text-size-stepper-inc")
        until("Text size did not step to 19", lambda: saved_document(file).get("text_size") == 19)
        win.choose_id("text-size-stepper-inc")
        changed(file, receipt, text_size=20)
        win.shot("max-20px-150", 720, "light")
        win.choose_id("typography-reset")
        changed(file, receipt, text_size=14, ui_scale=100, density="standard", font_family="Segoe UI")
        win.shot("reset", 720, "light")
        win.key(wc.VK_ESCAPE)
        win.key(wc.VK_ESCAPE)
        win.key(wc.VK_ESCAPE)
        win.focus("return to current report", "settings", "Usage records")
        win.shot("restored", 720, "light")

    with opened(args, env, receipt, "light") as win:
        win.invoke("settings")
        win.find("Arial", "font-family", "Font family")
        win.key(wc.VK_RETURN)
        win.focus("open the picker from the keyboard", "font-filter")
        win.enter("Arial")
        win.see("listed local font", "Arial")
        win.click("Arial")
        changed(file, receipt, font_family="Arial")
        win.shot("local-font", 1280, "light", "Arial")
        win.find("12 px", "text-size", "Text size")
        for step_size in (13, 12):
            win.choose_id("text-size-stepper-dec")
            until(f"Text size did not step to {step_size}",
                  lambda s=step_size: saved_document(file).get("text_size") == s)
        changed(file, receipt, text_size=12)
        win.find("compact", "density", "Density")
        win.choose_id("density-0")
        changed(file, receipt, density="compact")
        win.find("80%", "ui-scale", "App scale")
        win.choose_id("ui-scale-0")
        changed(file, receipt, ui_scale=80)
        win.shot("small", 1280, "light")

    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        nodes = win.shot("small-restart", 720, "light")
        geometry(win, nodes, .8)
        win.click("Usage records")
        win.see("small type records", contains=["Expand record"])
        win.shot("small-records", 720, "light")
        win.invoke("settings")
        win.click("Appearance & Typography")
        win.shot("small-reading", 720, "light")
        win.choose_id("typography-reset")
        changed(file, receipt, text_size=14, ui_scale=100, density="standard", font_family="Segoe UI")


def recovery(args, env, receipt, file):
    save(file, dict(locale="en", theme="light", font_family="Wingdings"))
    original = file.read_bytes()
    with opened(args, env, receipt, "light") as win:
        win.ctrl(",")
        win.click("Appearance & Typography")
        win.see("symbol font fallback", contains=["Font unavailable", "Segoe UI"])
        win.shot("symbol", 1280, "light", "Font family · Wingdings")
        require(original == file.read_bytes(), "A substitute font rewrote preferences")
    for field, value in [("text_size", 21), ("ui_scale", "100"), ("density", True),
                         ("font_family", 42)]:
        save(file, {field: value, "locale": "en"})
        damaged = file.read_bytes()
        with opened(args, env, receipt, "dark") as win:
            win.click("设置")
            win.click("外观与排版")
            win.choose_id("typography-reset")
            win.shot(field + "-protected", 1280, "dark", "重新读取")
            require(file.read_bytes() == damaged, "Automatic normalization overwrote a broken file")
            save(file, dict(locale="en", theme="light", text_size=20, ui_scale=100))
            win.click("重新读取")
            win.see("read valid replacement", "Appearance & Typography", "Text size · 20 px", absent=["重新读取"])
            win.choose_id("typography-reset")
            until("Could not save after repair", lambda: saved_document(file).get("text_size") == 14)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", choices=("matrix", "journey", "recovery"), required=True)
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
            stress(db)
            receipt["stressed_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                run = {"matrix": matrix, "journey": journey, "recovery": recovery}[args.case]
                run(args, env, receipt, db.parent / "desktop.json")
            finally:
                gui.DestroyWindow(anchor)
        images = receipt["images"]
        require(images and len({img["file"] for img in images}) == len(images)
                and all(img["sha256"] == digest(args.out / img["file"]) for img in images),
                "Missing or overwritten screenshot")
        receipt["passed"] = True
    except Exception as error:
        message = error.strerror if isinstance(error, OSError) and error.strerror else str(error)
        receipt["error"] = f"{type(error).__name__}: {message}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
