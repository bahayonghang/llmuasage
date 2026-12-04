"""Profile one isolated loopback service. PERF trace entry is used only for SQL attribution."""

import argparse
import json
import re
import sqlite3
import time
from pathlib import Path
from contextlib import closing
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from urllib.parse import urlencode
from run_web_ranges import service, save


def sample(fn):
    t = time.perf_counter_ns()
    value = fn()
    return value, round((time.perf_counter_ns() - t) / 1e6, 4)


def timings(fn):
    fn()
    return [sample(fn)[1] for _ in range(5)]


def run(a):
    result = {"mode": a.mode, "python_sqlite": sqlite3.sqlite_version, "ranges": {}}
    legacy = a.mode == "legacy"
    doc = json.loads(a.oracle.read_text(encoding="utf8"))
    fixture = doc.get("oracle", doc)
    oracle = fixture["ranges"]
    with (
        TemporaryDirectory() as tmp,
        service(a.cli, a.fixture, Path(tmp)) as (url, env),
    ):
        home = Path(env["LLMUSAGE_HOME"])
        trace = home / "profile.jsonl"
        uri = (home / "llmusage.db").as_uri() + "?mode=ro"

        def connect():
            with closing(sqlite3.connect(uri, uri=True)) as c:
                c.execute(
                    "select value from meta where key='schema_version'"
                ).fetchone()

        result["python_open_schema_close_ms"] = timings(connect)
        with closing(sqlite3.connect(uri, uri=True)) as db:
            db.create_function(
                "llmusage_fraction_ns",
                1,
                lambda s: (
                    int((re.search(r"\.(\d+)", s)[1] + "000000000")[:9])
                    if "." in s
                    else 0
                ),
            )
            for key, window in [("7d", "week"), ("30d", "month"), ("all", "all")]:
                args = dict(
                    scope="interactive" if legacy else "statistics",
                    range=key,
                    window=window,
                    timezone="UTC",
                )
                if not legacy:
                    args.update(as_of=fixture["clock"])
                route = "/api/dashboard?" + urlencode(args)

                def get():
                    with urlopen(url + route) as r:
                        return sample(r.read)

                get()
                trace.write_text("")
                (body, body_ms), wall = sample(get)
                rows = [json.loads(x) for x in trace.read_text("utf8").split("\n") if x]
                trace.unlink()
                j = json.loads(body)
                exp = oracle[key]
                if legacy:
                    s = j["overview"]
                    checked = {k: v for k, v in s["total"].items() if k in exp}
                    checked["event_count"] = s["total_events"]
                    where = " WHERE hour_start>=? AND hour_start<?" if exp["lo"] else ""
                    bucket_cost = db.execute(
                        "SELECT COALESCE(SUM(cost_with_cache_usd),0) FROM usage_bucket_30m"
                        + where,
                        (exp["lo"], exp["hi"]) if where else (),
                    ).fetchone()[0]
                    assert abs(s["total_cost_usd"] - bucket_cost) < 1e-9, (
                        s["total_cost_usd"],
                        bucket_cost,
                    )
                else:
                    checked = {
                        k: j["statistics"][k] for k in exp if k not in ("lo", "hi")
                    }
                assert checked["total_tokens"] == exp["total_tokens"] and all(
                    v == exp[k] for k, v in checked.items()
                ), (key, checked, exp)
                data = result["ranges"][key] = {
                    "path": route,
                    "response_fields": list(j),
                    "metric_fields": list(j["overview" if legacy else "statistics"]),
                    "checked": checked,
                    "cost_usd": s["total_cost_usd"] if legacy else checked["cost_usd"],
                    "bytes": len(body),
                    "trace_http_ms": wall,
                    "read_body_ms": body_ms,
                    "python_json_reencode_ms": timings(
                        lambda: json.dumps(j, separators=(",", ":"))
                    ),
                    "statements": rows,
                }
                assert rows and any("usage_event" in r["sql"] for r in rows)
                for row in rows:
                    q = row["bound_sql"]
                    if (
                        re.sub(r"/\*.*?\*/|--[^\n]*", "", q, flags=re.S)
                        .lstrip()
                        .upper()
                        .startswith(("WITH", "SELECT"))
                    ):
                        row["plan"] = [
                            list(r) for r in db.execute("EXPLAIN QUERY PLAN " + q)
                        ]
                    if (
                        not legacy
                        and "COUNT(DISTINCT " in q
                        and "pricing_status='source_reported'" in q
                    ):
                        identity_start = q.index("COUNT(DISTINCT ")
                        day_start = q.index("COUNT(DISTINCT ", identity_start + 1)
                        day_end = q.index("COUNT(*) FILTER", day_start)
                        trials = {
                            "full": q,
                            "without_identity": q[:identity_start]
                            + "0, "
                            + q[day_start:],
                            "without_identity_and_day": q[:identity_start]
                            + "0, 0, "
                            + q[day_end:],
                        }
                        data["ablations"] = {
                            name: {
                                "sql": sql,
                                "python_sqlite_ms": timings(
                                    lambda: db.execute(sql).fetchone()
                                ),
                            }
                            for name, sql in trials.items()
                        }
                print(a.mode, key, wall, len(rows), flush=True)
    save(a.output, result)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--mode", required=True)
    for key in ["cli", "fixture", "oracle", "output"]:
        p.add_argument("--" + key, type=Path, required=True)
    run(p.parse_args())
