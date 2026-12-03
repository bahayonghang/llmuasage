"""Reconcile the stored samples. Optionally verify externally supplied baseline inputs."""
import argparse
from collections import Counter
from contextlib import closing
import hashlib
import json
import math
from pathlib import Path
import sqlite3

ROOT = Path(__file__).resolve().parent
PRESETS = ["7d", "30d", "all", "1d"]


def read(name):
    return json.loads((ROOT / name).read_text(encoding="utf-8"))


def require(actual, expected, label):
    if actual != expected:
        raise ValueError(f"{label}: expected {expected!r}, got {actual!r}")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def stats(values):
    ordered = sorted(values)
    rank = math.ceil(0.95 * len(ordered)) - 1
    return {"n": len(values), "p95": round(ordered[rank], 2),
            "min": round(ordered[0], 2), "max": round(ordered[-1], 2)}


def work(requests):
    return {"count": len(requests), "bytes": sum(r["bytes"] for r in requests),
            "request_body_bytes": sum(r["req_bytes"] for r in requests),
            "commands": dict(Counter(r["name"] for r in requests))}


def verify_cold(trace, expected):
    requests = trace["requests"]
    totals = work(requests)
    totals.update(correct_total_at_ms=round(trace["totals"][0]["at"], 2),
                  rank_available_ms=round(trace["firstRank"]["at"], 2),
                  last_http_or_ipc_body_ms=round(max(r["end"] for r in requests), 2),
                  initial_record_page=sum(r["name"] in ("logs", "api/logs") for r in requests),
                  session_ranking=sum(r["name"] in ("top_sessions", "api/sessions") for r in requests),
                  quota_calls=sum(r["name"] == "fetch_quota" for r in requests))
    # The only old session requests are the bounded ranking. Check HTTP's limit explicitly.
    for r in requests:
        if r["name"] == "api/sessions":
            require("limit=10" in r["query"], True, "old ranking limit")
    totals["dedicated_complete_session_list"] = 0
    require(totals, expected, "cold work and content marks")
    require(trace["totals"][0]["number"], 528240, "first DOM Token total")


def verify_navigation(run, expected):
    trace = run["trace"]
    rows = []
    for action in run["actions"]:
        before, after = action["before"], action["after"]
        click = trace["clicks"][before["c"]]
        require(click["trusted"], True, action["name"])
        if click["destination"] == "session-drill":
            ready = next(mark["at"] for mark in trace["logs"]
                         if mark["at"] > click["start"] and mark["row"] == action["first_row"])
        else:
            ready = click["core_at"]
        rows.append({"action": action["name"], **work(trace["requests"][before["r"]:after["r"]]),
                     "correct_dom_ms": round(ready - click["start"], 2), "first_row": action["first_row"]})
    require(rows, expected, "first visits and hot returns")


def verify_capture(rows, web, native, strict, summary, cases):
    expected_web = summary["web"]
    clicks = [click for row in rows for click in row["browser"]["clicks"]]
    require([c["preset"] for c in clicks], PRESETS * 5, "five Web rounds")
    samples = []
    for row in rows:
        for payload in row["http"].values():
            require(len(payload["samples"]), 5, "warm HTTP samples per range")
            samples.extend(payload["samples"])
    require(len(samples), 100, "HTTP sample count")
    require(stats([c["feedback_ms"] for c in clicks]), expected_web["feedback_ms"], "Web feedback")
    require(stats([c["critical_render_ms"] for c in clicks]), expected_web["range_core_dom_ms"], "Web DOM")
    require(stats([c["duration_ms"] for c in samples]), expected_web["warm_http_ms"], "Web warm API")
    require(max(c["bytes"] for c in samples), expected_web["max_uncompressed_core_bytes"], "Web max JSON")
    require(max(stats([x["duration_ms"] for x in p["samples"]])["p95"]
                for row in rows for p in row["http"].values()), expected_web["worst_per_round_per_preset_http_p95"], "Web worst subgroup")
    require([row["browser"]["rapid_switch"]["active_preset"] for row in rows], ["all"] * 5, "rapid switches")
    verify_cold(web["cold"], expected_web["cold"])
    verify_navigation(web, expected_web["navigation"])

    expected_native = summary["native"]
    verify_cold(native["cold"], expected_native["process_cold"])
    verify_cold(native["cold_utc_document"], expected_native["utc_document_cold_warm_process"])
    verify_navigation(native, expected_native["navigation"])
    trace = native["trace"]
    clicks = [c for c in trace["clicks"] if c["preset"]]
    require([c["preset"] for c in clicks], PRESETS * 5, "five native rounds")
    result = []
    for i, click in enumerate(clicks):
        begin = click["start"]
        end = clicks[i + 1]["start"] if i + 1 < len(clicks) else math.inf
        requests = [r for r in trace["requests"] if begin <= r["start"] < end]
        [core] = [r for r in requests if r["name"] == "dashboard_interactive"]
        [mark] = [m for m in trace["totals"] if begin <= m["at"] < end]
        require(click["trusted"], True, "native input")
        require(mark["number"], cases["oracle"][click["preset"]]["result"]["total_tokens"], "SQL / native DOM")
        result.append({"round": i // 4 + 1, "preset": click["preset"],
                       "feedback_ms": round(click["feedback_at"] - begin, 2),
                       "next_frame_ms": round(click["frame_at"] - begin, 2),
                       "core_ipc_ms": round(core["end"] - core["start"], 2), "core_ipc_bytes": core["bytes"],
                       "core_dom_ms": round(mark["at"] - begin, 2), "tokens": mark["number"],
                       **work(requests), "quota_calls": sum(r["name"] == "fetch_quota" for r in requests)})
    require(result, expected_native["range_raw"], "per-click native timing, calls and bytes")
    for key, distribution in expected_native["range_utc"].items():
        require(stats([row[key] for row in result]), distribution, f"native {key}")

    require(strict["timezone"], "UTC", "strict process zone")
    require(strict["viewport"], [1280, 800, 1.25], "native viewport")
    require(strict["trace"]["totals"][0]["number"], 528240, "UTC cold DOM")
    requests = strict["trace"]["requests"]
    require({r["filter"]["timezone"] for r in requests if "filter" in r}, {"UTC"}, "UTC IPC filters")
    require([r["quota"] for r in requests if r["name"] == "fetch_quota"],
            [{"hit": False, "providers": 0, "diagnostics": 0}], "UTC cold quota")
    require(len(requests), expected_native["supplemental_utc_cold"]["count"], "UTC cold IPC count")
    require(sum(r["bytes"] for r in requests), expected_native["supplemental_utc_cold"]["bytes"], "UTC cold IPC JSON")


def verify_sql(path, cases):
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.row_factory = sqlite3.Row
        require(db.execute("PRAGMA integrity_check").fetchone()[0], "ok", "SQLite integrity")
        for preset, case in cases["oracle"].items():
            fields = ("since", "until") if "since" in case else ("start_inclusive", "end_exclusive")
            row = db.execute(case["sql"], tuple(case[key] for key in fields)).fetchone()
            require(dict(row), case["result"], f"independent SQL {preset}")
        metrics = cases["oracle"]["all"]["sql"].partition(" FROM usage_event")[0][len("SELECT "):]
        for dimension in ("source", "model", "pricing_status", "pricing_source", "host_id", "project_hash"):
            query = f"SELECT {dimension}, {metrics} FROM usage_event GROUP BY {dimension} ORDER BY {dimension}"
            require([dict(row) for row in db.execute(query)], cases["dimensions"][dimension], "group " + dimension)
        query = """SELECT source, session_id, min(event_at) AS first_ts, max(event_at) AS last_ts,
                          count(*) AS records, sum(total_tokens) AS tokens
                   FROM usage_event GROUP BY source, session_id
                   ORDER BY tokens DESC, source, session_id LIMIT 1 OFFSET 101"""
        require([dict(row) for row in db.execute(query)], cases["session_outside_top"], "102nd session under stated order")
        require(db.execute("SELECT count(DISTINCT event_key) FROM usage_event").fetchone()[0],
                cases["distinct_keys"], "distinct events")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("fixture", "cli", "host", "dist"):
        parser.add_argument("--" + key, type=Path)
    args = parser.parse_args()
    for path, digest in read("checksums.json").items():
        require(sha(ROOT / path), digest, path)
    summary, inputs, cases = read("summary.json"), read("inputs.json"), read("fixture.json")
    web, native, strict = read("raw/web.json"), read("raw/native.json"), read("raw/native-cold-utc.json")
    require({web["fixture"], native["fixture"], strict["fixture"], cases["sha256"], summary["fixture_sha256"]},
            {inputs["sha256"]["fixture"]}, "fixture identity")
    require(summary["commit"], inputs["baseline"], "old commit")
    verify_capture(read("raw/web-rounds.json"), web, native, strict, summary, cases)
    print("Verified packaged file hashes, HTTP 100, Web clicks 20, native clicks 20, four cold traces and hot returns.")
    for key in ("fixture", "cli", "host"):
        value = getattr(args, key)
        if value:
            require(sha(value), inputs["sha256"][key], key)
            print("Matched external input:", key)
    if args.dist:
        for name, digest in inputs["sha256"]["dist"].items():
            require(sha(args.dist / name), digest, name)
        print("Matched native frontend assets.")
    if args.fixture:
        verify_sql(args.fixture, cases)
        print("Replayed six UTC range oracles, six dimension groupings and the exact off-ranking session.")


if __name__ == "__main__":
    main()

