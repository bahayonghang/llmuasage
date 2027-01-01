"""Behavior evidence and local retry on a private desktop and disposable #98 copy."""
import argparse
from contextlib import closing, contextmanager
from decimal import Decimal
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

from PIL import Image
import win32con as wc
import win32gui as gui

from reading_window import ReadingWindow
from status_window import pixels
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save)


TOOL = "Read" + "项目工具-Model-" * 12 + "end"
MODEL = "Synthetic" + "模型-Report-" * 10 + "end"
RECORD_TABS = ("events-tab", "trend-tab", "calendar-tab")


def check_tab_label(frame, box, name):
    """Inspect glyphs only, excluding the focus outline and selection underline."""
    colors = frame.crop(box).convert("L").histogram()
    require(min(colors[0], colors[255]) >= 5, f"Missing tab text in {name} at {box}")
    return dict(box=box, black=colors[0], white=colors[255])


class BehaviorWindow(ReadingWindow):
    def capture(self, width, mode, panel=None, *, hovered_record=None):
        if not self.receipt["simulated_contrast"]:
            return super().capture(width, mode, panel)
        self.check()
        # The normal sampler expects Sky colors. The injected program must
        # actually render both extreme system colors on our private HWND.
        size = self.size()
        require(not self.interactive and size == self.pixels(width), "Wrong private sample")
        with pixels(self) as read:
            frame = Image.frombytes("RGB", size, read().tobytes(), "raw", "BGRX")
        light = frame.convert("L").histogram()
        require(min(light[0], light[255]) > 500 and (light[255] > light[0]) == (mode == "light"),
                "Not a two-color injected frame")
        path = self.out / f"{panel}-{mode}-{width}x800.png"
        require(not path.exists(), "Repeated contrast sample")
        frame.save(path)
        self.receipt["images"].append(dict(file=path.name, sha256=digest(path), client_px=size,
            foreground_clear=False, step_count=len(self.receipt["steps"])))
        if panel not in ("startup-inactive", "startup-unfocused", "startup-focus-only"):
            checked = {}
            for node in self.snapshot():
                match = (node["id"] in RECORD_TABS if hovered_record else
                         node["id"].startswith("behavior-tab-"))
                if not match:
                    continue
                x, y = gui.ScreenToClient(self.hwnd, (round(node["left"]), round(node["y"])))
                box = (x + 9, y - 9, x + round(node["width"]) - 9, y + 9)
                checked[node["id"]] = check_tab_label(frame, box, node["id"])
            if hovered_record:
                require(set(checked) == set(RECORD_TABS), "Missing records tab")
                # Check the padding separately. A missed mouse move can leave
                # unselected text readable on a neutral background.
                left, top, _, _ = checked[hovered_record]["box"]
                fill = frame.getpixel((left - 3, top + 9))
                require(fill == ((255,) * 3 if mode == "dark" else (0,) * 3), "No hover fill")
                self.receipt["images"][-1].update(hovered=hovered_record, fill=fill)
            else:
                require(len(checked) == 4, "Missing tab under simulated contrast")
            self.receipt["images"][-1]["tab_pixels"] = checked


@contextmanager
def opened(args, env, receipt, theme="dark", total="3,028"):
    with launch(args.exe, env) as pid:
        win = BehaviorWindow(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("Initial overview", total)
            win.private_input(args.desktop, theme, "auto")
            yield win
            win.close()


def evidence(db):
    """Two turns, one priced event split across two siblings, one missing tool record."""
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("""INSERT INTO usage_turn(turn_key, source, session_id, source_path_hash,
            project_hash, primary_model, started_at, category, has_edits, retries, one_shot,
            call_count, input_tokens, cache_read_tokens, cache_creation_tokens, output_tokens,
            reasoning_output_tokens, total_tokens, created_at)
            SELECT 'turn:' || event_key, source, session_id, 'fixture', project_hash, model,
            event_at, 'coding', 1, 0, 1, 1, input_tokens, cache_read_tokens, cache_creation_tokens,
            output_tokens, reasoning_output_tokens, total_tokens, event_at FROM usage_event
            WHERE event_key IN ('codex:exact','codex:tied:00:00')""")
        for kind in ("read", "edit"):
            conn.execute("""INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source,
                session_id, source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind,
                input_fingerprint, safe_preview, created_at)
                SELECT ?, 'turn:' || event_key, event_key, source, session_id, 'fixture', project_hash,
                model, event_at, ?, ?, 'fixture', 'sample.txt', event_at FROM usage_event
                WHERE event_key = 'codex:exact'""", (kind, kind, kind))
        conn.execute("UPDATE usage_tool_call SET tool_name=CAST(X'80' AS TEXT) WHERE tool_kind='read'")


def check_evidence(nodes):
    names = {n["name"] for n in nodes if not n["offscreen"]}
    require("优化建议 · 来源证据有限" in names,
            "Suggestions claim observed evidence despite failed tool read")
    require("活动分类 · 来源证据有限" in names and "工具明细读取失败" in " ".join(names),
            "Missing tool evidence warning beside observed activity")
    require(any("2 个回合" in name and "2 次请求" in name for name in names),
            "Activity sample basis missing")
    tabs = [n for n in nodes if n["id"].startswith("behavior-tab-")]
    require(len(tabs) == 4 and [n["id"] for n in tabs if n["selected"]] == ["behavior-tab-activity"],
            "Tabs missing stable accessible identity or active state")


def delay_tools(db):
    """Only loading tool names pays the recursive scan, on the disposable copy."""
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("ALTER TABLE usage_tool_call RENAME TO synthetic_tools")
        conn.execute("CREATE TABLE delay(iterations INTEGER)")
        conn.execute("INSERT INTO delay VALUES(6500000)")
        # Preserve the exact stored value (including invalid UTF-8). Compare and
        # suggestions query counts, so they can finish before the delayed read.
        fields = [row[1] for row in conn.execute("PRAGMA table_info(synthetic_tools)")]
        fields[fields.index("tool_name")] = """CASE WHEN (
            WITH RECURSIVE pause(x) AS (SELECT (SELECT iterations FROM delay)
                UNION ALL SELECT x - 1 FROM pause WHERE x > 0)
            SELECT min(x) FROM pause) = 0 THEN tool_name ELSE NULL END AS tool_name"""
        conn.execute("CREATE VIEW usage_tool_call AS SELECT " + ",".join(fields)
                     + " FROM synthetic_tools")


def commit_repair(db):
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("UPDATE delay SET iterations=0")
        conn.execute("UPDATE synthetic_tools SET tool_name=? WHERE tool_kind='read'", (TOOL,))
        for table in ("usage_bucket_30m", "usage_event"):
            conn.execute(f"UPDATE {table} SET model=? WHERE source='omp'", (MODEL,))
        for key in ("extra-edit-1", "extra-edit-2"):
            conn.execute("""INSERT INTO synthetic_tools(tool_call_key, turn_key, event_key, source,
                session_id, source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind,
                input_fingerprint, safe_preview, created_at)
                SELECT ?, 'turn:' || event_key, event_key, source, session_id, 'fixture', project_hash,
                model, event_at, 'edit', 'edit', 'fixture', 'sample.txt', event_at FROM usage_event
                WHERE event_key = 'codex:tied:00:00'""", (key,))


def selected(win, step, key, *required, contains=(), absent=()):
    nodes = win.see(step, *required, contains=contains, absent=absent)
    ids = [node["id"] for node in nodes if node["id"]]
    require(len(ids) == len(set(ids)), "Duplicate automation ID")
    tabs = [node for node in nodes if node["id"].startswith("behavior-tab-")]
    require(len(tabs) == 4 and [n["id"] for n in tabs if n["selected"]] == ["behavior-tab-" + key],
            f"Wrong tab in {step}")
    for node in tabs + [n for n in nodes if n["id"].startswith("retry-behavior")]:
        require(node["focusable"] and min(node["width"], node["height"]) * 96 / win.dpi >= 44,
                f"Missing focus or small target on {node['id']}")
    return nodes


def check_costs(nodes):
    # Match each share to the amount on the same line. Presence alone would
    # also accept a duplicate charge or a cost missing from one sibling.
    costs = [n for n in nodes if n["role"] == "ControlType.Text" and n["name"].startswith("$")]
    require(len(costs) == 3, "Unexpected number of attributed costs")
    total = Decimal(0)
    for key, expected in [("75.00%", "0.0625"), ("25.00%", "0.0625"), ("不适用", "0.25")]:
        share, = [n for n in nodes if n["name"] == key]
        amount, = [c for c in costs if c["x"] > share["x"] and abs(c["y"] - share["y"]) <= 1]
        value = Decimal(amount["name"].split()[0][1:])
        require(value == Decimal(expected), f"Wrong attributed cost for {key}")
        total += value
    require(total == Decimal("0.375"), "Sibling charges do not reconcile")


def check_position(nodes, tab, last, *, at_end):
    # Offscreen is unreliable for clipped GPUI children. Compare real bounds
    # to the scrolling pane, including the last row's tallest wrapped cell.
    pane, = [n for n in nodes if n["id"] == "behavior-detail"]
    first, = [n for n in nodes if n["id"] == "behavior-status"]
    tail = [n for n in nodes if n["name"] in last and n["role"] == "ControlType.Text"]
    require({n["name"] for n in tail} == set(last), "Missing report rows")
    require([n["id"] for n in nodes if n["focused"]] == ["behavior-tab-" + tab],
            "Scrolling moved keyboard focus")
    top = pane["y"] - pane["height"] / 2
    bottom = pane["y"] + pane["height"] / 2
    start = first["y"] - first["height"] / 2
    end = max(n["y"] + n["height"] / 2 for n in tail)
    if at_end:
        require(start < top and abs(end - bottom) <= 1 and
                all(n["y"] - n["height"] / 2 >= top - 1 for n in tail), "End did not reveal last row")
    else:
        require(abs(start - top) <= 1 and end > bottom, "Report did not start at top")


def check_scroll(win, tab, *last):
    check_position(win.receipt["steps"][-1]["uia"], tab, last, at_end=False)
    win.key(wc.VK_END)
    check_position(win.see("End of " + tab, *last), tab, last, at_end=True)
    win.capture(720, "light", "compare-end" if tab == "compare" else "large-end")
    win.key(wc.VK_HOME)
    check_position(win.see("Home of " + tab), tab, last, at_end=False)


def observe(win, action, feedback, final):
    """Separate a changed title/status bitmap from the slower UIA observer."""
    nodes = win.snapshot()
    key = "page" if action == "行为分析" else "behavior-status"
    node, = [n for n in nodes if n["id"] == key]
    x, y = gui.ScreenToClient(win.hwnd, (round(node["left"]), round(node["y"])))
    box = (x, y - 10, x + round(node["width"]), y + 10)
    with pixels(win) as read:
        before = read().crop(box).tobytes()
        start = perf_counter()
        win.post_click(action, nodes)
        while read().crop(box).tobytes() == before:
            require(perf_counter() - start < 3, "No visible response")
            sleep(.002)
        reading = dict(action=action, field=key, box=box,
                       bitmap_change_ms=round((perf_counter() - start) * 1000, 2))
    win.receipt.setdefault("uia_ms", []).append(reading)
    for label, expected in (("feedback", feedback), ("result", final)):
        while True:
            nodes = win.snapshot()
            elapsed = perf_counter() - start
            require(elapsed < 12, f"Timed out waiting for {expected}")
            if any(n["name"] == expected and not n["offscreen"] for n in nodes):
                reading[label] = round(elapsed * 1000, 2)
                win.receipt["steps"].append(dict(step=expected, uia=nodes))
                break
            sleep(.005)


def check_contrast(win, theme):
    """Measure the status text and supporting sheet only inside its UIA box."""
    nodes = win.receipt["steps"][-1]["uia"]
    node, = [n for n in nodes if n["id"] == "behavior-status"]
    left, top = gui.ScreenToClient(win.hwnd, (round(node["left"]), round(node["y"] - node["height"] / 2)))
    box = (left, top, left + round(node["width"]), top + round(node["height"]))
    shot = win.receipt["images"][-1]
    with Image.open(win.out / shot["file"]) as image:
        colors = {color: count for count, color in image.convert("RGB").crop(box).getcolors(65536)}
    if win.receipt["simulated_contrast"]:
        pair = ((255, 255, 255), (0, 0, 0))
        ink, paper = pair if theme == "dark" else pair[::-1]
    elif theme == "dark":
        ink, paper = (231, 237, 243), (36, 36, 36)
    else:
        ink, paper = (36, 48, 58), (255, 255, 255)
    require(colors.get(ink, 0) >= 5 and colors.get(paper, 0) >= 100,
            f"Missing {theme} ink or sheet within {box}: {sorted(colors.items(), key=lambda c: -c[1])[:5]}")

    def luminance(rgb):
        def linear(v):
            return v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4
        return sum(linear(c / 255) * w for c, w in zip(rgb, (.2126, .7152, .0722)))

    light, dark = sorted([luminance(ink), luminance(paper)], reverse=True)
    ratio = (light + .05) / (dark + .05)
    require(ratio >= 4.5, "Low status contrast")
    shot["status"] = dict(box=box, ink=ink, paper=paper, ink_pixels=colors[ink], ratio=ratio)


def exercise(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(range_preset="all", auto_refresh_ms=0, backdrop="solid",
                                          filter={"timezone": "UTC"}))
    evidence(db)
    receipt["fixture_sha256"] = digest(db)
    with opened(args, env, receipt) as win:
        delay_tools(db)
        observe(win, "行为分析", "工具使用 · 正在读取…", "工具使用 · 读取失败")
        nodes = win.see("Activity despite bad tool metadata", "工具使用 · 读取失败",
                        contains=["185 Token", "已计价记录 · 3 / 96"])
        win.capture(1280, "dark", "activity")
        check_contrast(win, "dark")
        require(any("数据版本" in n["name"] for n in nodes), "No version for retained activity")
        check_evidence(nodes)
        win.click("优化建议 · 来源证据有限")
        selected(win, "Successful peer", "suggestions", "数据版本 1",
                 contains=["只读分析"], absent=["A · 100 / 100"])
        win.click("模型比较 · 样本较少")
        selected(win, "Original comparison", "compare", contains=['=synthetic,"routed"'])
        win.click("工具使用 · 读取失败")
        selected(win, "Recoverable failure", "tools", "重试 · 工具使用", "数据版本 1")
        win.capture(1280, "dark", "failure")
        observe(win, "重试 · 工具使用", "工具使用 · 正在读取…", "重试 · 工具使用")
        selected(win, "Same version after local retry", "tools", "数据版本 1")
        win.focus("Retry returned to the selected tab", "behavior-tab-tools")
        for _ in range(3):
            win.key(wc.VK_TAB)
        win.focus("Keyboard retry", "retry-behavior")
        started = perf_counter()
        win.press(wc.VK_RETURN)
        selected(win, "Retry in flight", "tools", "正在读取…", "数据版本 1")
        win.capture(1280, "dark", "loading")
        commit_repair(db)
        receipt["commit_ms"] = round((perf_counter() - started) * 1000, 2)
        win.key(wc.VK_TAB)
        win.key(wc.VK_SPACE)
        selected(win, "Suggestions after new commit", "suggestions", "数据版本 2",
                 contains=["读取或搜索 1 次，编辑 3 次。"])
        receipt["new_suggestions_ms"] = round((perf_counter() - started) * 1000, 2)
        win.capture(1280, "dark", "suggestions")
        win.key(wc.VK_TAB)
        win.key(wc.VK_RETURN)
        selected(win, "Comparison after new commit", "compare", "数据版本 2",
                 contains=[MODEL], absent=['A · =synthetic,"routed"'])
        win.capture(1280, "dark", "compare")
        win.click("工具使用 · 来源证据有限")
        nodes = selected(win, "Attributed sibling cost", "tools", "数据版本 2", "75.00%", "25.00%",
                         contains=[TOOL], absent=["0.00%"])
        check_costs(nodes)
        win.capture(1280, "dark", "tools")
        win.layout(720)
        selected(win, "Narrow Chinese tools", "tools", "数据版本 2", contains=[TOOL])
        win.capture(720, "dark", "tools")
        win.layout(1280)
        win.ctrl("L")
        win.ctrl("T")
        selected(win, "English tools", "tools", "Report version 2", contains=[TOOL])
        win.capture(1280, "light", "tools")
        check_contrast(win, "light")
        win.layout(720)
        selected(win, "Narrow English tools", "tools", "Report version 2", contains=[TOOL])
        win.capture(720, "light", "tools")
        win.click("Compare · Low sample")
        selected(win, "Narrow comparison", "compare", contains=[MODEL, "fewer than 20 calls"])
        win.capture(720, "light", "compare")
        check_scroll(win, "compare", "Tools per turn", "Coding", "No edit evidence", "100.00% (1)")
        win.click("Today")
        selected(win, "Empty selection", "compare", "No data", "No data matches this selection.")
        win.capture(720, "light", "empty")
        # Start a slow re-read, replace its range and leave before it can publish.
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("UPDATE delay SET iterations=6500000")
        win.click("All")
        win.see("Leave during pending tools", "Tools · Loading…")
        win.click("Overview")
        win.see("Leave analysis while replacing scope", "3,028", absent=["Tools per turn"])
        win.click("Behavior analysis")
        win.see("Re-enter while tool query is pending", "Tools · Loading…")
        win.click("Today")
        selected(win, "New selection wins", "compare", "No data", "No data matches this selection.")
        sleep(1.4)
        selected(win, "No delayed report", "compare", "No data", absent=["Tools per turn", MODEL])


def limits(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(range_preset="all", auto_refresh_ms=0,
                                          filter={"model": "gpt-5", "timezone": "UTC"}))
    with opened(args, env, receipt, total="139") as win:
        win.layout(720)
        win.click("行为分析")
        selected(win, "No turns", "activity", "缺少回合记录", contains=["1 / 6"])
        win.capture(720, "dark", "no-turns")
        win.click("工具使用 · 来源证据有限")
        selected(win, "No tool details", "tools", "不适用", "未关联工具",
                 absent=["0.00%"], contains=["$0.125"])
        win.capture(720, "dark", "no-tools")
        win.key(wc.VK_TAB)
        win.key(wc.VK_SPACE)
        selected(win, "No recommendations", "suggestions", "缺少回合记录", absent=["A · 100 / 100"])
        win.key(wc.VK_TAB)
        win.key(wc.VK_RETURN)
        selected(win, "Only one model", "compare", "模型不足", contains=["至少需要两个模型"])
        win.capture(720, "dark", "one-model")
        # Every filtered event now has evidence, independently of turn capture.
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("""INSERT INTO usage_tool_call(tool_call_key, event_key, source, session_id,
                source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
                SELECT 'linked:' || event_key, event_key, source, session_id, 'fixture', project_hash,
                model, event_at, 'Search', 'search', event_at FROM usage_event WHERE model='gpt-5'""")
        win.click("刷新")
        win.see("All tools linked", "工具使用 · 已观测")
        win.click("工具使用 · 已观测")
        selected(win, "Observed calls", "tools", "搜索 · Search", "6", "100.00%", absent=["未关联工具"])
        win.capture(720, "dark", "observed")

    save(db.parent / "desktop.json", dict(range_preset="all", locale="en", theme="light",
         text_size=18, ui_scale=150, density="relaxed", filter={"timezone": "UTC"}))
    evidence(db)
    delay_tools(db)
    commit_repair(db)
    with opened(args, env, receipt, "light") as win:
        win.layout(720)
        win.click("Behavior analysis")
        selected(win, "Enlarged report", "activity", contains=["185 Token"])
        win.capture(720, "light", "large-activity")
        win.click("Tools · Limited source evidence")
        selected(win, "Enlarged tool name", "tools", contains=[TOOL])
        win.capture(720, "light", "large-tools")
        check_scroll(win, "tools", "No linked tool", "$0.25 · Partial")


def record_tabs(args, env, db, receipt):
    """Exercise the same selection control on the records page."""
    require(args.injected_contrast, "Provide a separate simulated build")
    save(db.parent / "desktop.json", dict(range_preset="all", auto_refresh_ms=0,
                                          filter={"timezone": "UTC"}))
    with opened(args, env, receipt) as win:
        win.click("用量记录")
        for theme, names in (("dark", ("事件明细", "趋势与排行", "活动日历")),
                             ("light", ("Events", "Trend and ranks", "Calendar"))):
            if theme == "light":
                win.ctrl("L")
                win.ctrl("T")
            win.see("Records " + theme, *names)
            for index in (1, 2, 0):
                target = RECORD_TABS[index]
                win.hover(target)
                win.capture(1280, theme, target + "-hover", hovered_record=target)
                win.click(names[index], [n for n in win.snapshot() if n["id"] == target])
                nodes = win.focus("Selected " + names[index], target, *names)
                selected_ids = [n["id"] for n in nodes if n["id"] in RECORD_TABS and n["selected"]]
                require(selected_ids == [target], "Wrong records tab")
                win.layout(720)
                win.hover(target)
                win.capture(720, theme, target + "-selected", hovered_record=target)
                win.layout(1280)


def coverage(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(range_preset="all", auto_refresh_ms=0,
                                          filter={"timezone": "UTC"}))
    evidence(db)
    with closing(sqlite3.connect(db)) as conn, conn:
        # Fifty real groups sort ahead of the missing-link bucket. Keep the
        # second turn without any calls. No suggestion detector should fire.
        conn.execute("UPDATE usage_tool_call SET tool_name=tool_call_key, tool_kind='other'")
        conn.execute("""WITH RECURSIVE names(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM names WHERE n<48)
            INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
                source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
            SELECT 'named:' || n, 'turn:' || event_key, event_key, source, session_id, 'fixture',
                project_hash, model, event_at, 'named-' || n, 'other', event_at
            FROM usage_event, names WHERE event_key='codex:exact'""")
    with opened(args, env, receipt) as win:
        # Delay only the pricing aggregate. Keep rowids for sibling attribution.
        with closing(sqlite3.connect(db)) as conn, conn:
            conn.execute("ALTER TABLE usage_event RENAME TO synthetic_events")
            fields = [row[1] for row in conn.execute("PRAGMA table_info(synthetic_events)")]
            fields[fields.index("pricing_status")] = """CASE WHEN (
                WITH RECURSIVE pause(x) AS (SELECT 2400000 UNION ALL SELECT x-1 FROM pause WHERE x>0)
                SELECT min(x) FROM pause) = 0 THEN pricing_status END AS pricing_status"""
            conn.execute("CREATE VIEW usage_event AS SELECT rowid AS rowid," + ",".join(fields)
                         + " FROM synthetic_events")

        def reading(label, ready, theme):
            nodes = win.see("Independent pricing read", label, ready)
            require(any(n["name"] == label and n["id"] == "behavior-coverage-loading"
                        and n["role"] == "ControlType.StatusBar" for n in nodes),
                    "No accessible pricing progress")
            win.capture(1280, theme, "reading-coverage")

        win.click("行为分析")
        reading("计价覆盖读取中", "工具使用 · 工具覆盖未知", "dark")
        win.see("Truncated tool report", "工具使用 · 工具覆盖未知", "已计价记录 · 3 / 96")
        win.click("优化建议 · 工具覆盖未知")
        selected(win, "No false perfect score", "suggestions", "已记录的行为未触发优化建议。",
                 absent=["A · 100 / 100", "预计节省 Token"], contains=["50 组"])
        win.capture(1280, "dark", "unknown")
        win.ctrl("L")
        win.ctrl("T")
        win.click("Tools · Tool coverage unknown")
        win.click("Refresh")
        reading("Reading pricing coverage", "Tools · Tool coverage unknown", "light")
        selected(win, "Capped tool report", "tools", "Priced records · 3 / 96",
                 contains=["50 linked calls", "50 groups"], absent=["No linked tool"])
        win.capture(1280, "light", "capped")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--limits", action="store_const", dest="exercise", const=limits)
    scenario.add_argument("--coverage", action="store_const", dest="exercise", const=coverage)
    scenario.add_argument("--record-tabs", action="store_const", dest="exercise", const=record_tabs)
    parser.set_defaults(exercise=exercise)
    parser.add_argument("--injected-contrast", action="store_true", help="Label a separate simulated build")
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
                   simulated_contrast=args.injected_contrast,
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                args.exercise(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        require(all(image["sha256"] == digest(args.out / image["file"])
                    for image in receipt["images"]), "Overwritten capture")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
