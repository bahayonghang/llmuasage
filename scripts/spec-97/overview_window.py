"""#104 Release correctness only. Private desktop, synthetic SQLite copies."""
import argparse
from contextlib import closing, contextmanager
import json
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

import win32con as wc
import win32gui as gui

from calibrate_frames import overview_ready, trend_ready
from reading_window import ReadingWindow, visible
from insights_window import reveal
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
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
    # Above the chart: return to the top before looking for the control.
    win.scroll(30)
    sleep(.3)
    win.click(name, reveal(win, name))


def check_choice(nodes, selected, unavailable=()):
    choices = granularities(nodes)
    require([key for key, n in choices.items() if n["selected"]] == ["granularity-" + selected],
            "Wrong selected granularity")
    require([key for key, n in choices.items() if not n["enabled"]]
            == ["granularity-" + key for key in unavailable], "Wrong unavailable granularities")


def labels(nodes):
    return [node["name"] for node in nodes if not node["offscreen"]]


def verify(nodes, expected, db):
    names = labels(nodes)
    ids = [n["id"] for n in nodes if n["id"]]
    require(len(ids) == len(set(ids)), "Duplicate UIA controls")
    require(names.count("Token 总量") == 1 and names.count("全部来源") == 1,
            "Missing or ambiguous summary")
    require(overview_ready(names, expected["all"], expected["channels"]),
            "Totals or coverage disagree with #98")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        # The edge fixture covers two UTC dates.
        require(trend_ready(names, conn, hourly=True), "Trend or ranks disagree with SQLite")


def check_targets(win, nodes, scale=100):
    sheet, = [node for node in nodes if node["id"] == "reading-sheet"]
    targets = [node for node in nodes if node["id"].startswith("overview-")
               and node["role"] == "ControlType.Button"]
    require(len(targets) == 10, "Expected plot, four sources and five models")
    for node in targets:
        minimum = 44 * max(1, scale / 100) * win.dpi / 96
        require(min(node["height"], node["width"]) + 1 >= minimum, "Small trend or rank")
        require(sheet["left"] <= node["left"] and node["right"] <= sheet["right"],
                "Trend or rank exceeds width")
    choices = granularities(nodes)
    require(list(choices) == list(GRANULARITIES), "Expected five granularities")
    for node in choices.values():
        require(min(node["height"], node["width"]) + 1 >= 44 * win.dpi / 96, "Small granularity")
        require(sheet["left"] <= node["left"] and node["right"] <= sheet["right"],
                "Granularity exceeds width")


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
                    verify(nodes, expected, db)
                win.capture(width, theme, "overview")
                plot, = [n for n in nodes if n["id"] == "overview-trend"]
                entry, = [n for n in nodes if n["id"] == "overview-source-0"]
                check_targets(win, nodes)
                require((entry["left"] >= plot["right"]) if width == 1280 else
                        entry["y"] >= plot["y"] + plot["height"] / 2, "Trend and list overlap")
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
        win.click(title, reveal(win, title))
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
    cases = {"matrix": matrix, "granularity": granularity, "startup": startup, "retry": retry, "refresh": refresh, "zoom": zoom,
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
