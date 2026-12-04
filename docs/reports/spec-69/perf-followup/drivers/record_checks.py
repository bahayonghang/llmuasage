"""Verify visible native record selections against direct event queries on the edge fixture."""

from pathlib import Path
from collections import Counter
import sqlite3
import sys
from contextlib import closing

sys.path.insert(0, str(Path("docs/reports/spec-69/76-native-drivers").resolve()))
from host import arguments, open_host, requests, save_json, settled
from interaction import rows_equal, total

a = arguments(__doc__)
with (
    open_host(a) as (page, env, proc, meta),
    closing(
        sqlite3.connect(a.database.resolve().as_uri() + "?mode=ro", uri=True)
    ) as db,
):
    steps = {}

    def check(tag, where="", args=(), offset=0):
        rows = db.execute(
            "SELECT event_key,total_tokens FROM usage_event "
            + where
            + " ORDER BY julianday(event_at) DESC,event_key DESC",
            args,
        ).fetchall()
        expected = [r[0] for r in rows[offset : offset + 20]]
        rows_equal(page, expected)
        amount = sum(r[1] for r in rows)
        page.wait_for_function(
            "v=>document.querySelector('.record-subtotals dd')?.textContent.replace(/,/g,'')===v",
            arg=str(amount),
        )
        settled(page)
        steps[tag] = {"rows": expected, "events": len(rows), "tokens": amount}

    total(page, 3028)
    page.get_by_test_id("nav-records").click()
    check("first")
    page.locator("#source-filter").select_option("codex")
    check("source", "WHERE source=?", ("codex",))
    page.locator("#source-filter").select_option("")
    check("all_sources")
    page.locator("#record-chart [data-rank]").filter(has_text="gpt-5").first.press(
        "Enter"
    )
    check("rank_model", "WHERE model=?", ("gpt-5",))
    page.locator("#record-chart [data-undo]").press("Enter")
    check("undo_rank")
    page.wait_for_function(
        "document.activeElement?.matches('[data-rank]') && document.activeElement.textContent.includes('gpt-5')"
    )
    day = "2026-11-02"
    page.locator(f'#heatmap [data-date="{day}"]').press("Enter")
    check("calendar", "WHERE date(event_at)=?", (day,))
    page.locator(".record-drill button").last.press("Enter")
    check("undo_calendar")
    page.wait_for_function("v=>document.activeElement?.dataset.date===v", arg=day)
    for offset in (20, 40, 60, 80):
        page.get_by_test_id("logs-next").press("Enter")
        check("page_" + str(offset // 20 + 1), offset=offset)
    assert page.get_by_test_id("logs-next").count() == 0
    page.get_by_test_id("nav-overview").click()
    total(page, 3028)
    settled(page)
    calls = Counter(r["name"] for r in requests(page))
    assert not any("quota" in name for name in calls)
    save_json(
        a.output / "native-record-checks.json",
        {"steps": steps, "returned_total": 3028, "ipc": dict(calls), "runtime": meta},
    )
