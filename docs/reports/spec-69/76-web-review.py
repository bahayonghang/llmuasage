"""Replay the #76 history fix and compare real Edge CSV downloads with the global selection."""

import argparse
import base64
import csv
import hashlib
import io
import json
import runpy
import sqlite3
import tempfile
from contextlib import closing
from datetime import datetime
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright

AS_OF = "2026-11-02T06:07:13Z"
ALL = f"range=all&timezone=UTC&as_of={AS_OF}"
TODAY = ALL.replace("range=all", "range=today")
MODEL = "gpt-5"
SESSION = "codex:boundary"


def capture(visit):
    expect(
        visit.page.locator(
            "#dashboard-load :is([data-phase=error],[data-phase=core],[data-phase=secondary]):visible"
        )
    ).to_have_count(0)
    visit.settled()
    page = visit.page
    return {
        "location": page.evaluate("location.search + location.hash"),
        "history_filters": page.evaluate("(history.state?.recordTrail || []).map(x => x.filter)"),
        "record_keys": page.locator("[data-log-key]").evaluate_all("rows => rows.map(r => r.dataset.logKey)"),
        "subtotal": page.locator("#record-chart .record-subtotals dd").all_inner_texts(),
        "undo": page.locator("#record-chart [data-undo]").count(),
        "last_log_request": next((p for p in reversed(visit.api()) if urlsplit(p).path == "/api/logs"), None),
    }


def history(browser, origin, visit_type, navigate, model_expected, all_expected):
    v = visit_type(browser, origin)
    page = v.page
    v.open("?" + ALL + "#records")
    page.locator("#record-chart [data-rank]").filter(has_text=MODEL).press("Enter")
    expect(page.locator("[data-log-key]")).to_have_count(len(model_expected))
    initial = capture(v)
    navigate(page, "overview")
    page.locator("#filter-model").fill("spec69-missing-model")
    page.locator("#filters-apply").click()
    expect(page.locator("#overview-total")).to_have_text("0")
    changed = capture(v)

    page.go_back()
    expect(page.locator("[data-log-key]").first).to_be_visible()
    back = capture(v)
    page.go_forward()
    expect(page.locator("#overview-total")).to_have_text("0")
    forward = capture(v)
    page.go_back()
    expect(page.locator("[data-log-key]").first).to_be_visible()
    back_again = capture(v)
    if back_again["undo"]:
        page.locator("#record-chart [data-undo]").press("Enter")
        expect(page.locator("[data-log-key]")).to_have_count(20)
        undo = capture(v)
        page.go_forward()
        expect(page.locator("#record-chart [data-undo]")).to_be_visible()
        forward_drill = capture(v)
    else:
        undo = None
        forward_drill = None
    checks = {
        "initial_drill": initial["record_keys"] == model_expected,
        "restored_back": back["record_keys"] == model_expected
        and back["history_filters"] == [{"model": MODEL}],
        "restored_forward": forward["location"] == changed["location"]
        and "model=spec69-missing-model" in forward["location"],
        "restored_second_back": back_again["record_keys"] == model_expected and back_again["undo"] == 1,
        "undo_parent": bool(
            undo and undo["record_keys"] == all_expected[:20] and not undo["history_filters"]
        ),
        "forward_drill": bool(forward_drill and forward_drill["record_keys"] == model_expected),
    }
    page.close()
    return {
        "initial": initial,
        "changed": changed,
        "back": back,
        "forward": forward,
        "second_back": back_again,
        "undo_parent": undo,
        "forward_drill": forward_drill,
        "checks": checks,
    }


def download(v, selection, expected_records, expected_bytes=None):
    if expected_records is not None:
        expect(v.page.locator("#record-chart .record-subtotals dd").first).to_have_text(
            f"{sum(r[3] for r in expected_records):,}"
        )
        expect(v.page.locator("[data-log-key]")).to_have_count(min(20, len(expected_records)))
    state = capture(v)
    page = v.page
    before = len(v.api())
    with page.expect_download() as capture_file:
        page.locator("#btn-export").press("Enter")
    file = capture_file.value
    assert file.failure() is None
    data = Path(file.path()).read_bytes()
    assert data.startswith(b"\xef\xbb\xbf") and data.count(b"\xef\xbb\xbf") == 1
    content = data.decode("utf-8-sig")
    assert "\n" not in content.replace("\r\n", "") and "\r" not in content.replace("\r\n", "")
    sections = [
        list(csv.reader(io.StringIO(block, newline=""), strict=True)) for block in content.split("\r\n\r\n")
    ]
    summary = dict(sections[0][2:])
    assert (int(summary["Requests"]), int(summary["Token usage"])) == (
        len(selection),
        sum(row[3] for row in selection),
    ), summary
    if expected_bytes is not None:
        assert data == expected_bytes
    if expected_records is not None:
        assert state["record_keys"] == [row[0] for row in expected_records[:20]], state
        assert [int(value.replace(",", "")) for value in state["subtotal"][:2]] == [
            sum(row[3] for row in expected_records),
            len(expected_records),
        ]
    calls = v.api()[before:]
    assert all(urlsplit(path).path not in ("/api/logs", "/api/statistics/recent-sessions") for path in calls)
    assert not v.errors
    page.close()
    return data, {
        "page": state,
        "export_http": calls,
        "summary": summary,
        "file": file.suggested_filename,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "crlf": content.count("\r\n"),
    }


def exports(browser, origin, visit_type, records, golden, files):
    def visit(query=ALL, view="records"):
        v = visit_type(browser, origin)
        v.open("?" + query + "#" + view)
        return v

    result = {}

    def record(name, v, selection, visible, reference=None):
        data, result[name] = download(v, selection, visible, reference)
        if name in ("all", "global_model_overview"):
            files.mkdir(parents=True, exist_ok=True)
            (files / (name + ".csv")).write_bytes(data)
        return data

    full = record("all", visit(), records, records, golden)
    model = [r for r in records if r[1] == MODEL]
    v = visit(view="overview")
    v.page.locator(f'[data-stat-filter=model][data-value="{MODEL}"]').press("Enter")
    expect(v.page.locator("#overview-total")).to_have_text("139")
    global_model = record("global_model_overview", v, model, None)
    record("global_model_records", visit(ALL + "&model=" + MODEL), model, model, global_model)
    v = visit()
    v.page.locator("#record-chart [data-rank]").filter(has_text=MODEL).press("Enter")
    record("transient_model", v, records, model, full)

    v = visit()
    v.page.locator("[data-split=source]").press("Enter")
    v.page.locator("#record-chart [data-rank]").filter(has_text="codex").press("Enter")
    record("transient_source", v, records, [r for r in records if r[2] == "codex"], full)

    v = visit()
    v.page.locator('#calendar-heatmap [data-date="2026-11-01"]').press("Enter")
    record("transient_day", v, records, [r for r in records if r[4].date().isoformat() == "2026-11-01"], full)

    v = visit(view="sessions")
    v.page.locator('[data-recent-id="' + SESSION + '"]').press("Enter")
    record("transient_session", v, records, [r for r in records if r[5] == SESSION], full)

    today = [r for r in records if r[4].date().isoformat() == "2026-11-02"]
    day_export = record("global_today", visit(TODAY), today, today)
    v = visit(TODAY)
    v.page.locator(".record-plot button").first.press("Enter")
    drill = v.page.evaluate("history.state.recordTrail.at(-1).filter")
    start, end = [datetime.fromisoformat(drill[k]) for k in ("start_at", "end_at")]
    record("transient_hour", v, today, [r for r in today if start <= r[4] < end], day_export)

    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reports", type=Path, default=Path(__file__).resolve().parent)
    for name in ("cli", "db", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--expect-history", choices=["red", "green"], required=True)
    args = parser.parse_args()
    report = args.reports.resolve()
    views = runpy.run_path(str(report / "76-web-views.py"))
    visit = runpy.run_path(str(report / "76-compatibility.py"))["Visit"]
    facts = runpy.run_path(str(report.parents[2] / "tests/fixtures/spec-69-accounting.py"))["make_events"]()
    identity = {event["event_key"]: key for key, event in facts}
    db = args.db.resolve()
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        query = "SELECT event_key,model,source,total_tokens,event_at FROM usage_event"
        records = [
            (*row[:4], datetime.fromisoformat(row[4]), identity[row[0]]) for row in conn.execute(query)
        ]
    records.sort(key=lambda r: (r[4], r[0]), reverse=True)
    assert len(records) == 96 and sum(r[3] for r in records) == 3028
    old = json.loads((report / "baseline-receipt/edge-csv.json").read_text(encoding="utf8"))
    golden = base64.b64decode(old["golden_base64"]).replace(b"Sessions,66\r\n", b"Sessions,63\r\n")
    with (
        tempfile.TemporaryDirectory(prefix="llmusage-76-reviewed-") as temp,
        views["serve"](args.cli.resolve(), db, Path(temp)) as (origin, env),
        sync_playwright() as pw,
    ):
        browser = pw.chromium.launch(
            channel="msedge", headless=True, env=env, args=["--disable-background-networking"]
        )
        try:
            run = {
                "revision": args.revision,
                "edge": browser.version,
                "viewport": [1440, 900],
                "db_sha256": views["sha"](db),
                "cli_sha256": views["sha"](args.cli),
            }
            run["history"] = history(
                browser,
                origin,
                visit,
                views["navigate"],
                [r[0] for r in records if r[1] == MODEL],
                [r[0] for r in records],
            )
            run["exports"] = exports(browser, origin, visit, records, golden, args.output.with_suffix(""))
        finally:
            browser.close()
    args.output.write_text(json.dumps(run, ensure_ascii=False, indent=2) + "\n", encoding="utf8")
    checks = run["history"]["checks"]
    expected = {"initial_drill", "restored_forward"} if args.expect_history == "red" else set(checks)
    assert {k for k, ok in checks.items() if ok} == expected, checks
    print(f"{args.expect_history}: {checks}; {len(run['exports'])} real downloads")


if __name__ == "__main__":
    main()
