"""Reproduce #105 with owned windows on a private, non-input desktop."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import monotonic, sleep

import win32con as wc
import win32gui as gui
from PIL import Image

from fixtures import kimi_inputs
from sessions_window import ContrastWindow, open_large
from reading_window import outline_edges
from shell_material import ratio
from shell_window import USER, assert_private, check_exe, digest, fixture, launch, private_desktop, require, save
from status_window import pixels


def clear_input(win):
    win.ctrl("A")
    win.key(wc.VK_BACK)


def rows(win, step, count, start=None, end=None):
    nodes = win.see(step, f"找到 {count} 项")
    items = [n for n in nodes if n["role"] == "ControlType.ListItem"]
    viewport, = [n for n in nodes if n["id"] == "filter-list"]
    height = items[0]["height"]
    require(height * 96 / win.dpi >= 44, "Small option")
    upper = int(-(-viewport["height"] // height)) + 1  # allow two clipped boundary rows
    require(0 < len(items) <= upper, "Option rows exceed the viewport")
    require(len({n["id"] for n in items}) == len(items), "Repeated item identity")
    if start:
        require(items[0]["name"].startswith(start), "Unexpected first option")
    if end:
        require(items[-1]["name"].endswith(end), "Unexpected final option")
        require(items[-1]["selected"] and items[-1]["focused"], "End must own the UIA selection")
    visible = [n for n in items if abs(n["y"] - viewport["y"]) + height / 2 <= viewport["height"] / 2 + 1]
    require(visible and (not end or items[-1] in visible), "Focused row outside the viewport")
    win.receipt.setdefault("rows", []).append(dict(step=step, hits=count, resident=len(items),
        full=len(visible), viewport=viewport["height"], height=height, prefetch=0,
        private_bytes=sum(p.memory_info().private for p in [win.app, *win.app.children(recursive=True)])))
    return items


def open_filter(win, dimension="模型"):
    win.click("筛选")
    name = dimension + " · 不限"
    win.see("form", name, "清除筛选", absent=["正在读取可选值…"])
    win.click(name)
    win.focus("search", "edit-value", "使用此值", "清空", "返回")


def picker_cues(win, mode, focus, hover=None):
    """Match the normal-theme focus outline to UIA, independently of the pointer."""
    proof = win.receipt["images"][-1]
    nodes = win.receipt["steps"][proof["step_count"] - 1]["uia"]
    require([n["id"] for n in nodes if n["focused"]] == [focus], "Unexpected picker focus")
    items = [n for n in nodes if n["role"] == "ControlType.ListItem"]
    selected = [] if focus == "edit-value" else [focus]
    require([n["id"] for n in items if n["selected"]] == selected, "Unexpected picker selection")
    blue = (130, 192, 255) if mode == "dark" else (31, 108, 176)
    view, = [n for n in nodes if n["id"] == "filter-list"]
    field, = [n for n in nodes if n["id"] == "edit-value"]
    edges = proof["picker_edges"] = {}
    with Image.open(win.out / proof["file"]) as image:
        for node in [field, *items]:
            key = node["id"]
            height = node["height"]
            if key != "edit-value" and abs(node["y"] - view["y"]) * 2 + height > view["height"] + 2:
                continue  # UIA includes clipped boundary rows.
            edges[key] = outline_edges(win, image, node)
            if key != focus:
                require(blue not in edges[key], f"Extra focus edge on {key}: {edges[key]}")
    require(edges[focus] == [blue, blue], f"Missing focus outline on {focus}")
    if hover:
        require(ratio(*edges[hover]) >= 3, f"Missing distinct hover underline on {hover}")


def wide(args, env, db, receipt):
    root = args.db.parents[1]
    manifest = json.loads((root / "manifest.json").read_bytes())
    key = "wide/llmusage.db"
    require(digest(root / key) == manifest["sha256"][key], "Fixture seal changed")
    db.write_bytes((root / key).read_bytes())
    receipt["input_sha256"] = digest(db)
    require(receipt["input_sha256"] == manifest["sha256"][key], "Input changed")
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid"))
    total = manifest["expected"]["wide"]["all"]["tokens"]
    with open_large(args, env, receipt, "dark", total) as win:
        open_filter(win)
        first, second = rows(win, "wide", 1440, "model-1439-")[:2]
        win.hover(second["id"])
        win.shot("wide", 1280, "dark", "找到 1440 项")
        picker_cues(win, "dark", "edit-value", second["id"])
        win.key(wc.VK_DOWN)
        # Keyboard navigation suppresses hover until the pointer actually moves.
        win.hover("edit-value")
        win.hover(second["id"])
        win.shot("first", 1280, "dark", "找到 1440 项")
        picker_cues(win, "dark", first["id"], second["id"])
        win.key(wc.VK_UP)
        win.focus("back to search", "edit-value")
        win.enter("MODEL-1439")
        rows(win, "unique", 1, "model-1439-")
        win.enter("x")
        win.see("empty", "没有匹配项")
        clear_input(win)
        rows(win, "cleared", 1440, "model-1439-")
        win.scroll(-3)
        sleep(.2)
        require(not rows(win, "wheel", 1440)[0]["name"].startswith("model-1439-"), "No wheel response")
        win.key(wc.VK_DOWN)
        win.key(wc.VK_END)
        items = rows(win, "last", 1440)
        last = items[-1]
        require(last["name"].startswith("model-1438-") and last["selected"] and last["focused"],
                "End did not reveal and announce the final model")
        win.shot("last", 1280, "dark", "找到 1440 项")
        picker_cues(win, "dark", last["id"])
        win.key(wc.VK_RETURN)
        win.see("confirmed", "模型 · " + last["name"])
        win.click("应用")
        win.see("applied", "280")
        win.click("筛选")
        win.click("清除筛选")
        win.see("clear draft", "模型 · 不限")
        win.key(wc.VK_ESCAPE)
        win.see("unchanged", "280")
        win.click("筛选")
        win.click("清除筛选")
        win.click("应用")
        win.see("reset", f"{total:,}")


def seed_projects(db, count):
    # All labels are identical. A strictly decreasing token rank is the
    # reverse of lexical key order, including the last two matches.
    with closing(sqlite3.connect(db)) as con, con:
        con.execute("DELETE FROM usage_event")
        con.execute("DELETE FROM usage_bucket_30m")
        con.executemany("""
            INSERT INTO usage_event(event_key,host_id,source,model,event_at,hour_start,
              project_hash,project_label,input_tokens,cache_read_tokens,cache_creation_tokens,
              output_tokens,reasoning_output_tokens,total_tokens,created_at)
            VALUES (?1,'removed','codex','test','2026-10-01T01:01:00Z','2026-10-01T01:00:00Z',
              ?1,'项目 Team',?2,0,0,0,0,?2,'2026-10-01T01:01:00Z')""",
            ((f"key-{i:05}", i + 1) for i in range(count)))
        con.execute("""
            INSERT INTO usage_bucket_30m(host_id,source,model,hour_start,project_hash,project_label,
              input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,
              reasoning_output_tokens,total_tokens,event_count,updated_at)
            SELECT host_id,source,model,hour_start,project_hash,project_label,input_tokens,
              0,0,0,0,total_tokens,1,created_at FROM usage_event""")
        return con.execute("SELECT COUNT(*) FROM run_log").fetchone()


def wheel_refresh(args, env, db, receipt):
    count = args.count
    seed_projects(db, count)
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid"))
    with open_large(args, env, receipt, "dark", count * (count + 1) // 2) as win:
        open_filter(win, "项目")
        win.enter("项目 te")
        rows(win, "before wheel", count)
        win.key(wc.VK_DOWN)
        first = rows(win, "initial focus", count)[0]
        require(first["selected"] and first["focused"], "Missing initial selection")
        win.scroll(-3)
        sleep(.2)
        selected = rows(win, "after wheel", count)[0]
        require(selected["selected"] and selected["focused"] and selected["name"] != first["name"],
                "Wheel must move focus to the visible page")
        # Keep both keys and change only an unrelated match while the list has focus.
        with closing(sqlite3.connect(db)) as con, con:
            for table in ("usage_event", "usage_bucket_30m"):
                con.execute(f"UPDATE {table} SET project_label='Changed' WHERE project_hash='key-00000'")
        win.ctrl("R")
        items = rows(win, "after external edit", count - 1)
        active = [item["name"] for item in items if item["focused"] and item["selected"]]
        require(active == [selected["name"]], f"Expected {selected['name']}, got {active}")
        win.key(wc.VK_RETURN)
        win.see("confirmed visible key", "项目 · " + selected["name"])


def projects(args, env, db, receipt):
    count = args.count
    jobs = seed_projects(db, count)
    policy = db.parent / "sync-policy.json"
    save(policy, dict(version=1, sources=dict(enabled=[])))
    before = digest(policy)
    prefs = db.parent / "desktop.json"
    save(prefs, dict(locale="zh", theme="dark", backdrop="solid", auto_refresh_ms=30000))
    total = count * (count + 1) // 2
    with open_large(args, env, receipt, "dark", total) as win:
        open_filter(win, "项目")
        win.enter("项目 tE")
        first = rows(win, "same-prefix", count)[0]
        require(first["name"].endswith(f"key-{count-1:05}"), "Wrong token rank")
        win.key(wc.VK_DOWN)
        win.key(wc.VK_END)
        last = rows(win, "same-label distinct keys", count, end="key-00000")[-1]
        # These rows have no secondary text, so the page palette check does not apply.
        with pixels(win) as read:
            Image.frombytes("RGB", win.size(), read().tobytes(), "raw", "BGRX").save(win.out / "project-end.png")
        receipt["images"].append(dict(file="project-end.png", sha256=digest(win.out / "project-end.png")))
        win.key(wc.VK_RETURN)
        trigger = "项目 · " + last["name"]
        win.see("draft key", trigger)
        win.ctrl(",")
        win.see("settings", contains=["统计刷新"])
        win.key(wc.VK_ESCAPE)
        win.see("draft return", trigger)
        win.click("主机 · 不限")
        win.see("removed host", "removed")
        win.click("removed")
        win.click("来源 · 不限")
        win.see("disabled source", "Codex · codex")
        win.click("Codex · codex")
        if count == 1440:
            # Keep a live search and three draft keys through the automatic refresh.
            win.click(trigger)
            clear_input(win)
            win.enter("项目 te")
            rows(win, "before refresh", count)
            with closing(sqlite3.connect(db)) as con, con:
                for table in ("usage_event", "usage_bucket_30m"):
                    con.execute(f"UPDATE {table} SET project_label='Changed' WHERE project_hash='key-01439'")
            win.see("auto refresh", "找到 1439 项", timeout=45)
            rows(win, "after refresh", count-1)
            win.key(wc.VK_ESCAPE)
            win.see("unchanged draft", trigger)
        win.click("应用")
        win.see("only selected key", "1")
        # Report completion and the persistence worker finish independently.
        deadline = monotonic() + 5
        while not (document := json.loads(prefs.read_bytes()).get("filter")):
            require(monotonic() < deadline, "Published scope was never saved")
            sleep(.05)
        require((document["project_hash"], document["host_id"], document["source"]) ==
                ("key-00000", "removed", "codex"), "Wrong published key")
        with closing(sqlite3.connect(db)) as con, con:
            for table in ("usage_event", "usage_bucket_30m"):
                con.execute(f"UPDATE {table} SET total_tokens=?,input_tokens=? WHERE project_hash='key-00000'",
                            (count+1, count+1))
        win.click("筛选")
        win.see("reopened", trigger)
        win.click(trigger)
        item, = rows(win, "retained key", 1)
        require(item["selected"] and item["name"] == last["name"], "Lost selected identity")
        clear_input(win)
        items = rows(win, "re-ranked", count)
        require(items[0]["name"] == last["name"], "External commit not visible")
        win.key(wc.VK_ESCAPE)
        win.see("dismiss one level", trigger)
        win.click("清除筛选")
        win.click("应用")
        win.see("all history", f"{total+count:,}")
    require(json.loads(prefs.read_bytes())["auto_refresh_ms"] == 30000, "Refresh setting lost")
    require(digest(policy) == before, "Viewing changed source policy")
    with closing(sqlite3.connect(db)) as con:
        require(con.execute("SELECT COUNT(*) FROM run_log").fetchone() == jobs, "Unexpected sync")


def revisit(args, env, db, receipt):
    # Keep the outer filter form open so Editor and its prefetch survive.
    seed_projects(db, 1440)
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid"))
    total = 1440 * 1441 // 2
    with open_large(args, env, receipt, "dark", total) as win:
        open_filter(win, "项目")
        win.enter("key-00000")
        current = "项目 Team · key-00000"
        win.see("unique project", current)
        win.click(current)
        for label in ("Changed", "Restored"):
            trigger = "项目 · " + current
            win.see("still a draft", trigger)
            with closing(sqlite3.connect(db)) as con:
                with closing(sqlite3.connect(":memory:")) as image:
                    if label == "Restored":
                        con.backup(image)
                    target = con if label == "Changed" else image
                    with target:
                        for table in ("usage_event", "usage_bucket_30m"):
                            target.execute(f"UPDATE {table} SET project_label=? WHERE project_hash='key-00000'",
                                           (label,))
                    if label == "Restored":
                        image.backup(con)
            win.click(trigger)
            current = label + " · key-00000"
            win.see("fresh " + label, current, "找到 1 项")
            win.key(wc.VK_ESCAPE)
        win.see("updated label, same key", "项目 · " + current)
        win.click("应用")
        win.see("applied same key", "1", "项目 · key-00000")
        win.click("筛选")
        win.see("prefetched", "项目 · " + current)
        with closing(sqlite3.connect(db)) as con, con:
            for table in ("usage_event", "usage_bucket_30m"):
                con.execute(f"UPDATE {table} SET project_label='Before' WHERE project_hash='key-00000'")
        win.click("项目 · " + current)
        win.see("commit after prefetch", "Before · key-00000", "找到 1 项")


def passive(args, env, db, receipt):
    # Exercise a genuine local import while the search is open. This case is
    # explicit and uses only the 64 sealed synthetic inputs from #98.
    home = Path(env["HOME"])
    require(home.is_relative_to(args.out) and db.is_relative_to(home), "Outside synthetic profile")
    require(env["LLMUSAGE_PRICING_REFRESH"] == "off", "Pricing refresh enabled")
    source = home / ".kimi-code"
    env["KIMI_CODE_HOME"] = str(source)
    kimi_inputs(source)
    manifest = json.loads((args.db.parents[1] / "manifest.json").read_bytes())
    seals = {k[5:]: v for k, v in manifest["sha256"].items() if k.startswith("kimi/")}
    actual = {p.relative_to(source).as_posix(): digest(p) for p in source.rglob("*.jsonl")}
    require(actual == seals and len(actual) == 64, "Changed fixture")
    policy = db.parent / "sync-policy.json"
    save(policy, dict(version=1, sources=dict(enabled=["kimi_code"])))
    original = digest(policy)
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid", auto_refresh_ms=0))
    with open_large(args, env, receipt, "dark", 3028) as win:
        open_filter(win)
        rows(win, "before", 7)
        win.enter("kimi")
        win.see("absent", "没有匹配项")
        win.click("同步")
        win.see("sync scope", "开始同步", contains=["kimi_code"])
        win.click("开始同步")
        win.see("registered", "取消")
        win.see("refresh on committed import", "再次同步", "找到 1 项", "kimi-code/k3", timeout=100)
        win.click("kimi-code/k3")
        win.see("draft", "模型 · kimi-code/k3")
        win.click("应用")
        win.see("new report", "425,984")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        counts = con.execute(
            "SELECT COUNT(*),SUM(total_tokens) FROM usage_event WHERE model='kimi-code/k3'"
        ).fetchone()
        require(counts == (32768, 425984), "Unexpected import")
        receipt["import_counts"] = counts
    require(digest(policy) == original, "Policy changed")
    receipt["synthetic_file_count"] = len(actual)


def english(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(locale="en", theme="light", backdrop="solid",
                                          ui_scale=125, text_size=16))
    with open_large(args, env, receipt, "light", 3028) as win:
        win.layout(720)
        win.ctrl("F")
        win.see("English draft", "Draft filters", "Model · Any", "Last 24 h", "Today")
        win.shot("draft", 720, "light")
        win.tab_to("filter-apply", "reading-sheet")
        win.shot("focused-apply", 720, "light", "Apply")
        win.click("Model · Any")
        win.enter("GPT-5")
        nodes = win.focus("English search", "edit-value", "1 match", "gpt-5")
        match, = [n for n in nodes if n["role"] == "ControlType.ListItem"]
        win.hover(match["id"])
        nodes = win.focus("hover match", "edit-value", "1 match", "gpt-5")
        # The populated picker has no secondary text. Sample the field, its
        # focus ring and the heading against each local background instead.
        win.capture_zoom("match", 720, nodes)
        picker_cues(win, "light", "edit-value", match["id"])
        win.ctrl("L")
        win.focus("relocalized", "edit-value", "找到 1 项", "使用此值")
        win.key(wc.VK_ESCAPE)
        win.focus("picker to draft", "filter-model", "模型 · 不限")
        win.key(wc.VK_ESCAPE)
        win.see("cancelled", "3,028")


def dates(args, env, db, receipt):
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid"))
    with open_large(args, env, receipt, "dark", 3028) as win:
        win.layout(720)
        win.click("筛选")
        win.click("自定义")
        win.see("custom", "开始日期 · 不限", "结束日期 · 不限")
        win.click("开始日期 · 不限")
        win.enter("2026-02-29")
        win.click("使用此值")
        win.see("draft", "开始日期 · 2026-02-29")
        win.click("应用")
        win.focus("invalid", "filter-since", "请使用有效日期 YYYY-MM-DD。")
        win.shot("invalid", 720, "dark")
        win.key(wc.VK_RETURN)
        win.enter("2026-03-08")
        win.key(wc.VK_RETURN)
        win.click("结束日期 · 不限")
        win.enter("2026-03-07")
        win.key(wc.VK_RETURN)
        win.click("应用")
        win.focus("reversed date", "filter-until", "结束日期不能早于开始日期。")
        win.click("清除筛选")
        win.click("报告时区 · local")
        win.enter("not/a/zone")
        win.key(wc.VK_RETURN)
        win.click("应用")
        win.focus("invalid zone", "filter-zone", "请输入 IANA 时区、UTC 或 local。")
        win.click("报告时区 · not/a/zone")
        win.key(wc.VK_ESCAPE)
        win.focus("return to zone", "filter-zone")
        win.click("取消")
        win.see("cancelled", "3,028")


def composition(args, env, db, receipt):
    """Use the diagnostic archive's GPUI input handler, without reading the clipboard."""
    receipt["simulated_composition"] = True
    seed_projects(db, args.count)
    save(db.parent / "desktop.json", dict(locale="zh", theme="dark", backdrop="solid"))
    with open_large(args, env, receipt, "dark", args.count * (args.count + 1) // 2) as win:
        open_filter(win, "项目")
        win.enter("项目 tE")
        rows(win, "before composition", args.count)
        win.ctrl("A")
        win.key(wc.VK_F8)  # Replace and mark the selected text.
        win.focus("composing", "edit-value", "没有匹配项")
        win.key(wc.VK_F7)  # Read the public UTF-16 selection and mark.
        win.key(wc.VK_RETURN)
        win.key(wc.VK_ESCAPE)
        win.focus("still composing", "edit-value", "没有匹配项")
        win.key(wc.VK_F7)
        ranges = (db.parent / "ranges.txt").read_text("utf8").splitlines()
        receipt["selection_and_mark"] = ranges
        require(ranges == ["无匹配项|0..4|false|Some(0..4)"] * 2, f"Lost composition: {ranges}")
        win.key(wc.VK_F9)  # Commit through the input handler.
        nodes = win.focus("committed", "edit-value", f"找到 {args.count} 项")
        require(any(n["id"] == "edit-value" and n["value"] == "项目 TEAM" for n in nodes),
                "Commit lost the search text")
        win.key(wc.VK_ESCAPE)
        win.focus("escape after commit", "filter-project", "项目 · 不限")


def contrast(args, env, db, receipt):
    # Only the isolated diagnostic archive maps this variable to injected system colours.
    env = dict(env, FILTER_TWO_COLOURS="1")
    receipt["simulated_contrast"] = True
    failures = []

    def inspect(win, shot, mode, key, *, highlighted=False, focus=False, hover=False):
        node = shot[key]
        x, y = gui.ScreenToClient(win.hwnd, (round(node["left"]), round(node["y"] - node["height"] / 2)))
        width, height = round(node["width"]), round(node["height"])
        proof = receipt["images"][-1]
        with Image.open(win.out / proof["file"]) as image:
            area = image.crop((x, y, x + width, y + height)).convert("L")
        background = 0 if mode == "dark" else 255
        text = 255 - background
        ink, fill = (background, text) if highlighted else (text, background)
        labels = area.crop((10, 7, width - 10, height - 7)).histogram()
        sample = dict(id=key, ink=labels[ink], fill=labels[fill], edges=[])
        proof.setdefault("zones", []).append(sample)
        if labels[ink] < 10 or labels[fill] < width * height / 3:
            failures.append((mode, key, "unreadable"))
        # Sample both sides of the outline away from the rounded corners.
        for line, inset in [(1, 4), (height - 2, height - 5)]:
            edge = area.crop((20, line, width - 20, line + 1)).histogram()
            backing = area.crop((20, inset, width - 20, inset + 1)).histogram()
            sample["edges"].append(dict(ink=edge[text], gaps=edge[background], backing=backing[background]))
            if focus and (min(edge[text], edge[background]) < 10 or backing[background] < (width - 40) * .8):
                failures.append((mode, key, line, "missing dashed focus or backing"))
            if hover and edge[text] < (width - 40) * .8:
                failures.append((mode, key, line, "missing solid hover"))

    seed_projects(db, args.count)
    for mode in ("dark", "light"):
        save(db.parent / "desktop.json", dict(locale="zh", theme=mode, backdrop="solid"))
        with launch(args.exe, env) as pid:
            win = ContrastWindow(pid, env, args.out, receipt)
            with win.observer():
                win.layout(1280)
                receipt["dpi"] = win.dpi
                win.see("overview", f"{args.count * (args.count + 1) // 2:,}", timeout=30)
                win.private_input(args.desktop, mode, "solid")
                win.click("筛选")
                win.click("自定义")
                win.click("开始日期 · 不限")
                win.enter("2026-02-29")
                win.key(wc.VK_RETURN)
                win.click("应用")
                win.focus("invalid", "filter-since", "请使用有效日期 YYYY-MM-DD。")
                inspect(win, win.shot("invalid", 1280, mode), mode, "filter-since", highlighted=True, focus=True)
                win.click("清除筛选")
                win.click("项目 · 不限")
                rows(win, "initial", args.count)
                win.key(wc.VK_DOWN)
                a, b = rows(win, "selected", args.count)[:2]
                require(a["focused"] and a["selected"], "First option should be selected")
                win.hover(b["id"])
                shot = win.shot("selection-hover", 1280, mode)
                require(not shot[b["id"]]["selected"] and shot[a["id"]]["focused"], "Hover stole focus")
                inspect(win, shot, mode, a["id"], highlighted=True, focus=True)
                inspect(win, shot, mode, b["id"], hover=True)
                win.hover(a["id"])
                inspect(win, win.shot("selection-focus", 1280, mode), mode, a["id"], highlighted=True, focus=True)
                win.click(b["name"])
                trigger = "项目 · " + b["name"]
                win.focus("click second", "filter-project", trigger)
                win.click(trigger)
                selected, = rows(win, "reopened", 1)
                require(selected["selected"] and not selected["focused"], "Unexpected focus on reopen")
                inspect(win, win.shot("selection", 1280, mode), mode, selected["id"], highlighted=True)
                win.key(wc.VK_ESCAPE)
                win.focus("return to trigger", "filter-project", trigger)
                win.close()
    require(not failures, f"Contrast failures: {failures}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    scenarios = dict(wide=wide, dates=dates, projects=projects, revisit=revisit, english=english,
                     passive=passive, wheel=wheel_refresh, contrast=contrast, composition=composition)
    parser.add_argument("--case", choices=scenarios, default="wide",
                        help="composition and contrast require the separate diagnostic build")
    parser.add_argument("--count", type=int, choices=(1440, 14400), default=1440)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if (args.out / "receipt.json").exists():
            result = json.loads((args.out / "receipt.json").read_bytes())
            print(result.get("error"), result.get("rows"))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, case=args.case, windows=sys.getwindowsversion().build,
                   lane="private-desktop", launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            require(db.is_relative_to(Path(work)) and not db.samefile(args.db), "Expected a disposable copy")
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                scenarios[args.case](args, env, db, receipt)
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
