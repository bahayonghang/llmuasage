"""#109. Verify the same five records as the Rust query on an isolated desktop."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

from PIL import Image
import win32api
import win32con as wc
import win32gui as gui

from reading_window import ReadingWindow, visible
from shell_material import ratio
from status_window import pixels
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save)


SCENARIO = Path(__file__).resolve().parents[2] / "tests/query/fixtures/usage-analysis.sql"


class ContrastWindow(ReadingWindow):
    """The standard capture checks the normal Sky palette on every frame."""
    def capture(self, width, mode, panel=None):
        self.check()
        size = self.size()
        require(not self.interactive and size == self.pixels(width), "Unexpected private window size")
        with pixels(self) as read:
            frame = Image.frombytes("RGB", size, read().tobytes(), "raw", "BGRX")
        levels = frame.convert("L").histogram()
        require(min(levels[0], levels[255]) > 500 and (levels[255] > levels[0]) == (mode == "light"),
                "Expected a high contrast frame with both system colors")
        path = self.out / f"{panel}-{mode}-{width}x800.png"
        require(not path.exists(), "Repeated image name")
        frame.save(path)
        self.receipt["images"].append(dict(file=path.name, sha256=digest(path), client_px=size,
            foreground_clear=False, step_count=len(self.receipt["steps"])))


def check_buttons(win, nodes, *targets):
    """UIA still sees labels when reflow changes the hover fill before glyphs repaint."""
    if not win.receipt["simulated_contrast"]:
        return
    image = win.receipt["images"][-1]["file"]
    checks = win.receipt.setdefault("button_captions", {}).setdefault(image, {})
    with Image.open(win.out / image) as shot:
        frame = shot.convert("L")
        for key in targets:
            node, = [n for n in nodes if n["id"] == key]
            visible(nodes, key, "usage-analysis")
            left, top, right, bottom = bounds(win, node)
            y = (top + bottom) // 2
            # Exclude the focus outline, checkmark and disclosure arrow.
            x = left + (30 if key == "usage-other" else 9)
            box = x, y - 10, right - (9 if key == "usage-reset" else 27), y + 10
            levels = frame.crop(box).histogram()
            # ClearType can leave only four pure white pixels on a single "1".
            # Require both extremes and a larger area of strongly contrasting ink.
            dark, light = sum(levels[:40]), sum(levels[215:])
            checks[key] = dict(box=box, black=levels[0], white=levels[255], dark=dark, light=light)
            require(min(levels[0], levels[255]) >= (1 if key == "usage-limit" else 5)
                    and min(dark, light) >= 10, f"Missing caption on {key} in {image}")


def seed_copy(work, original, receipt):
    env, db = fixture(original, work)
    require(db.is_relative_to(work) and not db.samefile(original), "Expected an isolated copy")
    receipt["input_sha256"] = digest(db)
    receipt["scenario_sha256"] = digest(SCENARIO)
    with closing(sqlite3.connect(db)) as conn:
        conn.executescript(SCENARIO.read_text(encoding="utf-8"))
        check = conn.execute("""SELECT count(*), sum(total_tokens) FROM usage_event
            WHERE event_at >= '2026-05-31' AND event_at < '2026-06-02'""").fetchone()
        require(check == (5, 74), "Unexpected records in the test window")
    receipt["fixture_sha256"] = digest(db)
    return env, db


def bounds(win, node):
    start = round(node["left"]), round(node["y"] - node["height"] / 2)
    left, top = gui.ScreenToClient(win.hwnd, start)
    return left, top, left + round(node["width"]), top + round(node["height"])


def focused_edges(win, row, selected_frame):
    """A selected light-theme row must retain a top and bottom focus edge."""
    color = (0, 0, 0) if win.receipt["simulated_contrast"] else (31, 108, 176)
    with Image.open(win.out / selected_frame) as frame:
        region = frame.convert("RGB").crop(bounds(win, row))
    pixels = region.load()
    coverage = [max(sum(pixels[x, y] == color for x in range(region.width))
                    for y in range(start, start + 3)) / region.width
                for start in (0, region.height - 3)]
    win.receipt["focus_edges"] = coverage
    # High contrast uses a dashed border. An underline alone is insufficient.
    require(min(coverage) >= .2, "Missing top or bottom focus edge on selected row")


def measure_total(win, theme, nodes):
    """Require actual digits on the reading sheet inside the UIA bounds."""
    visible(nodes, "usage-total", "usage-analysis")
    node, = [n for n in nodes if n["id"] == "usage-total"]
    box = bounds(win, node)
    with Image.open(win.out / win.receipt["images"][-1]["file"]) as frame:
        colors = {color: count for count, color in frame.convert("RGB").crop(box).getcolors(65536)}
    if win.receipt["simulated_contrast"]:
        pair = ((255, 255, 255), (0, 0, 0))
        ink, paper = pair if theme == "dark" else pair[::-1]
    elif theme == "dark":
        ink, paper = (231, 237, 243), (36, 36, 36)
    else:
        ink, paper = (36, 48, 58), (255, 255, 255)
    require(colors.get(ink, 0) >= 5 and colors.get(paper, 0) >= 100, "Expected visible digits and sheet")

    contrast = ratio(ink, paper)
    win.receipt["total_contrast"] = dict(box=box, ink=ink, paper=paper, ratio=round(contrast, 2))
    require(contrast >= 4.5, "Insufficient contrast for the numeric reading")


def observe(win, current, target, expected_total):
    """Observe only the metric control's bitmap, then require the correct result via UIA."""
    win.click("指标 · " + current)
    nodes = win.see("select " + target, target)
    field, = [n for n in nodes if n["name"] == "指标 · " + current]
    x, y = gui.ScreenToClient(win.hwnd, (round(field["left"]), round(field["y"])))
    box = (x + 5, y - 10, x + round(field["width"]) - 20, y + 10)
    with pixels(win) as read:
        before = read().crop(box).tobytes()
        start = perf_counter()
        win.post_click(target, nodes)
        while read().crop(box).tobytes() == before:
            require(perf_counter() - start < 4, "Metric did not change")
            sleep(.002)
        feedback = (perf_counter() - start) * 1000
    while True:
        current_nodes = win.snapshot()
        labels = [n["name"] for n in current_nodes if not n["offscreen"]]
        elapsed = perf_counter() - start
        require(elapsed < 10, "Metric result missing")
        label = "总计 · " + target
        if label in labels and labels[labels.index(label) + 1:][:1] == [expected_total]:
            break
        sleep(.005)
    win.receipt.setdefault("timing", []).append(dict(target=target, expected=expected_total,
        feedback_ms=round(feedback, 3), result_uia_ms=round(elapsed * 1000, 3), region=box))


def timing(win, samples):
    win.click("分组 · 来源")
    win.click("模型")
    win.see("timing initial", "分组 · 模型", contains=["$0.375"])
    current = "归因费用 · USD"
    for _ in range(samples):
        observe(win, current, "调用次数", "5")
        observe(win, "调用次数", "Token 总量", "74")
        current = "Token 总量"
    win.see("last timed query", "总计 · Token 总量", "74", contains=["beta · 30"])
    win.capture(1280, "dark", "timing")


def control_frame(win, nodes, *keys):
    """Keep only the UIA targets. A repaint elsewhere cannot prove local feedback."""
    shot = win.receipt["images"][-1]
    boxes = shot["control_boxes"] = {}
    with Image.open(win.out / shot["file"]) as frame:
        for key in keys:
            visible(nodes, key, "usage-analysis")
            node, = [n for n in nodes if n["id"] == key]
            boxes[key] = bounds(win, node)
        return {key: (box, frame.crop(box).convert("RGB")) for key, box in boxes.items()}


def check_feedback(win, before, after, key, state, *, pointer=False):
    """Compare the same control at the same location, ignoring text and corner rounding."""
    box, first = before[key]
    require(box == after[key][0], f"{key} moved during {state}")
    second = after[key][1]
    a, b = first.load(), second.load()
    scale = win.dpi / 96
    margin = round(12 * scale)
    xs = range(margin, first.width - margin)
    edge = round(3 * scale)
    # A press must add a cue inside the outline, even when it also moves focus.
    bands = ([range(first.height - round(10 * scale), first.height - edge)] if pointer else
             [range(edge), range(first.height - edge, first.height)])
    coverage = [max(sum(a[x, y] != b[x, y] and ratio(a[x, y], b[x, y]) >= 3 for x in xs)
                    for y in rows) / len(xs) for rows in bands]
    win.receipt.setdefault("control_feedback", []).append(
        dict(key=key, state=state, box=box, contrast_3_coverage=coverage))
    require(min(coverage) >= .2, f"{key}: no distinct {state} cue ({coverage})")


def tab_pair(win, nodes, width, theme, left, right, *, reverse=False):
    """Tab both ways without moving the pointer or changing the selection."""
    keys = (left, right)
    focused = right if reverse else left
    require([n["id"] for n in nodes if n["focused"]] == [focused], f"Expected focus on {focused}")
    previous = control_frame(win, nodes, *keys)
    names = [n["name"] for n in nodes if n["id"] in keys]
    for target in (keys if reverse else reversed(keys)):
        if target == left:
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.key(wc.VK_TAB)
            step = "shift-tab"
        else:
            win.key(wc.VK_TAB)
            step = "tab"
        nodes = win.focus(step, target, *names)
        win.capture(width, theme, f"{step}-{target}")
        current = control_frame(win, nodes, *keys)
        for key in keys:
            check_feedback(win, previous, current, key, step)
        previous = current


def controls(win):
    frames = {}
    toolbar = ("usage-reset", "usage-other", "usage-filters")

    def inspect(step, label):
        nodes = win.see(step, label)
        win.capture(1280, "dark", step)
        check_buttons(win, nodes, "usage-reset", "usage-other", "usage-limit", "usage-filters")
        frames[step] = control_frame(win, nodes, *toolbar)
        require(not any((n["name"] or "").strip() == "✓" for n in nodes),
                f"Standalone checkmark in UIA: {step}")
        return nodes

    on, off = "包含其他 · 开", "包含其他 · 关"
    win.hover("usage-reset")
    inspect("reset-hover", on)
    win.hover("usage-other")
    nodes = inspect("selected-hover", on)
    toggle, = [n for n in nodes if n["id"] == "usage-other"]
    x, y = gui.ScreenToClient(win.hwnd, (round(toggle["x"]), round(toggle["y"])))
    w, h = win.size()
    require(win.owned() and not win.interactive and 0 <= x < w and 0 <= y < h,
            "Expected the private application toggle")
    pos = win32api.MAKELONG(x, y)
    gui.PostMessage(win.hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, pos)
    try:
        sleep(.2)
        pressed = inspect("selected-pressed", on)
        require([n["id"] for n in pressed if n["focused"]] == ["usage-other"],
                "Mouse down did not reach Include Other")
    finally:
        if win.owned():
            gui.PostMessage(win.hwnd, wc.WM_LBUTTONUP, 0, pos)
    win.focus("mouse toggled once", "usage-other", off)
    win.hover("usage-other")
    inspect("unselected-hover", off)
    win.key(wc.VK_SPACE)
    win.focus("space toggled once", "usage-other", on)
    # Compare press and keyboard with identical selection, focus and pointer location.
    inspect("selected-keyboard", on)
    win.hover("usage-total")
    inspect("selected-focus", on)
    # Space suppresses pointer feedback until a real change of position.
    win.hover("usage-other")
    nodes = inspect("focused-hover", on)
    tab_pair(win, nodes, 1280, "dark", "usage-other", "usage-filters")
    for key in toolbar:
        require(len({frame[key][0] for frame in frames.values()}) == 1, f"{key} changed geometry")
    for key in ("usage-reset", "usage-other"):
        check_feedback(win, frames["reset-hover"], frames["selected-hover"], key, "hover", pointer=True)
    check_feedback(win, frames["selected-keyboard"], frames["selected-pressed"],
                   "usage-other", "press", pointer=True)
    check_feedback(win, frames["focused-hover"], frames["selected-focus"],
                   "usage-other", "hover while focused", pointer=True)
    check_feedback(win, frames["focused-hover"], frames["selected-pressed"],
                   "usage-other", "press while hovered", pointer=True)
    # The leading tick, not a colour inversion or the accessible name, signals selection.
    scale = win.dpi / 96
    for step in ("selected-hover", "selected-pressed", "selected-keyboard", "unselected-hover"):
        _, crop = frames[step]["usage-other"]
        y = crop.height // 2
        paper = crop.getpixel((round(6 * scale), y))
        tick = crop.crop((round(8 * scale), y - round(8 * scale),
                          round(22 * scale), y + round(8 * scale)))
        count = sum(n for n, color in tick.getcolors(65536) if ratio(color, paper) >= 3)
        win.receipt.setdefault("checkmark_pixels", {})[step] = count
        require((count >= 5) == (step != "unselected-hover"), f"Wrong checkmark in {step}")
    win.key(wc.VK_RETURN)
    win.focus("enter toggled once", "usage-other", off)
    win.click(off)
    win.focus("restored", "usage-other", on)


def tools(win):
    win.click("分组 · 来源")
    win.click("项目")
    nodes = win.see("free unpriced and partial", contains=["free · $0.00", "unknown · 未计价",
                                                          "partial · $0.375 · 部分计价"])
    win.capture(1280, "dark", "pricing")
    tab_pair(win, nodes, 1280, "dark", "usage-metric", "usage-group", reverse=True)
    win.click("分组 · 项目")
    win.click("工具名")
    win.see("known shares", contains=["Read · $0.1875", "Edit · $0.1875", "已计价 2 / 5"])
    win.click("指标 · 归因费用 · USD")
    win.click("轮次")
    win.see("turns do not double count", "总计 · 轮次", "4", contains=["不能相加"])
    win.click("粒度 · 按日")
    win.click("按月")
    win.see("two months", "时间序列 · 按月", contains=["2026-05", "2026-06"])
    win.click("分组 · 工具名")
    win.click("Token 类型")
    win.see("incompatible combination", "改用 Token 总量", absent=["总计 · 轮次"])
    win.click("改用 Token 总量")
    win.focus("return from repair", "usage-metric", "总计 · Token 总量", "74")
    win.click("本页筛选 · 0")
    win.click("Token 类型 · 全部")
    win.click("输出")
    win.see("only output", "本页筛选 · 1", "0", contains=["输出 · 0"])
    win.click("清除本页筛选")
    win.click("会话 ID · 全部")
    win.enter("not-present")
    win.key(wc.VK_RETURN)
    win.see("empty", contains=["没有符合这些条件"], absent=["总计 · Token 总量"])
    win.click("清除本页筛选")
    win.see("restored", "总计 · Token 总量", "74")


def narrow(win):
    win.layout(720)
    win.see("narrow controls", "Page filters · 0", "Metric · Attributed cost · USD")
    win.capture(720, "light", "controls")
    win.click("Group by · Source")
    win.key(wc.VK_DOWN)
    win.key(wc.VK_RETURN)
    win.focus("group chosen", "usage-group", "Group by · Model")
    win.click("Rank limit · 8")
    win.ctrl("A")
    win.enter("0")
    win.key(wc.VK_RETURN)
    win.see("invalid draft", "Enter a whole number from 1 to 50.", "Rank limit · 8")
    win.key(wc.VK_ESCAPE)
    win.focus("dismiss limit", "usage-limit", "Rank limit · 8")
    win.click("Metric · Attributed cost · USD")
    win.key(wc.VK_END)
    win.key(wc.VK_RETURN)
    win.focus("token amount", "usage-metric", "Total · Total tokens", "74")
    win.tab_to("usage-point-0", "usage-analysis")
    win.key(wc.VK_SPACE)
    nodes = win.see("selected point", contains=["Selected · Total tokens", "2026-05-31 · alpha · 11"])
    require([n["id"] for n in nodes if n["id"].startswith("usage-point-") and n["selected"]]
            == ["usage-point-0"], "Selection disagrees with visible reading")
    win.capture(720, "light", "point")
    win.tab_to("usage-rank-0", "usage-analysis")
    win.key(wc.VK_RETURN)
    win.see("selected rank", contains=["beta · 30", "Selected · Total tokens"])
    win.capture(720, "light", "rank")


LONG_MODEL = "混合-" + "W12" * 14 + "-long-model-end"


def extend_copy(db):
    with closing(sqlite3.connect(db)) as conn, conn:
        for index, amount in enumerate([2**53 + 1, *range(9, 17)]):
            model = "label-" + str(index) if index else LONG_MODEL
            conn.execute("""INSERT INTO usage_event (event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens, output_tokens,
                reasoning_output_tokens, total_tokens, session_id, pricing_status, created_at)
                VALUES (?, 'codex', ?, '2026-06-01T00:05:00Z', '2026-06-01T00:00:00Z',
                        ?,0,0,0,0,?, 'label', 'unpriced', '2026-06-01T00:05:00Z')""",
                (f"analysis:label-{index}", model, amount, amount))
        conn.execute("""INSERT INTO usage_bucket_30m (source,model,hour_start,input_tokens,
            cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,event_count,pricing_status,updated_at)
            SELECT source,model,hour_start,input_tokens,0,0,0,0,total_tokens,1,pricing_status,created_at
            FROM usage_event WHERE event_key LIKE 'analysis:label-%'""")


def verify_labels(win):
    win.layout(720)
    win.click("Group by · Source")
    win.click("Model")
    win.click("Metric · Attributed cost · USD")
    win.click("Total tokens")
    expected = "9,007,199,254,740,993"
    nodes = win.see("exact total, tick and legend", "9,007,199,254,741,167",
                    "Scale · 0 → " + expected, contains=[LONG_MODEL + " · " + expected])
    for section in ("usage-rank-", "usage-point-"):
        require(len([n for n in nodes if n["id"].startswith(section)]) == 8,
                "Unexpected hidden page materialization")
    win.capture(720, "light", "precision")
    measure_total(win, "light", nodes)
    check_buttons(win, nodes, "usage-limit", "usage-other", "usage-reset", "usage-filters")
    tab_pair(win, nodes, 720, "light", "usage-metric", "usage-group")
    win.tab_to("usage-page-1", "usage-analysis")
    win.key(wc.VK_RETURN)
    nodes = win.focus("next series", "usage-point-8", "2 / 2")
    visible(nodes, "usage-point-8", "usage-analysis")
    win.tab_to("usage-rank-0", "usage-analysis")
    win.key(wc.VK_SPACE)
    nodes = win.see("long selected label", contains=[LONG_MODEL, "Selected · Total tokens"])
    win.capture(720, "light", "label")
    row, = [n for n in nodes if n["id"] == "usage-rank-0"]
    require(row["focused"] and row["selected"], "Selection did not retain focus")
    selected_frame = win.receipt["images"][-1]["file"]
    expanded = nodes
    win.key(wc.VK_PRIOR)
    moved = win.focus("free scroll after expansion", "usage-rank-0")
    require(next(n for n in moved if n["id"] == row["id"])["y"] > row["y"] + 50,
            "The selected row prevented keyboard scrolling")
    win.key(wc.VK_NEXT)
    win.focus("return to detail", "usage-rank-0")
    win.click("Ranking · Next")
    nodes = win.focus("next rank", "usage-rank-8", "Ranking · Previous")
    visible(nodes, "usage-rank-8", "usage-analysis")
    require(not any(n["selected"] for n in nodes if n["id"].startswith("usage-rank-")),
            "Old selection leaked into next page")
    win.capture(720, "light", "pager")
    win.click("Ranking · Previous")
    nodes = win.focus("back to first rank", "usage-rank-0", "Ranking · Next")
    win.capture(720, "light", "first-rank")
    # The same focus handle can cover taller rows after an expansion or page change.
    for frame in [nodes, expanded]:
        visible(frame, "usage-rank-0", "usage-analysis")
    focused_edges(win, row, selected_frame)


def verify_empty_clear(win):
    win.click("Group by · Source")
    win.click("Model")
    win.click("Metric · Attributed cost · USD")
    win.click("Total tokens")
    win.see("models across two pages", "Ranking · Next", "9,007,199,254,741,167")
    win.tab_to("usage-page-3", "usage-analysis")
    win.key(wc.VK_RETURN)
    win.focus("next rank", "usage-rank-8", "Ranking · Previous")
    win.key(wc.VK_SPACE)
    win.see("selected second page", contains=["Selected · Total tokens"])
    for _ in range(5):
        win.key(wc.VK_PRIOR)
    win.click("Page filters · 0")
    for name, field in (("Session ID", "session"), ("Tool name", "tool")):
        win.click(name + " · All")
        win.click("Clear")
        nodes = win.focus("clear empty " + field, "usage-" + field, "Page filters · 0")
        selected = [n["id"] for n in nodes if n["id"].startswith("usage-rank-") and n["selected"]]
        require(selected == ["usage-rank-8"], f"Clearing empty {field} lost selected page and rank")
    win.capture(1280, "light", "empty-clear")
    win.click("Session ID · All")
    win.enter("tail")
    win.key(wc.VK_RETURN)
    win.see("restrict to tail", "Session ID · tail", "Page filters · 1", "36")
    win.click("Session ID · tail")
    win.click("Clear")
    nodes = win.focus("clear an active condition", "usage-session",
                      "Page filters · 0", "9,007,199,254,741,167", "Ranking · Next")
    require(not any(n["selected"] for n in nodes if n["id"].startswith("usage-rank-")),
            "Changed session filter preserved a stale selection")


def verify_shares(win, siblings):
    win.click("Group by · Source")
    win.click("Tool name")
    win.click("Metric · Attributed cost · USD")
    win.click("Total tokens")
    win.click("Rank limit · 8")
    win.ctrl("A")
    win.enter("1")
    win.key(wc.VK_RETURN)
    win.click("Page filters · 0")
    win.click("Include non-tool · On")
    win.click("Page filters · 1")
    both = "15" if siblings else "9,007,199,254,740,993"
    share = "15" if siblings else "4,503,599,627,370,496.5"
    first = "Read" if siblings else "Edit"
    nodes = win.see("tool shares", "Total · Total tokens", "Rank limit · 1")
    require(any(n["id"] == "usage-total" and n["name"] == both for n in nodes),
            "Incorrect tool total")
    # AccessKit Text nodes do not retain AutomationId. Check each 1280-wide
    # column against its own plot, even when both captions are identical.
    for plot in ("usage-plot-0", "usage-plot-1"):
        column, = [n for n in nodes if n["id"] == plot]
        require(any(column["left"] <= n["x"] < column["right"]
                    and n["name"] == "Scale · 0 → " + share for n in nodes),
                "Incorrect peak for " + plot)
    for key in ([first] if siblings else [first, "Other"]):
        for section in ("usage-point-", "usage-rank-"):
            require(any(n["id"].startswith(section) and f" · {key} · {share} · " in n["name"]
                        for n in nodes), "Incorrect share for " + key)
    win.tab_to("usage-rank-0" if siblings else "usage-rank-1", "usage-analysis")
    win.key(wc.VK_SPACE)
    win.see("selected tool share", contains=["Selected · Total tokens"])
    win.capture(1280, "light", "shares")
    if not siblings:
        for _ in range(4):
            win.key(wc.VK_PRIOR)
        win.click("Page filters · 1")
        win.click("Tool name · All")
        win.enter("Read")
        win.key(wc.VK_RETURN)
        nodes = win.see("selected tool keeps both siblings in divisor", "Page filters · 2",
                        share, contains=["Read · " + share])
        require(any(n["id"] == "usage-total" and n["name"] == share for n in nodes),
                "Sibling filtering changed the divisor")
        win.capture(1280, "light", "half")


def verify_attributed(win):
    win.click("Group by · Source")
    win.click("Tool name")
    win.click("Metric · Attributed cost · USD")
    win.click("Total tokens")
    exact = "9,007,199,254,741,023"
    win.see("mixed token amounts", "9,007,199,254,741,034", "Scale · 0 → " + exact,
            contains=["Non-tool · " + exact, "2026-06-01 · Non-tool · " + exact,
                      "Read · 5.5", "2026-05-31 · Read · 5.5"])
    win.tab_to("usage-rank-0", "usage-analysis")
    win.key(wc.VK_SPACE)
    win.see("mixed token rank", contains=["Selected · Total tokens", "Non-tool · " + exact])
    win.capture(1280, "light", "mixed-tokens")


def verify_reconciliation(win):
    win.click("Group by · Source")
    win.click("Session")
    win.click("Metric · Attributed cost · USD")
    win.click("Total tokens")
    win.see("source session IDs", "74", contains=["codex:tail · 36", "codex:shared · 24",
                                                "claude:shared · 14"])
    win.capture(1280, "light", "sessions")
    win.click("Group by · Session")
    win.click("Model")
    win.click("Metric · Total tokens")
    win.click("Attributed cost · USD")
    win.click("Rank limit · 8")
    win.ctrl("A")
    win.enter("1")
    win.key(wc.VK_RETURN)
    win.see("other contains one known price", "Rank limit · 1", contains=["Other · $0.01"])
    win.tab_to("usage-rank-1", "usage-analysis")
    win.key(wc.VK_SPACE)
    win.see("other exact selected value", "Selected · Attributed cost · USD · Priced 1/3 · $0.01")
    win.capture(1280, "light", "other")


def delay(db):
    # Add latency to tool labels on this temporary database only.
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("ALTER TABLE usage_tool_call RENAME TO fixture_tools")
        fields = [row[1] for row in conn.execute("PRAGMA table_info(fixture_tools)")]
        fields[fields.index("tool_name")] = """CASE WHEN (
            WITH RECURSIVE wait(x) AS (SELECT 8000000 UNION ALL SELECT x-1 FROM wait WHERE x>0)
            SELECT min(x) FROM wait) = 0 THEN tool_name END AS tool_name"""
        conn.execute("CREATE VIEW usage_tool_call AS SELECT " + ",".join(fields) + " FROM fixture_tools")


def late(win, db):
    win.click("分组 · 来源")
    win.click("工具名")
    win.see("old dimension in flight", "正在读取用量…", absent=["总计 · 归因费用 · USD"])
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("""INSERT INTO usage_event (event_key, source, model, event_at, hour_start,
            input_tokens, cache_creation_tokens, cache_read_tokens, output_tokens,
            reasoning_output_tokens, total_tokens, session_id, pricing_status,
            cost_with_cache_usd, created_at)
            VALUES ('analysis:late','codex','fresh','2026-06-01T00:04:00Z','2026-06-01T00:00:00Z',
                    6,0,0,0,0,6,'fresh','static',1.0,'2026-06-01T00:04:00Z')""")
        conn.execute("""INSERT INTO usage_bucket_30m (source,model,hour_start,input_tokens,
            cache_creation_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,event_count,pricing_status,cost_with_cache_usd,updated_at)
            VALUES ('codex','fresh','2026-06-01T00:00:00Z',6,0,0,0,0,6,1,'static',1.0,
                    '2026-06-01T00:04:00Z')""")
    win.click("分组 · 工具名")
    win.click("模型")
    win.see("new dimension and write", "分组 · 模型", contains=["fresh · $1.00", "$1.375"])
    sleep(5.5)
    win.see("late read cannot replace latest", "分组 · 模型", contains=["fresh · $1.00", "$1.375"],
            absent=["分组 · 工具名", "正在读取用量…"])
    win.capture(1280, "dark", "post-write")
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("UPDATE usage_event SET model=CAST(X'80' AS TEXT) WHERE event_key='analysis:late'")
    # A redundant selection should not reissue SQL against the damaged copy.
    win.click("分组 · 模型")
    win.click("模型")
    win.see("same selection keeps its series", "分组 · 模型",
            contains=["fresh · $1.00", "$1.375"], absent=["重试", "正在读取用量…"])
    win.click("刷新")
    win.see("unreadable model", "重试", absent=["总计 · 归因费用 · USD"])
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute("UPDATE usage_event SET model='fresh' WHERE event_key='analysis:late'")
    win.click("重试")
    win.see("retry latest", "分组 · 模型", contains=["fresh · $1.00", "$1.375"])
    win.focus("retry returns to metric", "usage-metric")


def sessions(args, env, db, receipt):
    if args.case in ("tools", "late", "attributed", "halves", "siblings"):
        facts = SCENARIO.with_name("usage-analysis-tools.sql")
        receipt["tools_sha256"] = digest(facts)
        with closing(sqlite3.connect(db)) as conn:
            conn.executescript(facts.read_text(encoding="utf-8"))
        if args.case == "late":
            delay(db)
    total = "74"
    if args.case == "siblings":
        facts = SCENARIO.with_name("usage-analysis-siblings.sql")
        receipt["siblings_sha256"] = digest(facts)
        with closing(sqlite3.connect(db)) as conn:
            conn.executescript(facts.read_text(encoding="utf-8"))
        total = "78"
    if args.case == "halves":
        with closing(sqlite3.connect(db)) as conn, conn:
            for table in ("usage_event", "usage_bucket_30m"):
                conn.execute(f"UPDATE {table} SET input_tokens=?, total_tokens=? "
                             "WHERE model='alpha' AND source='codex'", (2**53 + 1, 2**53 + 1))
        total = "9,007,199,254,741,056"
    if args.case in ("labels", "clear"):
        extend_copy(db)
        total = "9,007,199,254,741,167"
    if args.case in ("attributed", "reconcile"):
        with closing(sqlite3.connect(db)) as conn, conn:
            for table in ("usage_event", "usage_bucket_30m"):
                if args.case == "attributed":
                    total = "9,007,199,254,741,048"
                    conn.execute(f"UPDATE {table} SET total_tokens=?,input_tokens=? WHERE model='gamma'",
                                 (2**53 + 1, 2**53 + 1))
                else:
                    conn.execute(f"UPDATE {table} SET pricing_status='static',cost_with_cache_usd=0.01,"
                                 "cost_without_cache_usd=0.01 WHERE model='gamma'")
    receipt["fixture_sha256"] = digest(db)
    english = args.case in ("narrow", "labels", "clear", "attributed", "reconcile", "halves", "siblings")
    theme = "light" if english else "dark"
    save(db.parent / "desktop.json", dict(
        theme=theme, locale="en" if english else "zh", backdrop="solid", range_preset="custom", auto_refresh_ms=0,
        filter=dict(timezone="UTC", since="2026-05-31", until="2026-06-01")))
    with launch(args.exe, env) as pid:
        window_type = ContrastWindow if args.simulated_contrast else ReadingWindow
        win = window_type(pid, env, args.out, receipt)
        with win.observer():
            win.layout(1280)
            name = "Usage analysis" if english else "用量分析"
            win.see("initial range", name, total)
            win.private_input(args.desktop, theme, "solid")
            win.click(name)
            if english:
                {"labels": verify_labels, "narrow": narrow, "clear": verify_empty_clear,
                 "halves": lambda w: verify_shares(w, False), "siblings": lambda w: verify_shares(w, True),
                 "attributed": verify_attributed, "reconcile": verify_reconciliation}[args.case](win)
                return win.close()
            win.see("known cost and price coverage", "指标 · 归因费用 · USD", "分组 · 来源",
                    contains=["$0.375", "已计价 2 / 5"])
            if args.case != "sessions":
                if args.case == "controls":
                    controls(win)
                elif args.case == "tools":
                    tools(win)
                elif args.case == "late":
                    late(win, db)
                else:
                    timing(win, args.samples)
                return win.close()
            win.click("分组 · 来源")
            win.see("all grouping choices", "模型", "Token 类型")
            win.click("模型")
            win.see("model costs", "分组 · 模型", "排行条数 · 8", contains=["$0.375"])
            win.click("排行条数 · 8")
            win.see("rank limit", "应用")
            win.ctrl("A")
            win.enter("1")
            win.key(wc.VK_RETURN)
            win.see("top model cost with Other", "排行条数 · 1", "包含其他 · 开",
                    contains=["alpha · $0.375", "其他 · 未计价"])
            win.click("包含其他 · 开")
            win.see("hide unknown amounts", "包含其他 · 关", contains=["alpha · $0.375"])
            win.click("指标 · 归因费用 · USD")
            win.click("调用次数")
            win.see("calls without Other", "总计 · 调用次数", "5", contains=["alpha · 2"])
            win.click("包含其他 · 关")
            win.see("calls with Other", "总计 · 调用次数", "5", contains=["其他 · 3"])
            win.click("粒度 · 按日")
            win.click("按周")
            win.see("Monday boundary", "时间序列 · 按周", contains=["2026-21 · alpha · 1",
                    "2026-22 · alpha · 1", "2026-22 · 其他 · 3"])
            win.click("指标 · 调用次数")
            win.click("Token 总量")
            win.see("tokens with Other", "总计 · Token 总量", "74",
                    contains=["beta · 30", "其他 · 44", "2026-21 · 其他 · 11"])
            win.click("包含其他 · 开")
            win.click("粒度 · 按周")
            win.click("总计")
            win.see("tokens without Other", "总计 · Token 总量", "74",
                    contains=["beta · 30", "总计不含序列"])
            win.click("包含其他 · 关")
            win.click("粒度 · 总计")
            win.click("按日")
            win.click("指标 · Token 总量")
            nodes = win.see("select distinct sessions", "会话数")
            start = perf_counter()
            win.post_click("会话数", nodes)
            result = win.see("session response", "指标 · 会话数", "总计 · 会话数")
            receipt["uia_result_ms"] = round((perf_counter() - start) * 1_000, 3)
            win.capture(1280, "dark", "sessions")
            measure_total(win, "dark", result)
            check_buttons(win, result, "usage-reset", "usage-other", "usage-limit", "usage-filters")
            tab_pair(win, result, 1280, "dark", "usage-metric", "usage-group")
            labels = [n["name"] for n in result if not n["offscreen"]]
            at = labels.index("总计 · 会话数")
            require(labels[at + 1] == "3", f"Expected 3 distinct sessions, saw {labels[at + 1]}")
            win.see("overlap across groups", contains=["alpha · 2", "其他 · 2", "不能相加"])
            win.click("包含其他 · 开")
            win.see("hide Other without changing the range", "包含其他 · 关",
                    "总计 · 会话数", "3", contains=["alpha · 2"])
            win.click("本页筛选 · 0")
            win.see("five dedicated filters", "会话 ID · 全部", "工具名 · 全部",
                    "工具类别 · 全部", "Token 类型 · 全部", "包含非工具项 · 开")
            win.click("会话 ID · 全部")
            win.enter("tail")
            win.key(wc.VK_RETURN)
            win.see("session applies only here", "本页筛选 · 1", "会话 ID · tail",
                    "总计 · 会话数", "1", contains=["beta · 1"])
            win.click("清除本页筛选")
            win.see("keep scope and group on clear", "本页筛选 · 0", "分组 · 模型", "3",
                    contains=["2026-05-31 → 2026-06-01", "UTC"])
            win.click("分组 · 模型")
            win.click("工具名")
            win.see("without tool evidence", contains=["缺少工具归因明细"], absent=["总计 · 会话数"])
            win.click("重置分析")
            win.focus("restore default analysis", "usage-metric", "分组 · 来源", "粒度 · 按日",
                      "排行条数 · 8", "包含其他 · 开", "本页筛选 · 0", "指标 · 归因费用 · USD")
            win.click("总览")
            win.see("overview unchanged", "74", "3", contains=["2026-05-31 → 2026-06-01"])
            win.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", choices=("sessions", "tools", "late", "narrow", "labels", "controls",
                                         "timing", "clear", "attributed", "reconcile", "halves", "siblings"),
                        default="sessions")
    parser.add_argument("--simulated-contrast", action="store_true")
    parser.add_argument("--samples", type=int, default=20)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    require(args.samples >= 1, "Samples must be positive")
    if not args.desktop:
        code = private_desktop()
        if code and (args.out / "receipt.json").exists():
            print(json.loads((args.out / "receipt.json").read_bytes()).get("error"))
        return code
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "Per-monitor DPI required")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   simulated_contrast=args.simulated_contrast, case=args.case,
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            env, db = seed_copy(Path(work), args.db, receipt)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                sessions(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = str(error) if isinstance(error, RuntimeError) else type(error).__name__
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
