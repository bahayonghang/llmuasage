"""#104 Release correctness only. Private desktop, synthetic SQLite copies."""
import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

from PIL import Image, ImageChops
import win32api
import win32con as wc
import win32gui as gui

from calibrate_frames import overview_ready, trend_ready
from reading_window import ReadingWindow, visible
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
from status_window import pixels
from uia_properties import texts
from workload import check_folders, isolate


@contextmanager
def opened(args, env, receipt, theme="dark"):
    with launch(args.exe, env) as pid:
        win = ReadingWindow(pid, env, args.out, receipt)
        # The granularity controls are radio buttons. Read which one is selected.
        win.query = win.query.replace("::ListItem) {", """::ListItem -or
            $c.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton) {""")
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.private_input(args.desktop, theme, "auto")
            yield win
            win.close()


GRANULARITIES = tuple("granularity-" + key for key in ("auto", "hour", "day", "week", "month"))


def granularities(nodes):
    return {n["id"]: n for n in nodes if n["id"] in GRANULARITIES}


def choose(win, name):
    win.click(name, reveal(win, name))


def reveal(win, name):
    """Scroll until the named control can be clicked, up or down. A ranking ends at the page's edge."""
    for _ in range(40):
        nodes = win.snapshot()
        page, = [n for n in nodes if n["id"] == "overview-viewport"]
        item = next((n for n in nodes if n["name"] == name), None)
        require(item, f"Missing {name}")
        offset = item["y"] - page["y"]
        if abs(offset) + min(item["height"] / 2, 20) < page["height"] / 2:
            return nodes
        win.scroll(-1 if offset > 0 else 1)
        sleep(.1)
    raise RuntimeError(f"Cannot bring {name} into view")


def centre(win, key):
    """Scroll until the middle of a control is inside the page, even one taller than the page."""
    for _ in range(40):
        nodes = win.snapshot()
        ids = {n["id"]: n for n in nodes if n["id"]}
        offset = ids[key]["y"] - ids["overview-viewport"]["y"]
        if abs(offset) < .4 * ids["overview-viewport"]["height"]:
            return nodes
        win.scroll(-1 if offset > 0 else 1)
        sleep(.1)
    raise RuntimeError(f"Could not scroll to {key}")


def check_choice(nodes, selected, unavailable=()):
    choices = granularities(nodes)
    require([key for key, n in choices.items() if n["selected"]] == ["granularity-" + selected],
            "Wrong selected granularity")
    require([key for key, n in choices.items() if not n["enabled"]]
            == ["granularity-" + key for key in unavailable], "Wrong unavailable granularities")


def explained(win, key, name, reason):
    """A screen reader gets the reason from the blocked choice itself."""
    found = texts(win.hwnd, key)
    win.receipt.setdefault("reasons", []).append(dict(control=key, **found))
    require((found["name"], found["description"]) == (name, reason), f"{key} reads {found}")


BASES = ("basis-composition", "basis-input-output")


def check_basis(nodes, selected):
    require([n["id"] for n in nodes if n["id"] in BASES and n["selected"]] == [selected],
            "Wrong selected bar height")


def labels(nodes):
    return [node["name"] for node in nodes if not node["offscreen"]]


def verify(nodes, expected, db, narrow):
    names = labels(nodes)
    ids = [n["id"] for n in nodes if n["id"]]
    require(len(ids) == len(set(ids)), "Duplicate UIA controls")
    require(names.count("Token 总量") == 1 and names.count("全部来源") == 1,
            "Missing or ambiguous summary")
    require(overview_ready(names, expected["all"], expected["channels"]),
            "Totals or coverage disagree with #98")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        # The edge fixture covers two UTC dates.
        require(trend_ready(names, conn, current=True, narrow=narrow), "Trend or ranks disagree with SQLite")


def check_targets(win, nodes, scale=100, ranks=9):
    sheet, = [node for node in nodes if node["id"] == "reading-sheet"]
    targets = [node for node in nodes if node["id"].startswith("overview-")
               and node["role"] == "ControlType.Button"]
    require(len(targets) == 1 + ranks, "Expected the plot and every named rank")
    for node in targets:
        minimum = 44 * max(1, scale / 100) * win.dpi / 96
        require(min(node["height"], node["width"]) + 1 >= minimum, "Small trend or rank")
        require(sheet["left"] <= node["left"] and node["right"] <= sheet["right"],
                "Trend or rank exceeds width")
    choices = [n for n in nodes if n["id"] in GRANULARITIES + BASES]
    require([n["id"] for n in choices] == [*GRANULARITIES, *BASES],
            "Expected five granularities and two bar heights")
    for node in choices:
        require(min(node["height"], node["width"]) + 1 >= 44 * win.dpi / 96, "Small trend choice")
        require(sheet["left"] <= node["left"] and node["right"] <= sheet["right"],
                "Trend choice exceeds width")


def span(node):
    return node["y"] - node["height"] / 2, node["y"] + node["height"] / 2


def check_flow(win, nodes, stacked):
    """The chart spans the page above the rankings, and no text covers another."""
    ids = {n["id"]: n for n in nodes if n["id"]}
    page, plot = ids["overview-viewport"], ids["overview-trend"]
    require(abs(plot["left"] - page["left"]) <= 2 and abs(plot["right"] - page["right"]) <= 2,
            "The chart does not span the page")
    source, model = ids["overview-source-0"], ids["overview-model-0"]
    require(span(source)[0] >= span(plot)[1], "The rankings do not follow the chart")
    require(model["y"] > source["y"] if stacked else
            abs(model["y"] - source["y"]) <= 2 and model["left"] >= source["right"], "Wrong ranking columns")
    # UIA reports unclipped bounds, so text scrolled out of the page would meet the title bar.
    texts = [n for n in nodes if n["role"] == "ControlType.Text" and n["name"] and not n["offscreen"]
             and n["left"] >= page["left"] and span(n)[0] >= span(page)[0] and span(n)[1] <= span(page)[1]]
    for one in texts:
        require(one["right"] <= page["right"] + 1, f"{one['name']} runs out of the page")
    for index, one in enumerate(texts):
        for two in texts[index + 1:]:
            wide = min(one["right"], two["right"]) - max(one["left"], two["left"])
            high = min(span(one)[1], span(two)[1]) - max(span(one)[0], span(two)[0])
            require(wide <= 2 or high <= 2, f"{one['name']} covers {two['name']}")


def check_first_screen(win, nodes, theme, frame=True):
    """Without scrolling, everything from the total to the reading is on screen.

    Measures the plot in the last capture and returns its height in logical pixels.
    Without `frame` the edge of the chart below its last line may be out of view."""
    ids = {n["id"]: n for n in nodes if n["id"]}
    page = span(ids["overview-viewport"])
    total, = [n for n in nodes if n["name"] in ("Token 总量", "Total tokens") and n["role"] == "ControlType.Text"]
    require(span(total)[0] >= page[0] - 1, "The page is scrolled")
    for key in ("trend-granularity", "trend-basis", "overview-reading", *(["overview-trend"] if frame else [])):
        require(span(ids[key])[1] <= page[1] + 1, f"{key} ends {span(ids[key])[1] - page[1]} px below the page")
    height = plot_height(win, nodes, theme)
    require(179 <= height <= 361, f"The plot is {height} high")
    return height


def check_trend(nodes):
    # UIA exposes unclipped bounds. Both the outer sheet and the scrolling
    # area below the date controls must contain the focus ring and the values.
    for viewport in ("reading-sheet", "overview-viewport"):
        visible(nodes, "overview-reading", viewport)
        visible(nodes, "overview-trend", viewport)


def home_trend(win, step, expected, width, theme):
    win.key(wc.VK_HOME)
    first = win.focus(step, "overview-trend", expected)
    # Don't let another key or a screenshot trigger a repaint before sampling.
    sleep(1.3)
    settled = win.focus(step + " at rest", "overview-trend", expected)
    win.capture(width, theme, "trend-home")
    check_trend(first)
    check_trend(settled)
    return next(n["y"] for n in settled if n["id"] == "overview-trend")


def matrix(args, work, receipt):
    env, db = fixture(args.db, work)
    expected = json.loads((args.db.parents[1] / "manifest.json").read_bytes())["expected"]["edge"]
    for lang, theme in (("zh", "dark"), ("en", "light")):
        zh = lang == "zh"
        save(db.parent / "desktop.json", dict(theme=theme, locale=lang, filter={"timezone": "UTC"}))
        with opened(args, env, receipt, theme) as win:
            title = "Token 趋势" if zh else "Token trend"
            rank = ("筛选来源" if zh else "Filter source") + " · codex"
            clear = ("清除来源" if zh else "Clear source") + " · codex"
            for width in (1280, 720):
                win.layout(width)
                nodes = win.see(f"{lang} overview {width}", title, "3,028", "3 / 96",
                                "2,945", "34", rank, contains=["$0.375", "UTC"])
                if zh:
                    verify(nodes, expected, db, width == 720)
                # Eight decimals stay in the accessible name behind two on screen.
                require(any(n["id"] == "" and n["name"].startswith("$0.375 · ") for n in nodes),
                        "The exact cost is out of reach")
                win.capture(width, theme, "overview")
                check_targets(win, nodes)
                check_flow(win, nodes, stacked=width == 720)
                if width == 1280:
                    check_first_screen(win, nodes, theme)
            win.click(title, reveal(win, title))
            home_y = home_trend(win, "keyboard trend", title, 720, theme)
            # The wheel must move the chart between these two requests.
            win.scroll(30)
            until("Wheel did not move the focused trend", lambda: any(
                n["id"] == "overview-trend" and n["focused"] and n["y"] > home_y
                for n in win.snapshot()))
            win.focus("scroll away from trend", "overview-trend", title)
            win.key(wc.VK_END)
            final = win.see("read final interval", title, contains=["+00:00"])
            check_trend(final)
            win.capture(720, theme, "trend")
            win.key(wc.VK_TAB)
            win.focus("rank focus", "overview-source-0", rank)
            win.capture(720, theme, "rank")
            win.key(wc.VK_RETURN)
            win.see("apply source by keyboard", clear, absent=[rank])
            win.key(wc.VK_SPACE)
            win.see("clear source by keyboard", rank, "3,028", absent=[clear])
            win.scroll(30)
            win.layout(1280)
            win.ctrl("R")
            win.see("manual refresh", title, "3,028", "3 / 96", rank)


def granularity(args, work, receipt):
    env, db = fixture(args.db, work)
    with closing(sqlite3.connect(db)) as conn, conn:
        # Ninety UTC dates from Monday, August 3, with one model on three of them.
        conn.execute("""UPDATE usage_event SET event_at=date('2026-08-03', (rowid % 90) || ' days') || 'T12:00:00Z',
                     hour_start=date('2026-08-03', (rowid % 90) || ' days') || 'T12:00:00Z'""")
        conn.execute("UPDATE usage_event SET model='burst' WHERE event_at BETWEEN '2026-09-01' AND '2026-09-04'")
        first, last = conn.execute("SELECT min(event_at), max(event_at) FROM usage_event").fetchone()
        require((first[:10], last[:10]) == ("2026-08-03", "2026-10-31"), "Unexpected range")
    prefs = db.parent / "desktop.json"
    save(prefs, dict(locale="zh", filter={"timezone": "UTC"}))
    saved = prefs.read_bytes()
    limit = "小时：最多 7 天"
    with opened(args, env, receipt) as win:
        nodes = win.see("all time is daily", "3,028", "Token 趋势", "按日显示 · " + limit)
        check_choice(nodes, "auto", ["hour"])
        check_targets(win, nodes)
        win.capture(1280, "dark", "daily")
        win.click("Token 趋势", reveal(win, "Token 趋势"))
        daily = home_trend(win, "first day", "2026-08-03 00:00 +00:00", 1280, "dark")
        require(daily, "Missing trend")
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("granularity-week", "overview-viewport")
        # Blocked choices keep their place in the tab order and do nothing.
        with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
            win.tab_to("granularity-hour", "overview-viewport")
        win.key(wc.VK_RETURN)
        check_choice(win.focus("hour stays blocked", "granularity-hour", "按日显示 · " + limit), "auto", ["hour"])
        explained(win, "granularity-hour", "小时", "最多 7 天")
        explained(win, "granularity-week", "周", "")
        win.tab_to("granularity-week", "overview-viewport")
        win.key(wc.VK_RETURN)
        weekly = win.focus("weekly keeps focus and totals", "granularity-week",
                           "3,028", "3 / 96", "按周显示 · " + limit, "1 / 13")
        check_choice(weekly, "week", ["hour"])
        win.capture(1280, "dark", "weekly")
        win.click("Token 趋势", reveal(win, "Token 趋势"))
        win.key(wc.VK_END)
        win.focus("last week", "overview-trend", "13 / 13")
        win.key(wc.VK_LEFT)
        win.focus("previous week", "overview-trend", "12 / 13")
        win.key(wc.VK_HOME)
        win.focus("first week", "overview-trend", "1 / 13", "2026-08-10 00:00 +00:00")
        choose(win, "月")
        check_choice(win.see("pointer selects months", "3,028", "按月显示 · " + limit, "1 / 3"), "month", ["hour"])
        # An empty range is not an error and keeps the selection for the next one.
        empty = "没有符合筛选条件的记录。"
        win.click("今天")
        win.see("empty range", empty, absent=["3,028", "重试趋势和排行", "重新读取总览"])
        sleep(1)
        win.see("empty range does not retry", empty, absent=["重试趋势和排行", "重新读取总览"],
                timeout=2)
        win.click("全部")
        check_choice(win.see("selection returns with the range", "3,028", "按月显示 · " + limit), "month", ["hour"])
        require(json.loads(prefs.read_bytes()).keys() >= json.loads(saved).keys()
                and b"granularity" not in prefs.read_bytes(), "Granularity was saved")
        # Three days cannot be read by the month.
        win.click("筛选模型 · burst", reveal(win, "筛选模型 · burst"))
        fallback = "“月”不可用（至少需要 8 天），已切回自动 · 按日显示 · 周、月：至少需要 8 天"
        check_choice(win.see("fallback explains itself", "清除模型 · burst", fallback), "auto", ["week", "month"])
        for key, name in (("week", "周"), ("month", "月")):
            explained(win, "granularity-" + key, name, "至少需要 8 天")
        win.capture(1280, "dark", "fallback")
        win.click("清除模型 · burst", reveal(win, "清除模型 · burst"))
        win.see("explanation ends with the range", "3,028", "按日显示 · " + limit)
        # The overview summary is not read again. A newer commit surfaces as a change.
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("""UPDATE usage_event SET input_tokens=input_tokens+1,
                         total_tokens=total_tokens+1 WHERE event_key='codex:exact'""")
        choose(win, "周")
        nodes = win.see("old summary is kept", "3,028", "重新读取总览", absent=["3,029", "Token 趋势"])
        check_choice(nodes, "week", ["hour"])
        win.click("重新读取总览")
        check_choice(win.see("reload applies the selection", "3,029", "按周显示 · " + limit), "week", ["hour"])
        win.ctrl("R")
        check_choice(win.see("refresh keeps the selection", "3,029", "按周显示 · " + limit), "week", ["hour"])
    with opened(args, env, receipt) as win:
        check_choice(win.see("a new run is automatic", "3,029", "按日显示 · " + limit), "auto", ["hour"])


# Cache and other, input, output, then the axis and ink. These repeat the design,
# not the palette in Rust.
CHART_COLOURS = {
    "light": [(0x76, 0x8A, 0x9D), (0x1F, 0x6C, 0xB0), (0x31, 0x7A, 0x45), (0x52, 0x61, 0x6B), (0x24, 0x30, 0x3A)],
    "dark": [(0x71, 0x85, 0x9A), (0x82, 0xC0, 0xFF), (0x7C, 0xD1, 0x8F), (0xA3, 0xAF, 0xBD), (0xE7, 0xED, 0xF3)],
    "oled": [(0x71, 0x85, 0x9A), (0x82, 0xC0, 0xFF), (0x7C, 0xD1, 0x8F), (0xA3, 0xAF, 0xBD), (0xF0, 0xF4, 0xF8)],
}


def baseline_of(win, nodes, theme):
    """The axis is the widest line in its colour, so the plot may have any size."""
    with Image.open(win.out / win.receipt["images"][-1]["file"]) as raw:
        image = raw.convert("RGB")
    axis = CHART_COLOURS[theme][3]
    plot, = [n for n in nodes if n["id"] == "overview-trend"]
    (left, top), (right, bottom) = (gui.ScreenToClient(win.hwnd, (round(x), round(plot["y"] + dy)))
                                    for x, dy in ((plot["left"], -plot["height"] / 2),
                                                  (plot["right"], plot["height"] / 2)))
    rows = {}
    for y in range(max(0, top), min(bottom, image.height)):
        line = [x for x in range(left + 4, right - 4) if image.getpixel((x, y)) == axis]
        rows[y] = (len(line), -y, line)
    length, baseline, line = max(rows.values())
    baseline = -baseline
    require(length > .9 * (right - left) and line[-1] - line[0] == length - 1, "Chart axis not found")
    return image, top, baseline, line


def plot_height(win, nodes, theme):
    """Follow the edge of the first, selected period up to the end of its marker."""
    image, top, baseline, line = baseline_of(win, nodes, theme)
    edge = [image.getpixel((line[0], y)) for y in range(baseline - 1, top, -1)]
    # The marker takes the input colour, which a bar keeps clear of this edge.
    marker = [index for index, pixel in enumerate(edge) if pixel == CHART_COLOURS[theme][1]]
    require(marker and len(set(edge[:marker[0]])) == 1, "The first period is not selected")
    height = (marker[-1] + 2) * 96 / win.dpi
    win.receipt.setdefault("plots", []).append(dict(image=win.receipt["images"][-1]["file"], height=height))
    return height


def drawn_bars(win, nodes, theme, count):
    """Read each equal-width column of the last capture from the baseline up."""
    image, top, baseline, line = baseline_of(win, nodes, theme)
    *marks, _, ink = CHART_COLOURS[theme]
    length = len(line)
    bars = []
    for index in range(count):
        x = line[0] + int((index + .5) * length / count)
        runs, gap = [], 0
        for y in range(baseline - 1, top, -1):
            pixel = image.getpixel((x, y))
            if pixel == ink and not runs:
                runs.append(["zero", 1])
                break
            if pixel not in marks:
                gap += 1
                if gap > 4:
                    break
                continue
            name = ("other", "input", "output")[marks.index(pixel)]
            if runs and runs[-1][0] == name and not gap:
                runs[-1][1] += 1
            else:
                require(not runs or gap <= 2, "Wide gap inside a bar")
                runs.append([name, 1])
            gap = 0
        bars.append(runs)
    low = [image.getpixel((x, baseline - 1)) in marks for x in line]
    separate = sum(now and not before for before, now in zip([False, *low], low))
    win.receipt.setdefault("bars", []).append(
        dict(image=win.receipt["images"][-1]["file"], bars=bars, separate=separate))
    require(separate == sum(bool(runs) and runs[0][0] != "zero" for runs in bars), "Neighbouring bars touch")
    return bars


def composed(db, days):
    """One synthetic event per entry of (day, total, input, output), and nothing else."""
    with closing(sqlite3.connect(db)) as conn, conn:
        columns = [row[1] for row in conn.execute("PRAGMA table_info(usage_event)")]
        sample = dict(zip(columns, conn.execute("SELECT * FROM usage_event LIMIT 1").fetchone()))
        conn.execute("DELETE FROM usage_event")
        for index, (day, total, inputs, outputs) in enumerate(days):
            at = conn.execute("SELECT date('2026-05-05', ?) || 'T12:00:00Z'", (f"{day} days",)).fetchone()[0]
            row = sample | dict(event_key=f"part-{index}", event_at=at, hour_start=at, total_tokens=total,
                                input_tokens=inputs, output_tokens=outputs, reasoning_output_tokens=0,
                                cache_read_tokens=0, cache_creation_tokens=0)
            conn.execute(f"INSERT INTO usage_event ({','.join(row)}) VALUES ({','.join('?' * len(row))})",
                         tuple(row.values()))


def composition(args, work, receipt):
    env, db = fixture(args.db, work)
    composed(db, [(0, 100_000, 8_000, 2_000), (1, 60_000, 6_000, 6_000), (3, 0, 0, 0),
                  (4, 1, 1, 0), (5, 1, 0, 1), (6, 20_000, 18_000, 12_000),
                  # These two records are 3,000 short and 3,000 over. Together they agree.
                  (7, 10_000, 0, 7_000), (7, 4_000, 0, 7_000),
                  (8, 90_000, 200, 50), (9, 50_000, 0, 0)])
    prefs = db.parent / "desktop.json"
    readings = {
        0: "Token · 100,000   缓存及其他 · 90,000   非缓存输入 · 8,000   输出 · 2,000",
        2: "缺口 · 无记录",
        3: "Token · 0   缓存及其他 · 0   非缓存输入 · 0   输出 · 0",
        4: "Token · 1   缓存及其他 · 0   非缓存输入 · 1   输出 · 0",
        6: "Token · 20,000   缓存及其他 · 0   非缓存输入 · 18,000   输出 · 12,000   分量超出总量 · 10,000",
        7: "Token · 14,000   缓存及其他 · 0   非缓存输入 · 0   输出 · 14,000",
    }
    flow = "输入＋输出 · 30,000   非缓存输入 · 18,000   输出 · 12,000   Token · 20,000   缓存及其他 · 0   分量超出总量 · 10,000"
    note = "1 个时段的输入与输出之和超出记录总量，柱高按两项之和绘制。"
    for theme in ("dark", "light", "oled"):
        save(prefs, dict(locale="zh", theme="light" if theme == "light" else "dark",
                         oled_black=theme == "oled", filter={"timezone": "UTC"}))
        base = "light" if theme == "light" else "dark"
        with opened(args, env, receipt, base) as win:
            nodes = win.see("composition is the default", "334,002", "Token 趋势", "按日显示 · 小时：最多 7 天", note,
                            "缓存及其他", "非缓存输入", "输出", "底部短横：0", "短横线：无记录", "100,000 Token",
                            # Each record keeps its own diagnostic, whatever the bars add up to.
                            "分量不足，未分类 · 280,750 Token", "分量超出总量 · 13,000 Token", absent=["总量"])
            check_basis(nodes, "basis-composition")
            win.click("Token 趋势", reveal(win, "Token 趋势"))
            win.key(wc.VK_HOME)
            for index in range(10):
                if text := readings.get(index):
                    nodes = win.focus(f"{theme} period {index}", "overview-trend", text, f"{index + 1} / 10")
                    plot, = [n for n in nodes if n["id"] == "overview-trend"]
                    require(plot["value"].endswith(" · " + text), "The chart's value differs from its reading")
                    if index == 2:
                        # The selection marker would cover a full bar, so rest on the gap.
                        sleep(.4)
                        win.capture(1280, base, theme + "-composition")
                        total = drawn_bars(win, nodes, theme, 10)
                    elif index == 0:
                        sleep(.4)
                        win.capture(1280, base, theme + "-selected")
                win.key(wc.VK_RIGHT)
            names = [[name for name, _ in bar] for bar in total]
            require(names == [["other", "input", "output"], ["other", "input", "output"], [], ["zero"], ["input"],
                              ["output"], ["input", "output"], ["output"], ["other", "input", "output"], ["other"]],
                    f"Wrong parts: {names}")
            gaps = [max(0, len(bar) - 1) * max(1, round(win.dpi / 96)) for bar in total]
            heights = [sum(size for _, size in bar) + gap for bar, gap in zip(total, gaps)]
            full = heights[0]
            for index, share in ((1, .6), (6, .3), (7, .14), (8, .9), (9, .5)):
                require(abs(heights[index] - full * share) <= 1, f"Bar {index} is {heights[index]} of {full}")
            require(total[4][0][1] == total[5][0][1] == total[8][1][1] == total[8][2][1] == max(1, round(win.dpi / 96)),
                    "A tiny part is not one pixel")

            # Commit a change first. Switching must not notice it, so it read nothing.
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE usage_event SET total_tokens=total_tokens+1 WHERE event_key='part-0'")
            win.key(wc.VK_HOME)
            for _ in range(6):
                win.key(wc.VK_RIGHT)
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.tab_to("basis-input-output", "overview-viewport")
            win.key(wc.VK_RETURN)
            nodes = win.focus("input and output only", "basis-input-output", "334,002", "30,000 Token", flow,
                              "7 / 10", absent=["缓存及其他", note, "重新读取总览", "正在更新趋势…"])
            check_basis(nodes, "basis-input-output")
            plot, = [n for n in nodes if n["id"] == "overview-trend"]
            require(plot["value"].endswith(" · " + flow), "The chart's value did not follow the choice")
            sleep(1)
            win.see("switching reads nothing", "334,002", absent=["334,003", "重新读取总览"], timeout=2)
            win.click("Token 趋势", reveal(win, "Token 趋势"))
            win.key(wc.VK_HOME)
            win.key(wc.VK_RIGHT)
            win.key(wc.VK_RIGHT)
            nodes = win.focus("gap in the other basis", "overview-trend", "缺口 · 无记录")
            sleep(.4)
            win.capture(1280, base, theme + "-input-output")
            parts = drawn_bars(win, nodes, theme, 10)
            names = [[name for name, _ in bar] for bar in parts]
            # The ninth bar is two pixels tall, one for each part. The tenth has only cache.
            require(names == [["input", "output"], ["input", "output"], [], ["zero"], ["input"], ["output"],
                              ["input", "output"], ["output"], ["input", "output"], ["zero"]],
                    f"Wrong parts without cache: {names}")
            tall = sum(size for _, size in parts[6])
            require(tall + 2 >= full - 1 and abs(sum(size for _, size in parts[0]) - tall / 3) <= 2,
                    "The axis did not follow the choice")
            # The choice belongs to this run: it outlives ranges and refreshes, not a restart.
            win.ctrl("R")
            check_basis(win.see("refresh keeps the choice", "334,003", "30,000 Token"), "basis-input-output")
            win.click("今天")
            win.see("empty range", "没有符合筛选条件的记录。")
            win.click("全部")
            check_basis(win.see("range keeps the choice", "334,003", "30,000 Token"), "basis-input-output")
            require(b"basis" not in prefs.read_bytes(), "Bar height was saved")
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE usage_event SET total_tokens=total_tokens-1 WHERE event_key='part-0'")

    composed(db, [(day, 100_000 - 400 * day, 9_000 - 30 * day, 4_000 + 25 * day) for day in range(180)])
    save(prefs, dict(locale="en", theme="light", filter={"timezone": "UTC"}))
    with opened(args, env, receipt, "light") as win:
        nodes = win.see("a fresh run starts with the full total", "Token trend", "1 / 180", "Cache and other",
                        "Non-cached input", "Output",
                        "Tokens · 100,000   Cache and other · 87,000   Non-cached input · 9,000   Output · 4,000")
        check_basis(nodes, "basis-composition")
        for width in (1280, 720):
            win.layout(width)
            win.click("Token trend", reveal(win, "Token trend"))
            win.key(wc.VK_END)
            nodes = win.focus(f"last of 180 at {width}", "overview-trend", "180 / 180",
                              "Tokens · 28,400   Cache and other · 16,295   Non-cached input · 3,630   Output · 8,475")
            sleep(.4)
            win.capture(width, "light", "180-periods")
            bars = drawn_bars(win, nodes, "light", 180)
            require(all([name for name, _ in bar] == ["other", "input", "output"] for bar in bars[:179]),
                    "A period lost a part")


def keyboard(args, work, receipt):
    """Granularity, bar height and dates without a pointer. Only the dates outlive the run."""
    env, db = fixture(args.db, work)
    composed(db, [(day, 100_000, 30_000, 20_000) for day in range(30)])
    prefs = db.parent / "desktop.json"
    save(prefs, dict(locale="zh", filter={"timezone": "UTC"}))

    def tab_until(win, key, back=False):
        for _ in range(60):
            if back:
                with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                    win.key(wc.VK_TAB)
            else:
                win.key(wc.VK_TAB)
            if [n["id"] for n in win.snapshot() if n["focused"]] == [key]:
                return
        raise RuntimeError("Could not tab to " + key)

    def chosen(nodes, unit, basis):
        check_choice(nodes, unit, ["hour"])
        check_basis(nodes, basis)

    with opened(args, env, receipt) as win:
        chosen(win.see("starts automatic", "3,000,000", "Token 趋势", contains=["按日显示", "1 / 30"]),
               "auto", "basis-composition")
        tab_until(win, "granularity-week")
        win.key(wc.VK_RETURN)
        win.focus("weeks from the keyboard", "granularity-week", "3,000,000", contains=["按周显示", "1 / 5"])
        tab_until(win, "basis-input-output")
        win.key(wc.VK_SPACE)
        chosen(win.focus("input and output from the keyboard", "basis-input-output", "350,000 Token"),
               "week", "basis-input-output")
        tab_until(win, "overview-trend")
        win.key(wc.VK_END)
        win.focus("last week", "overview-trend", contains=["5 / 5", "输入＋输出 · "])
        win.capture(1280, "dark", "keyboard-week")
        tab_until(win, "custom", back=True)
        win.key(wc.VK_RETURN)
        win.focus("calendar", "range-since")
        win.enter("2026-05-10")
        win.key(wc.VK_TAB)
        win.enter("2026-05-19")
        win.key(wc.VK_RETURN)
        win.focus("a draft reads nothing", "range-until", "3,000,000")
        tab_until(win, "range-apply")
        win.key(wc.VK_RETURN)
        # The selections stay, the totals follow the ten days.
        chosen(win.focus("dates from the keyboard", "custom", "1,000,000", "2026-05-10 → 2026-05-19",
                         contains=["按周显示", "/ 3"]), "week", "basis-input-output")
        win.capture(1280, "dark", "keyboard-dates")
    after = json.loads(prefs.read_bytes())
    receipt["saved"] = after
    require(after["range_preset"] == "custom" and (after["filter"]["since"], after["filter"]["until"])
            == ("2026-05-10", "2026-05-19"), "The dates were not saved")
    # "window" follows the chosen dates and existed before the granularity did.
    require(set(after) <= {"auto_refresh_ms", "filter", "locale", "range_preset", "theme", "window"}
            and set(after["filter"]) <= {"since", "until", "timezone"}, f"A view choice was saved: {after}")
    # The same preferences start a new run with the defaults.
    with opened(args, env, receipt) as win:
        chosen(win.see("a new run", "1,000,000", "2026-05-10 → 2026-05-19", contains=["按日显示", "1 / 10"]),
               "auto", "basis-composition")


def profile_of(image, box, background):
    """Share of ink in each row of one bar, from the baseline up."""
    left, top, right, bottom = box
    return [sum(abs(image.getpixel((x, y)) - background) > 127 for x in range(left, right)) / (right - left)
            for y in range(bottom - 1, top - 1, -1)]


def contrast(args, work, receipt):
    """Diagnostic build only. Two system colours keep the parts apart, in the key and in every bar."""
    env, db = fixture(args.db, work)
    env = dict(env, CALENDAR_TWO_COLOURS="1")
    receipt["simulated_contrast"] = True
    # Palette checks of the startup frame belong to the real themes.
    ReadingWindow.capture_overview = lambda self, *_, **__: None
    for theme, count in (("dark", 180), ("light", 180), ("dark", 12)):
        background = 0 if theme == "dark" else 255
        composed(db, [(day, 100_000, 35_000, 25_000) for day in range(count)])
        save(db.parent / "desktop.json", dict(locale="zh", theme=theme, filter={"timezone": "UTC"}))
        with opened(args, env, receipt, theme) as win:
            for width in (1280, 720):
                win.layout(width)
                win.click("Token 趋势", reveal(win, "Token 趋势"))
                win.key(wc.VK_END)
                nodes = win.focus(f"{theme} {count} at {width}", "overview-trend", f"{count} / {count}", "缓存及其他",
                                  "非缓存输入", "输出", "Token · 100,000   缓存及其他 · 40,000   非缓存输入 · 35,000   输出 · 25,000")
                sleep(.5)
                with pixels(win) as read:
                    image = Image.frombytes("RGB", win.size(), read().tobytes(), "raw", "BGRX")
                name = f"contrast-{theme}-{count}-{width}.png"
                image.save(win.out / name)
                receipt["images"].append(dict(file=name, sha256=digest(win.out / name), client_px=win.size()))
                grey = image.convert("L")
                plot, = [n for n in nodes if n["id"] == "overview-trend"]
                x0, y0 = gui.ScreenToClient(win.hwnd, (round(plot["left"]), round(plot["y"] - plot["height"] / 2)))
                x1, y1 = x0 + round(plot["width"]), y0 + round(plot["height"])
                ink = lambda x, y: abs(grey.getpixel((x, y)) - background) > 127
                # The axis is the lowest full line above the dates.
                lines = [y for y in range(y0 + 4, y1 - 4) if sum(ink(x, y) for x in range(x0 + 20, x1 - 20, 5))
                         > .97 * len(range(x0 + 20, x1 - 20, 5))]
                require(lines, "No axis")
                axis = min(y for y in lines if y > (y0 + y1) / 2)
                row = [ink(x, axis - 4) for x in range(x0, x1)]
                edges = [x0 + i for i in range(1, len(row)) if row[i] != row[i - 1]]
                bars = [(a, b) for a, b in zip(edges, edges[1:]) if ink(a, axis - 4)]
                bars = [bar for bar in bars if bar[1] - bar[0] >= 2]
                require(len(bars) >= count - 1, f"{len(bars)} separate bars of {count}")
                seen = []
                for a, b in bars[1:count - 1]:
                    shares = profile_of(grey, (a, y0 + 30, b, axis), background)
                    solid = next(i for i, share in enumerate(shares) if share < 1)
                    top = next(i for i in range(solid + 8, len(shares)) if not any(shares[i:i + 6]))
                    middle = solid + round((top - solid) * 35 / 60)
                    parts = [shares[2:solid - 2], shares[solid + 4:middle - 4], shares[middle + 4:top - 4]]
                    seen.append([round(sum(part) / len(part), 3) for part in parts] + [round(solid / top, 3)])
                lows, highs = [min(s[i] for s in seen) for i in range(4)], [max(s[i] for s in seen) for i in range(4)]
                receipt.setdefault("textures", []).append(dict(theme=theme, periods=count, width=width, bars=len(bars),
                    bar_px=[min(b - a for a, b in bars), max(b - a for a, b in bars)], low=lows, high=highs))
                require(lows[0] == 1 and abs(lows[3] - .4) < .03 and abs(highs[3] - .4) < .03, f"Wrong solid part {seen[:3]}")
                require(.15 < min(lows[1:3]) and max(highs[1:3]) < .85, f"A patterned part is blank or solid: {lows} {highs}")
                # The key shows each pattern at a readable size, whatever the width of the bars.
                swatches = []
                for label in ("缓存及其他", "非缓存输入", "输出"):
                    node = min((n for n in nodes if n["name"] == label and n["role"] == "ControlType.Text"
                                and y0 <= gui.ScreenToClient(win.hwnd, (0, round(n["y"])))[1] <= y1), key=lambda n: n["y"])
                    right, mid = gui.ScreenToClient(win.hwnd, (round(node["left"]), round(node["y"])))
                    size, gap = round(12 * win.dpi / 96), round(4 * win.dpi / 96)
                    swatches.append(grey.crop((right - gap - size + 1, mid - size // 2 + 1, right - gap - 1, mid + size // 2 - 1)))
                shares = [sum(abs(v - background) > 127 for v in s.getdata()) / (s.width * s.height) for s in swatches]
                receipt["textures"][-1]["key"] = [round(v, 3) for v in shares]
                require(shares[0] > .97 and all(.2 < v < .8 for v in shares[1:])
                        and swatches[1].tobytes() != swatches[2].tobytes(), f"The key does not tell the parts apart: {shares}")


def heavy(db):
    """Three months of heavy use, with every note the page can add: a gap, a measured zero,
    parts above the total, unclassified and separate reasoning tokens, and earlier accounting."""
    days = [(day, 41_234_567 + 1_111 * day, 2_345_678 + 777 * day, 187_654) for day in range(90)]
    days[30] = (30, 1_000_000, 900_000, 400_000)
    days[40] = (40, 0, 0, 0)
    del days[50]
    composed(db, days)
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("""UPDATE usage_event SET cache_read_tokens=max(0, total_tokens-input_tokens-output_tokens-5000),
                     reasoning_output_tokens=output_tokens/3, session_id='s' || (rowid % 37),
                     model='claude-opus-4-' || (rowid % 7) || '-20260101',
                     pricing_status=CASE WHEN rowid % 3 THEN 'static' ELSE 'unpriced' END,
                     cost_with_cache_usd=CASE WHEN rowid % 3 THEN 41.23456789 ELSE 0 END""")


@contextmanager
def sized(win, width, height):
    """Let captures expect this client size, not the usual 800 high one."""
    win.layout(width, height)
    win.pixels = lambda _: tuple(round(side * win.dpi / 96) for side in (width, height))
    yield
    del win.pixels


def first_screen(args, work, receipt):
    env, db = fixture(args.db, work)
    heavy(db)
    left, top, right, bottom = gui.GetWindowRect(gui.GetDesktopWindow())
    prefs = db.parent / "desktop.json"
    for lang, theme in (("zh", "dark"), ("en", "light")):
        trend, total, cost = (("Token 趋势", "3,592,723,564", "$2,474.0740734 · 部分计价") if lang == "zh" else
                              ("Token trend", "3,592,723,564", "$2,474.0740734 · Partial"))
        save(prefs, dict(theme=theme, locale=lang, filter={"timezone": "America/New_York"}))
        with opened(args, env, receipt, theme) as win:
            limit = [int(side * 96 / win.dpi) - 40 for side in (right - left, bottom - top)]
            heights = []
            for width, height in ((1280, 800), (1280, 880), (1280, 960), (1280, 1100), (1280, 1300),
                                  (1920, 800), (1920, 1040)):
                if width > limit[0] or height > limit[1]:
                    receipt.setdefault("skipped", []).append(f"{width}x{height} exceeds the display")
                    continue
                with sized(win, width, height):
                    nodes = win.see(f"{lang} {width}x{height}", trend, total)
                    win.capture(width, theme, f"first-screen-{height}")
                    plot = check_first_screen(win, nodes, theme)
                    check_flow(win, nodes, stacked=False)
                    ids = {n["id"]: n for n in nodes if n["id"]}
                    below = span(ids["overview-viewport"])[1] - span(ids["overview-trend"])[1]
                    # The rankings move up only once the plot has all the height it may use.
                    require(below <= 2 or plot >= 359, f"{below} px left below a plot of {plot}")
                    if width == 1280:
                        heights.append(plot)
            receipt.setdefault("heights", []).append(heights)
            require(heights == sorted(heights) and heights[0] < heights[-1] and len(heights) > 2,
                    "The plot does not follow the window")
            # A pointer gets the whole amount that the two decimals leave out.
            win.layout(1280)
            nodes = win.see("whole cost in reach", cost)
            win.capture(1280, theme, "before-hint")
            amount, = [n for n in nodes if n["name"] == cost]
            x, y = gui.ScreenToClient(win.hwnd, (round(amount["left"]) + 20, round(amount["y"])))
            gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(x, y))
            sleep(1)
            win.capture(1280, theme, "hint")
            before, after = (Image.open(win.out / shot["file"]).convert("RGB") for shot in receipt["images"][-2:])
            changed = ImageChops.difference(before, after).getbbox()
            require(changed and changed[0] >= x and changed[1] >= y and changed[2] - changed[0] > 150,
                    f"No hint beside the pointer: {changed}")
            gui.PostMessage(win.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(x, y + 400))
            last_row(win, lang, theme, "narrow", 720)

    first_screen_fallback(args, env, db, receipt)

    # A rolling day adds its cutoff to both the scope and the chart, and a failed
    # refresh adds a notice. Neither may push the reading off the first screen.
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("""UPDATE usage_event SET event_at=strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-' || (rowid % 20 + 1) || ' hours'),
                     hour_start=strftime('%Y-%m-%dT%H:00:00Z', 'now', '-' || (rowid % 20 + 1) || ' hours')""")
    for lang, theme in (("zh", "dark"), ("en", "light")):
        save(prefs, dict(theme=theme, locale=lang, range_preset="rolling24h", filter={"timezone": "America/New_York"}))
        since = "截止 " if lang == "zh" else "Through "
        with opened(args, env, receipt, theme) as win:
            nodes = win.see(f"{lang} rolling day", "3,592,723,564", contains=[since])
            win.capture(1280, theme, "rolling")
            check_first_screen(win, nodes, theme)
            check_flow(win, nodes, stacked=False)
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE usage_event SET total_tokens=-9000000000 WHERE event_key='part-0'")
            win.ctrl("R")
            nodes = win.see(f"{lang} stale", "3,592,723,564",
                            contains=["显示上次结果" if lang == "zh" else "Showing stale results"])
            win.capture(1280, theme, "stale")
            notice, = [n for n in nodes if n["name"].startswith(("显示上次结果", "Showing stale results"))]
            sheet, = [n for n in nodes if n["id"] == "reading-sheet"]
            require(notice["right"] < sheet["right"], "The notice runs out of the page")
            check_first_screen(win, nodes, theme, frame=False)
            check_flow(win, nodes, stacked=False)
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE usage_event SET total_tokens=41234567 WHERE event_key='part-0'")

    # The largest type on the largest scale: nothing fits, everything stays in reach.
    for lang, theme in (("zh", "light"), ("en", "dark")):
        save(prefs, dict(theme=theme, locale=lang, text_size=20, ui_scale=150,
                         filter={"timezone": "America/New_York"}))
        with opened(args, env, receipt, theme) as win:
            for width in (1280, 720):
                last_row(win, lang, theme, "enlarged", width)


def first_screen_fallback(args, env, db, receipt):
    """Returning to Auto explains itself in the longest note, and the reading stays on the first screen.

    So it does when a refresh fails as well, which may push out the edge below it."""
    with closing(sqlite3.connect(db)) as conn, conn:
        # The last of the ninety days is today, so a week can be read by the hour and all of it cannot.
        last, = conn.execute("SELECT julianday('now', 'start of day') - julianday(max(date(event_at))) FROM usage_event").fetchone()
        conn.execute("""UPDATE usage_event SET event_at=date(event_at, ?) || 'T00:30:00Z',
                     hour_start=date(hour_start, ?) || 'T00:30:00Z'""", (f"{last:+.0f} days",) * 2)
    for lang, theme in (("zh", "dark"), ("en", "light")):
        week, whole, hour, by_hour, note = (
            ("7 天", "全部", "小时", "按小时显示", "“小时”不可用（最多 7 天），已切回自动 · 按日显示 · 小时：最多 7 天") if lang == "zh" else
            ("7 days", "All", "Hour", "Shown by hour", "Hour unavailable (up to 7 days), back to Auto · Shown by day · Hour: up to 7 days"))
        save(db.parent / "desktop.json", dict(theme=theme, locale=lang, filter={"timezone": "UTC"}))
        with opened(args, env, receipt, theme) as win:

            def measure(step, nodes):
                """Record where everything ended before judging it."""
                ids = {n["id"]: n for n in nodes if n["id"]}
                unit, page = win.dpi / 96, span(ids["overview-viewport"])
                receipt.setdefault("fallback", []).append(dict(
                    step=step, plot=plot_height(win, nodes, theme),
                    note=ids["granularity-note"]["height"] / unit,
                    controls=ids["trend-granularity"]["height"] / unit,
                    room={key: (page[1] - span(ids[key])[1]) / unit for key in ("overview-reading", "overview-trend")}))

            win.see(f"{lang} all time", "3,592,723,564", whole)
            win.click(week)
            win.see(f"{lang} week", hour, absent=["3,592,723,564"], contains=["1 / "])
            win.click(hour)
            win.see(f"{lang} week by hour", contains=[by_hour])
            win.click(whole)
            nodes = win.see(f"{lang} back to automatic", "3,592,723,564", note)
            check_choice(nodes, "auto", ["hour"])
            explained(win, "granularity-hour", hour, "最多 7 天" if lang == "zh" else "up to 7 days")
            win.capture(1280, theme, "fallback")
            measure(f"{lang} fallback", nodes)
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE usage_event SET total_tokens=-9000000000 WHERE event_key='part-0'")
            win.ctrl("R")
            stale = win.see(f"{lang} fallback, then a failed refresh", "3,592,723,564", note,
                            contains=["显示上次结果" if lang == "zh" else "Showing stale results"])
            win.capture(1280, theme, "fallback-stale")
            measure(f"{lang} fallback and failed refresh", stale)
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE usage_event SET total_tokens=41234567 WHERE event_key='part-0'")
            # Both are judged here, so that a failure still leaves both measurements.
            for shown, frame in ((nodes, True), (stale, False)):
                check_flow(win, shown, stacked=False)
                check_first_screen(win, shown, theme, frame)


def last_row(win, lang, theme, name, width):
    win.layout(width)
    win.scroll(60)
    nodes = win.see(f"{lang} {name} {width} top", "3,592,723,564")
    check_targets(win, nodes, 150 if name == "enlarged" else 100, ranks=6)
    check_flow(win, nodes, stacked=True)
    win.capture(width, theme, name + "-top")
    check_flow(win, centre(win, "overview-trend"), stacked=True)
    win.capture(width, theme, name + "-trend")
    # Every line on the way passes through the page once.
    win.scroll(60)
    seen, last = set(), None
    for _ in range(90):
        sleep(.1)
        nodes = win.snapshot()
        check_flow(win, nodes, stacked=True)
        page, plot = (next(n for n in nodes if n["id"] == key) for key in ("overview-viewport", "overview-trend"))
        seen |= {n["name"] for n in nodes if span(n)[0] >= span(page)[0] and span(n)[1] <= span(page)[1]}
        if plot["y"] == last:
            break
        last = plot["y"]
        win.scroll(-1)
    require(any(text.startswith(("包含旧口径", "Includes history")) for text in seen), "A diagnostic is out of reach")
    nodes = win.see(f"{lang} {name} {width} end", "其余模型" if lang == "zh" else "Other models")
    check_flow(win, nodes, stacked=True)
    win.capture(width, theme, name + "-end")
    rest, = [n for n in nodes if n["name"] in ("其余模型", "Other models")]
    page, = [n for n in nodes if n["id"] == "overview-viewport"]
    require(span(page)[0] <= span(rest)[0] and span(rest)[1] <= span(page)[1] + 1, "The last row is out of reach")


def zoom(args, work, receipt):
    env, db = fixture(args.db, work)
    # Keep a filterable name wider than the compact client.
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("UPDATE usage_event SET model=? WHERE model='ties'", ("M" * 90 + "-end",))
    for theme, size, scale, density in (("dark", 12, 80, "compact"),
                                        ("light", 18, 150, "relaxed")):
        save(db.parent / "desktop.json", dict(locale="en", theme=theme, text_size=size,
             ui_scale=scale, density=density, filter={"timezone": "UTC"}))
        with opened(args, env, receipt, theme) as win:
            win.layout(720)
            nodes = win.see(density, "Token trend", "3,028", contains=["-end"])
            check_targets(win, nodes, scale)
            win.capture(720, theme, density)
            row, = [n for n in nodes if n["id"] == "overview-model-0"]
            require(row["name"].endswith("-end"), "Truncated accessibility label")
            listing = reveal(win, row["name"])
            win.capture(720, theme, density + "-rank")
            win.click(row["name"], listing)
            win.see("apply long model", contains=["Clear model", "-end"])


def startup(args, work, receipt):
    env = isolate(work / "profile")
    check_folders(env)
    db = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    # This synthetic v0 file has no stored schema number. SQLite itself
    # delays a migration transaction, then a different step fails once.
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.executescript("""
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TRIGGER slow BEFORE INSERT ON meta
                WHEN NEW.key='schema_version' AND NEW.value='1'
            BEGIN
                SELECT (WITH RECURSIVE slow(n) AS (
                    VALUES(0) UNION ALL SELECT n+1 FROM slow WHERE n<110000000
                ) SELECT sum(n) FROM slow);
            END;
            CREATE TRIGGER fail BEFORE INSERT ON meta
                WHEN NEW.key='schema_version' AND NEW.value='2'
            BEGIN SELECT raise(ABORT,'fixture'); END;
        """)
    with opened(args, env, receipt) as win:
        waiting = "正在初始化数据库 · v1 · 已提交 v0 / v25"
        empty = "还没有用量记录。同步后，选择“刷新”查看。"
        win.see("first migration", waiting, absent=[empty])
        start = perf_counter()
        win.capture(1280, "dark", "waiting")
        win.ctrl("R")
        sleep(6.1)
        win.see("migration survives 6 s and Ctrl+R", waiting, absent=[empty, "同步", "刷新"])
        receipt["wait_lower_bound_s"] = perf_counter() - start
        failed = "数据库准备失败 · 最后提交 v1 / v25"
        retry = "重试数据库准备"
        win.see("failure after step 1", failed, retry, absent=[empty], timeout=90)
        win.focus("retry command owns keyboard focus", "retry-setup", failed)
        win.capture(1280, "dark", "failure")
        with closing(sqlite3.connect(db)) as conn, conn:
            require(conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
                    == ("1",), "Wrong committed step")
            conn.execute("DROP TRIGGER fail")
        win.ctrl("F")
        sleep(.6)
        nodes = win.see("filters cannot start setup", failed, timeout=2)
        with closing(sqlite3.connect(db)) as conn:
            require(conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
                    == ("1",), "Filters started a hidden migration")
        require("用量记录" not in labels(nodes) and "同步" not in labels(nodes),
                "Navigation or sync available during failed setup")
        win.ctrl(",")
        win.see("settings cannot hide the retry", failed, retry, absent=["常规"])
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.executescript("""
                CREATE TRIGGER slow_retry BEFORE INSERT ON meta
                    WHEN NEW.key='schema_version' AND NEW.value='2'
                BEGIN
                    SELECT (WITH RECURSIVE slow(n) AS (
                        VALUES(0) UNION ALL SELECT n+1 FROM slow WHERE n<20000000
                    ) SELECT sum(n) FROM slow);
                END;
                CREATE TRIGGER fail_again BEFORE UPDATE OF value ON meta
                    WHEN NEW.key='schema_version' AND NEW.value='2'
                BEGIN SELECT raise(ABORT,'retry'); END;
            """)
        win.ctrl("R")
        resuming = "正在升级数据库 · v2 · 已提交 v1 / v25"
        win.see("keyboard retry starts at v2", resuming, absent=[empty, retry, "同步"])
        win.ctrl("R")
        win.ctrl("F")
        win.see("second failure retains committed version", failed, retry, absent=[empty])
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("DROP TRIGGER fail_again")
        win.click(retry)
        win.see("pointer retry starts at v2", resuming, absent=[empty, retry, "同步"])
        win.see("retry reports empty only after commit", empty, "用量记录", absent=[failed])
        win.click("用量记录")
        win.see("navigation restored", "筛选", "刷新", absent=[failed, retry])
        win.ctrl("F")
        win.see("filters restored", "应用", "取消", absent=[failed, retry])
        with closing(sqlite3.connect(db)) as conn:
            require(conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone()
                    == ("25",), "Incomplete migration")


def refresh(args, work, receipt):
    env, db = fixture(args.db, work)
    save(db.parent / "desktop.json", dict(locale="zh", range_preset="rolling24h",
                                         auto_refresh_ms=30000, filter={"timezone": "UTC"}))
    with closing(sqlite3.connect(db)) as conn, conn:
        # Place the edge events in a live window. The Rust race test separately
        # fixes the clock and the exact half-open boundary.
        conn.execute("""UPDATE usage_event SET event_at=strftime('%Y-%m-%dT%H:%M:%SZ','now','-1 hour'),
                     hour_start=strftime('%Y-%m-%dT%H:00:00Z','now','-1 hour')""")
        conn.execute("""UPDATE usage_event
                         SET event_at=strftime('%Y-%m-%dT%H:%M:%SZ',event_at,'-2 hours'),
                             hour_start=strftime('%Y-%m-%dT%H:00:00Z',hour_start,'-2 hours')
                       WHERE event_key='codex:exact'""")

    def stamp(win, step, total, timeout=10, previous=None):
        nodes = win.see(step, total, "Token 趋势", "同步空闲",
                        contains=["截止 "], absent=[previous] if previous else [], timeout=timeout)
        anchors = [s for s in labels(nodes) if s.startswith("截止 ")]
        require(len(anchors) == 2 and anchors[0] == anchors[1], "Mismatched UTC cutoffs")
        return anchors[0]

    with opened(args, env, receipt) as win:
        fixed = stamp(win, "rolling", "3,028")
        win.click("用量记录")
        win.see("records use same anchor", contains=[fixed, "展开记录"])
        win.click("总览")
        require(stamp(win, "return from records", "3,028") == fixed, "Navigation moved range")
        win.ctrl(",")
        win.see("settings", "常规")
        win.key(wc.VK_ESCAPE)
        require(stamp(win, "return from settings", "3,028") == fixed, "Settings moved range")
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("""UPDATE usage_event SET input_tokens=input_tokens+1,
                         total_tokens=total_tokens+1 WHERE event_key='codex:exact'""")
        require(stamp(win, "timer sees external commit", "3,029", 45) == fixed, "Timer moved range")
        win.ctrl("R")
        require(stamp(win, "manual refresh", "3,029", previous=fixed) != fixed, "Manual refresh kept range")
        win.capture(1280, "dark", "rolling")
        win.click("Token 趋势", reveal(win, "Token 趋势"))
        home_trend(win, "first hour", "1 / 3", 1280, "dark")
        win.key(wc.VK_RIGHT)
        check_trend(win.focus("missing hour", "overview-trend", "2 / 3", "缺口 · 无记录"))
        win.capture(1280, "dark", "gap")
        win.key(wc.VK_UP)
        check_trend(win.focus("previous hour", "overview-trend", "1 / 3"))
        win.key(wc.VK_DOWN)
        check_trend(win.focus("next hour", "overview-trend", "2 / 3", "缺口 · 无记录"))
        win.key(wc.VK_END)
        check_trend(win.see("last hour", "3 / 3", absent=["缺口 · 无记录"]))
        win.click("全部")
        choices = win.see("all before rapid changes", "全部时间", "3,029", "Token 趋势")
        # Queue three actual date controls without waiting for a dashboard read.
        for option in ("滚动 24 小时", "今天", "滚动 24 小时"):
            win.post_click(option, choices)
        stamp(win, "rapid rolling today rolling", "3,029")


def retry(args, work, receipt):
    env, db = fixture(args.db, work)
    save(db.parent / "desktop.json", dict(locale="zh", filter={"timezone": "UTC"}))
    with opened(args, env, receipt) as win:
        win.see("before external commit", "3,028", "Token 趋势", "3 / 96")
        with closing(sqlite3.connect(db)) as conn, conn:
            # A malformed model blocks the distribution but not the summary.
            conn.execute("""UPDATE usage_event SET model=x'FF', total_tokens=total_tokens+1,
                         input_tokens=input_tokens+1 WHERE event_key='codex:exact'""")
        win.ctrl("R")
        win.see("independent distribution failure", "3,029", "3 / 96", "重试趋势和排行",
                absent=["3,028", "Token 趋势", "筛选来源 · codex"])
        win.click("重试趋势和排行")
        win.see("local retry keeps totals", "3,029", "重试趋势和排行", absent=["Token 趋势"])
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE usage_event SET model='repaired' WHERE event_key='codex:exact'")
        win.click("重试趋势和排行")
        win.see("retry rejected after revision moved", "3,029", "重新读取总览",
                contains=["显示上次结果"], absent=["Token 趋势"])
        win.capture(1280, "dark", "expired")
        win.click("重新读取总览")
        win.focus("latest snapshot", "refresh", "3,029", "Token 趋势", "筛选模型 · repaired")
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE usage_event SET total_tokens=-10000 WHERE event_key='codex:exact'")
        win.ctrl("R")
        win.see("stale summary and chart stay readable", "3,029", "Token 趋势",
                "筛选模型 · repaired", contains=["显示上次结果"])
        win.capture(1280, "dark", "previous")


def stale_range(args, work, receipt):
    env, db = fixture(args.db, work)
    rolling = args.case == "stale-rolling"
    selection = {"timezone": "UTC"}
    if not rolling:
        selection.update(since="2026-11-01", until="2026-11-01")
    save(db.parent / "desktop.json", dict(locale="zh", filter=selection,
                                         range_preset="rolling24h" if rolling else "custom"))
    with closing(sqlite3.connect(db)) as conn, conn:
        when = conn.execute("SELECT strftime('%Y-%m-%dT%H:00:00Z','now','-1 hour')").fetchone()[0]
        when = when if rolling else "2026-11-01T12:00:00Z"
        conn.execute("UPDATE usage_event SET event_at=?, hour_start=?", (when, when))
        original = conn.execute("SELECT total_tokens FROM usage_event WHERE event_key='codex:exact'").fetchone()[0]
    with opened(args, env, receipt) as win:
        period = "滚动 24 小时" if rolling else "2026-11-01 → 2026-11-01"
        before = win.see("prior range", "3,028", period, "Token 趋势", "筛选来源 · codex")
        anchors = [s for s in labels(before) if s.startswith("截止 ")]
        if rolling:
            require(len(anchors) == 2 and anchors[0] == anchors[1], "Different previous anchors")
            sleep(1.1)
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE usage_event SET total_tokens=-10000 WHERE event_key='codex:exact'")
        win.ctrl("R")
        after = win.see("failed refresh keeps only previous readings", period, "3,028",
                        "Token 趋势", "筛选来源 · codex", contains=["显示上次结果"], timeout=4)
        require([s for s in labels(after) if s.startswith("截止 ")] == anchors, "Previous report relabelled")
        if rolling:
            require(any("上次" + anchors[0] in s for s in labels(after)), "Stale cutoff not marked")
        win.capture(1280, "dark", "previous-range")
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE usage_event SET total_tokens=?, model='new-after-retry' WHERE event_key='codex:exact'",
                         (original + 1,))
        win.ctrl("R")
        fresh = win.see("fresh report replaces stale pair", period, "3,029", "Token 趋势",
                        "筛选模型 · new-after-retry", absent=["3,028", *anchors])
        require(not any("显示上次结果" in s for s in labels(fresh)), "Stale notice remains")
        if rolling:
            current = [s for s in labels(fresh) if s.startswith("截止 ")]
            require(len(current) == 2 and current[0] == current[1], "Different new anchors")
        win.click("全部")
        win.see("another scope cannot retain the old pair", "全部时间", "3,029", "Token 趋势",
                absent=[*anchors] if rolling else [period])


def long_rank(args, work, receipt):
    env, db = fixture(args.db, work)
    historical = args.case == "rank-history"
    name = ("past-" if historical else "model-") + "M" * 110 + "-visible-end"
    with closing(sqlite3.connect(db)) as conn, conn:
        if historical:
            conn.execute("UPDATE usage_event SET source=? WHERE source='codex'", (name,))
        else:
            conn.execute("UPDATE usage_event SET model=? WHERE model='ties'", (name,))
    save(db.parent / "desktop.json", dict(locale="en", theme="light", text_size=18,
                                         ui_scale=150, density="relaxed", filter={"timezone": "UTC"}))
    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        title = "Token trend"
        win.see("long identifier", "3,028", title, contains=["-visible-end"])
        win.click(title, centre(win, "overview-trend"))
        win.key(wc.VK_HOME)
        win.focus("trend before rank", "overview-trend", title)
        target = "overview-source-0" if historical else "overview-model-0"
        win.tab_to(target, "reading-sheet")
        first = win.focus("long rank focused", target, name)
        row, = [n for n in first if n["id"] == target]
        role = "ControlType.Group" if historical else "ControlType.Button"
        require(row["role"] == role, "Wrong filter availability")

        def bounds(nodes):
            text, = [n for n in nodes if n["name"] == name and n["role"] == "ControlType.Text"]
            return text["left"], text["right"]

        start, end = bounds(first)
        win.capture(720, "light", "rank-start")
        win.key(wc.VK_END)
        tail = win.focus("end of name", target, name)
        left, raw_right = bounds(tail)
        win.capture(720, "light", "rank-end")
        # When the text starts off the display, UIA can report the width
        # using another monitor's DPI. Reuse the unscrolled glyph span.
        right = left + (end - start)
        receipt["name_bounds"] = dict(initial=[start, end], end=[left, raw_right],
                                      suffix=right, row=[row["left"], row["right"]])
        require(left < start and row["left"] < right <= row["right"] < end, "Suffix still clipped")
        win.key(wc.VK_LEFT)
        require(bounds(win.focus("move back", target, name))[0] > left, "Left arrow did not scroll")
        win.key(wc.VK_RIGHT)
        require(bounds(win.focus("move forward", target, name))[0] == left, "Right arrow did not scroll")
        win.key(wc.VK_HOME)
        require(bounds(win.focus("home", target, name))[0] == start, "Home did not restore prefix")
        win.key(wc.VK_RETURN)
        if historical:
            win.focus("history is read-only", target, "3,028", title, name)
        else:
            win.see("keyboard applies exact long identifier", "Clear model · " + name, "2,860")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    cases = {"matrix": matrix, "granularity": granularity, "composition": composition, "keyboard": keyboard,
             "contrast": contrast, "first-screen": first_screen, "startup": startup, "retry": retry, "refresh": refresh, "zoom": zoom,
             "stale-custom": stale_range, "stale-rolling": stale_range,
             "rank-history": long_rank, "rank-model": long_rank}
    parser.add_argument("--case", choices=cases, required=True)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if status and (args.out / "receipt.json").is_file():
            print(json.loads((args.out / "receipt.json").read_bytes()).get("error"))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "DPI awareness")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), case=args.case)
    try:
        with TemporaryDirectory() as work:
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                cases[args.case](args, Path(work), receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = str(error)
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
