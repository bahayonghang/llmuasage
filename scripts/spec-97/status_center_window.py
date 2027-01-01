"""Status page on an isolated, non-input Windows desktop with a sealed #98 edge copy."""
import argparse
from contextlib import closing
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory

from PIL import Image, ImageChops
import win32con as wc
import win32gui as gui

from sessions_window import open_large
from reading_window import opened, visible
from first_window import change_one_token
from shell_window import USER, assert_private, check_exe, digest, fixture, private_desktop, require, save
from calibrate_frames import costs_ready
from shell_material import ratio


def profile(db, locale, mode):
    save(db.parent / "desktop.json", dict(locale=locale, theme=mode, backdrop="solid",
         auto_refresh_ms=0, range_preset="all", filter={"timezone": "UTC"}))


def diagnostics(args, env, db, receipt):
    profile(db, "zh", "dark")
    marker = "sensitive-synthetic"
    with closing(sqlite3.connect(db)) as con, con:
        for _ in range(12):
            con.execute("""INSERT INTO run_log(command,status,started_at,summary,error)
                VALUES ('sync','failed','2026-05-09T00:00:00Z',?,?)""", (marker, marker * 4096))
        for source in ["codex", "omp", "opencode", "claude", "pi", "kimi_code"]:
            issues = dict(malformed_lines=5000000, oversized_lines=2000000, samples=[],
                source_issues=[dict(code="discovery_incomplete", count=1,
                                    observed_at="2026-05-09T00:00:00Z", scope="product_group")])
            con.execute("""INSERT OR REPLACE INTO source_sync_status(source,files_processed,
                changed_files,bytes_scanned,events_seen,events_replayed,events_inserted,stored_events,
                parse_ms,write_ms,lock_wait_ms,updated_at,parse_issues_json)
                VALUES (?,44,40,100,24,0,19,36,0,0,0,'2026-05-09T00:00:00Z',?)""",
                (source, json.dumps(issues)))
    with opened(args, env, receipt, "dark") as win:
        win.click("运行状态")
        nodes = win.see("Status ready", "诊断", "来源状态")
        names = [n["name"] for n in nodes]
        require(not any("来源不可达" in name or marker in name for name in names),
                "A stored source issue must not assert current availability or expose private text")
        require(any("上次同步发现来源问题" in name and "读取权限" in name for name in names),
                "Missing historical context or follow-up")
        require(any("pi · 上次同步有问题" in name for name in names),
                "Missing source-specific historical diagnosis")
        win.shot("sources", 1280, "dark")
        win.click("诊断")
        nodes = win.see("Failure history", "文件诊断", contains=["失败 · sync"])
        win.shot("failures", 1280, "dark")
        require(not any(part in n["name"] for n in nodes for part in (marker, str(db.parent))),
                "Path or raw failure in the accessibility tree")
        win.layout(720)
        win.shot("narrow-failures", 720, "dark")
        win.click("同步中心")
        win.see("Current task and issues", "来源状态", "当前任务", contains=["上次同步发现来源问题", "旧口径"],
                absent=["立即同步"])
        win.shot("narrow-sources", 720, "dark")


def cost_rows(db):
    with closing(sqlite3.connect(db)) as con:
        return con.execute("""SELECT source,model,SUM(total_tokens),COUNT(*),
            SUM(pricing_status != 'unpriced'),
            SUM(cost_with_cache_usd) FILTER (WHERE pricing_status != 'unpriced')
            FROM usage_event GROUP BY source,model ORDER BY 3 DESC,1,2""").fetchall()


def costs(args, env, db, receipt):
    profile(db, "zh", "dark")
    rows = cost_rows(db)
    with opened(args, env, receipt, "dark") as win:
        win.click("运行状态")
        win.see("Sections", "费用明细")
        win.click("费用明细")
        def read(label, width, page):
            nodes = win.see(label, "已知费用 · USD", "上一页" if page else "下一页")
            expected = rows[page*6:page*6+6]
            shown = [n for n in nodes if not n["offscreen"]]
            require(costs_ready([n["name"] for n in shown], expected), "Wrong coverage or row")
            ids = win.shot(label, width, "dark")
            if page:
                expand = [n["name"] for n in shown if n["role"] == "ControlType.Button"
                          and n["name"].startswith("展开 · ")]
                require(expand == ["展开 · " + " · ".join(expected[0][:2])], "Wrong expansion targets")
            # Wide readings end together; stacked readings start under the name.
            edge = "right" if width == 1280 else "left"
            edges = [n[edge] for n in shown if n["name"].endswith(" 条记录")]
            require(len(edges) == len(expected) and max(edges) - min(edges) <= 1,
                    f"{label}: inconsistent {edge} edges of cost readings: {edges}")
            if width == 1280:
                for i in range(len(expected)):
                    visible(ids.values(), f"status-row-{i}", "status-data")
        read("costs", 1280, 0)
        win.key(wc.VK_TAB)
        win.focus("Focus details", "status-data")
        win.key(wc.VK_NEXT)
        read("next", 1280, 1)
        win.key(wc.VK_PRIOR)
        read("previous", 1280, 0)
        win.layout(720)
        read("narrow", 720, 0)
        win.key(wc.VK_END)
        bottom = win.focus("Narrow last reading", "status-data")
        visible(bottom, "status-row-5", "status-data")
        win.capture(720, "dark", "narrow-end")
        win.key(wc.VK_HOME)
        visible(win.focus("Narrow first reading", "status-data"), "status-row-0", "status-data")
        win.click("下一页")
        read("narrow-last", 720, 1)
        win.click("模型")
        win.see("Models", contains=["混合计价"])
        win.shot("models", 720, "dark")


def revision(args, env, db, receipt):
    """Move the last group ahead of the first in a single external commit."""
    profile(db, "zh", "dark")
    original = cost_rows(db)
    require(len(original) == 8 and original[-1][:2] == ("claude", "sonnet"), "Unexpected order")

    def promote(delta):
        with closing(sqlite3.connect(db)) as con, con:
            for table in ("usage_event", "usage_bucket_30m"):
                result = con.execute(f"UPDATE {table} SET total_tokens=total_tokens+?, "
                                     "input_tokens=input_tokens+? WHERE source='claude' AND model='sonnet'",
                                     (delta, delta))
                require(result.rowcount == 1, "Writer must update one event and its bucket")

    with opened(args, env, receipt, "dark") as win:
        win.click("运行状态")
        win.see("Sections", "费用明细")
        win.click("费用明细")

        def page(label, expected, index):
            nodes = win.see(label, "已知费用 · USD", "上一页" if index else "下一页",
                            contains=[f"8 项 · {index+1} / 2"])
            names = [n["name"] for n in nodes if not n["offscreen"]]
            require(costs_ready(names, expected[index*6:index*6+6]), "Wrong page after recovery")
            require([n for n in names if n in all_names] ==
                    [f"{s} · {m}" for s, m, *_ in expected[index*6:index*6+6]], "Wrong row order")

        def recover(label):
            nodes = win.see(label, "重新加载第一页", contains=["数据已更改"],
                            absent=["上一页", "下一页", "已知费用 · USD"], timeout=4)
            require(not any(n["name"] in all_names for n in nodes), "Mixed data revisions")
            win.shot(label, 1280, "dark")
            win.click("重新加载第一页")

        all_names = {f"{s} · {m}" for s, m, *_ in original}
        page("Initial", original, 0)
        win.key(wc.VK_TAB)
        win.focus("Focus details", "status-data")
        promote(5000)
        reordered = cost_rows(db)
        require(reordered[0][:2] == original[-1][:2] and reordered[6] == original[5],
                "Fixture did not create a duplicate boundary")
        win.key(wc.VK_NEXT)
        recover("Writer before next")
        page("New first", reordered, 0)
        win.click("下一页")
        page("New last", reordered, 1)
        promote(-5000)
        require(cost_rows(db) == original, "Fixture not restored")
        win.click("上一页")
        recover("Writer before previous")
        page("Restored first", original, 0)
        win.focus("Restart returns to details", "status-data")
        win.key(wc.VK_NEXT)
        page("Restored last", original, 1)
        promote(5000)
        win.key(wc.VK_PRIOR)
        recover("Writer before Page Up")
        page("Reordered first", reordered, 0)
        win.click("下一页")
        page("Reordered last", reordered, 1)
        promote(-5000)
        win.click("刷新")
        recover("Writer before refresh")
        page("Refreshed first", original, 0)
        win.click("下一页")
        page("Refreshed last", original, 1)

        # Starting a new view is different from paging back within the old one.
        promote(5000)
        win.click("费用明细")
        page("Reopen same section", reordered, 0)
        win.click("下一页")
        page("Reopened last", reordered, 1)
        win.click("上一页")
        page("Unchanged previous", reordered, 0)
        win.focus("Previous returns to details", "status-data")
        win.click("下一页")
        page("Before shortcut", reordered, 1)
        win.focus("Next returns to details", "status-data")
        promote(-5000)
        win.ctrl("R")
        recover("Writer before Ctrl R")
        page("Shortcut restored first", original, 0)
        win.click("下一页")
        page("Before range change", original, 1)
        promote(5000)
        win.click("今天")
        win.see("Empty range", "没有符合筛选条件的记录。", absent=["重新加载第一页", "上一页"])
        promote(-5000)
        win.click("全部")
        page("Reset on new range", original, 0)


def large(args, env, db, receipt):
    root = args.db.parents[1]
    manifest = json.loads((root / "manifest.json").read_bytes())
    key = f"{args.case}/llmusage.db"
    require(digest(root / key) == manifest["sha256"][key], "Wrong dataset")
    db.write_bytes((root / key).read_bytes())
    receipt["input_sha256"] = digest(db)
    require(receipt["input_sha256"] == manifest["sha256"][key], "Wrong copy")
    expected = manifest["expected"][args.case]
    profile(db, "zh", "dark")
    with open_large(args, env, receipt, "dark", expected["all"]["tokens"]) as win:
        win.click("运行状态")
        win.see("Status", "费用明细")
        win.click("费用明细")
        nodes = win.see("First page", "已知费用 · USD", timeout=20)
        ids = win.shot("costs", 1280, "dark")
        rows = expected["facts"]["costs"]
        require(costs_ready([n["name"] for n in nodes if not n["offscreen"]], rows),
                "Incorrect visible labels")
        for index in range(len(rows)):
            visible(ids.values(), f"status-row-{index}", "status-data")
        if args.case == "wide":
            win.click("展开 · " + " · ".join(rows[0][:2]))
            win.see("Full name", "收起 · " + " · ".join(rows[0][:2]))
            opened_row = win.shot("expanded", 1280, "dark")["status-row-0"]
            require(opened_row["height"] > ids["status-row-0"]["height"], "No expansion")
            win.click("收起 · " + " · ".join(rows[0][:2]))
            win.click("下一页")
            win.see("Second page", "上一页", contains=["2 / 240"])
            win.shot("page-two", 1280, "dark")
            win.click("上一页")
            nodes = win.see("Back", "下一页", absent=["上一页"])
            require(costs_ready([n["name"] for n in nodes if not n["offscreen"]], rows),
                    "Previous page changed")
        win.click("模型")
        win.see("Models ready", "模型用量与计价", timeout=20)
        win.shot("models-large", 1280, "dark")


def stopping(win, db):
    # Keep a real SQLite write attempt pending beneath the synthetic lease.
    # Releasing only the write transaction lets the worker observe cancellation.
    with closing(sqlite3.connect(db)) as writer, writer:
        writer.execute("BEGIN IMMEDIATE")
        win.click("取消")
        win.see("Stopping", "取消中", "正在取消同步")
        win.key(wc.VK_RETURN)
        win.key(wc.VK_SPACE)
        for mode, ink in [("dark", "cbd6e1"), ("light", "364958")]:
            if mode == "light":
                win.ctrl("T")
            ids = win.shot("stopping", 1280, mode, "取消中")
            button = ids["toolbar-sync"]
            require(not button["enabled"] and button["focused"], "Cancel still active or lost focus")
            shot = win.receipt["images"][-1]
            with Image.open(win.out / shot["file"]) as raw:
                x, y = gui.ScreenToClient(win.hwnd, (round(button["x"]), round(button["y"])))
                # Exclude focus and icon. Allow both centered and leading text.
                left = x - button["width"] // 2 + round(40 * win.dpi / 96)
                box = (left, y - 12, x + button["width"] // 2 - 8, y + 12)
                crop = raw.convert("RGB").crop(box)
                colors = {rgb: n for n, rgb in crop.getcolors(crop.width * crop.height)}
                fg = tuple(bytes.fromhex(ink))
                bg = max(colors, key=colors.get)
                shot["stopping"] = dict(fg=fg, bg=bg, contrast=ratio(fg, bg),
                                        solid_pixels=colors.get(fg, 0))
        win.layout(720)

        def caption(label):
            win.shot(label, 720, "light", "取消中")
            with Image.open(win.out / win.receipt["images"][-1]["file"]) as raw:
                return raw.convert("RGB").crop(tuple(round(n * win.dpi / 96) for n in (130, 4, 336, 40)))

        win.hover("page")
        plain = caption("without hint")
        win.hover("toolbar-sync")
        hint = caption("with hint")
        difference = ImageChops.difference(plain, hint).getbbox()
        require(difference is not None, "No hover hint for folded stopping command")
        for shot in win.receipt["images"]:
            if "stopping" in shot:
                sample = shot["stopping"]
                require(sample["solid_pixels"] >= 4 and sample["contrast"] >= 4.5,
                        "Expected chrome text with readable contrast")
    win.layout(1280)
    win.ctrl("T")


def waiting(args, env, db, receipt):
    # Never yield this synthetic lease. Exercise the real command and teardown
    # without allowing any importer to start or touch a source.
    profile(db, "zh", "dark")
    env["LLMUSAGE_PRICING_REFRESH"] = "off"
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["codex"])))
    with opened(args, env, receipt, "dark") as win:
        now = datetime.now(timezone.utc)
        with closing(sqlite3.connect(db)) as con, con:
            before = con.execute("SELECT COUNT(*) FROM run_log").fetchone()
            con.execute("""INSERT INTO worker_lock(lock_name, owner_id, lease_expires_at, updated_at,
                         holder_pid, holder_kind, acquired_at, generation)
                         VALUES ('sync-worker', 'status-fixture', ?, ?, ?, 'cli', ?, 501)""",
                        ((now + timedelta(minutes=5)).isoformat(), now.isoformat(), os.getpid(),
                         now.isoformat()))
        win.click("运行状态")
        win.see("Local lease", "当前任务", contains=["工作锁已占用"])
        win.click("同步")
        win.see("Sync scope", "开始同步")
        win.click("开始同步")
        win.see("Waiting", "取消", "等待同步", contains=["工作锁已占用，正在等待"])
        win.shot("waiting", 1280, "dark")
        win.click("费用明细")
        win.see("Browse under lock", "已知费用 · USD", "等待同步")
        win.click("总览")
        win.see("Other page", "取消", "等待同步", "3,028")
        stopping(win, db)
        win.see("Cancelled across pages", "同步已取消", "继续同步", absent=["取消"])
        win.click("运行状态")
        win.click("同步中心")
        win.see("One terminal state", "同步已取消", contains=["已提交记录保留"])
        win.shot("cancelled", 1280, "dark")
        win.click("继续同步")
        win.see("Close with pending work", "等待同步", "取消", contains=["工作锁已占用，正在等待"])
    with closing(sqlite3.connect(db)) as con:
        require(con.execute("SELECT COUNT(*) FROM run_log").fetchone() == before, "Sync went past lease")
        require(con.execute("SELECT owner_id FROM worker_lock").fetchall() == [("status-fixture",)],
                "Foreign lease was disturbed")
        require(con.execute("SELECT COUNT(*), SUM(total_tokens) FROM usage_event").fetchone() ==
                (96, 3028), "Unexpected write")


def retry(args, env, db, receipt):
    profile(db, "en", "light")
    with opened(args, env, receipt, "light") as win:
        with closing(sqlite3.connect(db)) as con, con:
            con.execute("""INSERT OR REPLACE INTO source_sync_status(source,files_processed,
                changed_files,bytes_scanned,events_seen,events_replayed,events_inserted,stored_events,
                parse_ms,write_ms,lock_wait_ms,updated_at,parse_issues_json)
                VALUES ('pi',0,0,0,0,0,0,0,0,0,0,'2026-05-09T00:00:00Z','{invalid')""")
        win.click("Status")
        win.see("Read failed", "Retry", contains=["Cannot read the local database"])
        win.shot("retry", 1280, "light")
        with closing(sqlite3.connect(db)) as con, con:
            con.execute("UPDATE source_sync_status SET parse_issues_json=? WHERE source='pi'",
                        (json.dumps(dict(malformed_lines=0, oversized_lines=0, samples=[])),))
        win.click("Retry")
        win.see("Recovered", "Source status", absent=["Retry"])
        win.click("Cost details")
        win.see("Before writer", "Known cost · USD", contains=["139 tokens"])
        change_one_token(db, 1)
        tabs = win.snapshot()
        for section in ("Trends", "Sources", "Models", "Projects", "Hosts", "Cost details"):
            win.post_click(section, tabs)
        win.see("External commit", "Known cost · USD", contains=["140 tokens"])
        win.shot("changed", 1280, "light")
        win.layout(720)
        win.shot("narrow-light", 720, "light", "9 tokens · 1 record", "2 tokens · 2 records")
        win.click("Next")
        win.see("Single token", "1 token · 1 record", "0 tokens · 1 record")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", required=True, choices=["diagnostics", "costs", "revision", "retry", "waiting", "wide", "stress"])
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
    receipt = dict(passed=False, case=args.case, windows=sys.getwindowsversion().build, lane="private-desktop",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            require(db.is_relative_to(Path(work)), "Expected a disposable database copy")
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                cases = dict(diagnostics=diagnostics, costs=costs, revision=revision, retry=retry, waiting=waiting,
                             wide=large, stress=large)
                cases[args.case](args, env, db, receipt)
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
