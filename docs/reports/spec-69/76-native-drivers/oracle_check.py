"""Repeat the independent nine selections through the candidate's real Windows IPC."""
from contextlib import closing, ExitStack
from datetime import datetime
import json
from pathlib import Path
import runpy
import sqlite3
import sys
from unittest.mock import patch

from host import arguments, open_host, save_json

REPORTS = Path(__file__).resolve().parents[1]


def receipt_driver(name, options, stack):
    # Reuse the published independent checks with their normal CLI configuration.
    with patch.object(sys, "argv", [name, *map(str, options)]):
        module = runpy.run_path(str(REPORTS / name))
    if "workspace" in module:
        stack.callback(module["workspace"].cleanup)
    return module


def detail_check(call, case, event_rows, instant, check):
    selection, sessions = case["query"], case["session"]
    wanted = [event_rows[key] for session in sessions.values() for key in session["members"]]
    wanted.sort(key=lambda row: (instant(row["event_at"]), row["event_key"]), reverse=True)
    keys, cursor = [], {}
    while True:
        page = call("logs", selection, page_size=20, **cursor)
        keys.extend(row["event_key"] for row in page["records"])
        assert all(row.get("raw_json") is None for row in page["records"])
        if not page.get("next_cursor"):
            break
        assert page["records"] and len(keys) <= len(wanted)
        cursor = {"cursor":page["next_cursor"]}
    assert keys == [row["event_key"] for row in wanted]

    for metric in ("tokens", "records", "cost"):
        for split in ("model", "source"):
            data = call("statistics_distribution", selection, metric=metric, split=split)
            ranks = data[split + "s"]
            names = {rank["name"] for rank in ranks if rank["name"] is not None}

            def belongs(row, rank):
                name = ranks[rank]["name"]
                return row[split] == name if name is not None else row[split] not in names

            for index, rank in enumerate(ranks):
                check(rank, [row for row in wanted if belongs(row, index)])
            count = 0
            for index, period in enumerate(data["periods"]):
                start, end = instant(period["start_at"]), instant(period["end_at"])
                members = [row for row in wanted if start <= instant(row["event_at"]) < end]
                check(period, members)
                points = [point for point in data.get("series", []) if point["period"] == index]
                assert sum(point["event_count"] for point in points) == len(members)
                for point in points:
                    check(point, [row for row in members if belongs(row, point["rank"])])
                count += len(members)
            assert count == len(wanted)

    expected = sorted(sorted(sessions), key=lambda key:datetime.fromisoformat(sessions[key]["last"]), reverse=True)
    seen, cursor, sizes = [], {}, []
    while True:
        page = call("recent_sessions", selection, page_size=13, **cursor)
        sizes.append(len(page["rows"]))
        for row in page["rows"]:
            key = row["session_id"]
            seen.append(key)
            expected_row = sessions[key]
            assert all(row[k] == expected_row[k] for k in ("event_count","priced_records","total_tokens"))
            assert row["cost_usd"] == (expected_row["cost_usd"] or 0)
            assert datetime.fromisoformat(row["last_event_at"]) == datetime.fromisoformat(expected_row["last"])
        if not page["next_cursor"]:
            break
        assert page["rows"] and len(seen) <= len(expected)
        cursor = {"cursor":page["next_cursor"]}
    assert seen == expected
    return {"ordered_event_keys":keys, "distribution_combinations":6, "recent_ids":seen, "recent_page_sizes":sizes}


if __name__ == "__main__":
    args = arguments(__doc__)
    assert args.mode == "interaction" and args.oracle
    with open_host(args) as (page, env, proc, metadata), ExitStack() as stack:
        options = ["--baseline",args.package,"--fixture",args.oracle,"--dist",args.dist,"--output",args.output]
        summary = receipt_driver("72-native.py", [*options,"--host",args.host], stack)
        sessions = receipt_driver("74-verify.py", ["native",*options,"--bin",args.host.parent], stack)
        details = runpy.run_path(str(REPORTS / "73-reconcile.py"))
        views = json.loads((args.oracle / "views-oracle.json").read_text("utf8"))
        database = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as connection:
            connection.row_factory = sqlite3.Row
            rows = {r["event_key"]:r for r in connection.execute("SELECT * FROM usage_event")}
        seq = iter(range(200000, 300000))
        def call(name, selection, **options):
            request = {"request_id":next(seq), "filter":selection, **options}
            return page.evaluate("([name,request])=>window.__TAURI_INTERNALS__.invoke(name,{request})", [name,request])
        observed = {"runtime":metadata, "overview":summary["verify_native"](page, views), "sessions":sessions["verify"](call)}
        observed["records_and_recent"] = {name:detail_check(call, case, rows, details["instant"], details["check"])
                                            for name,case in sessions["oracle"].items()}
        observed["rendered_overview"] = summary["rendered_cases"](page, {k:v for k,v in views.items() if k != "codex_130"})
        # The global range picker cannot express both a moving cutoff and drilled absolute dates.
        # The complete selection above used all 96 events. Reuse #72's isolated one-event UI control.
        with closing(sqlite3.connect(database)) as working_copy, working_copy:
            working_copy.execute("DELETE FROM usage_event WHERE event_key <> ?", ("codex:exact",))
            assert working_copy.execute("SELECT event_key,total_tokens FROM usage_event").fetchall() == [("codex:exact",130)]
        singleton = views["codex_130"]
        custom = {**singleton, "query":{**singleton["query"], "range":"custom"}}
        reading = summary["rendered_cases"](page, {"codex_130":custom})["codex_130"]
        observed["rendered_single_event_copy"] = {"event_key":"codex:exact", "range":"custom", **reading}
        save_json(args.output / "76-native-oracle.json", observed)
