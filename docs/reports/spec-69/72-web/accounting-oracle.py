"""Independent event-level SQL totals and drill memberships for the 96-row #69 fixture."""

import argparse
from contextlib import closing
from datetime import datetime
import json
from pathlib import Path
import sqlite3
from zoneinfo import ZoneInfo


T = "2026-11-02T06:07:13Z"
CASES = {
    "all": ({}, []),
    "codex": ({"source": "codex"}, [("source", "codex")]),
    "unpriced": (
        {"model": "ties", "host_id": "local", "project_hash": "north"},
        [("model", "ties"), ("host_id", "local"), ("project_hash", "north")],
    ),
    "priced_zero": ({"model": "sonnet"}, [("model", "sonnet")]),
    "reported": ({"source": "omp"}, [("source", "omp")]),
    "empty": ({"model": "fixture-absent"}, [("model", "fixture-absent")]),
    "rolling": ({"range": "rolling24h", "as_of": T}, []),
    "fall_day": ({"range": "today", "as_of": "2026-11-01T17:00:00Z"}, []),
    "codex_130": (
        {
            "range": "rolling24h",
            "as_of": "2026-11-01T05:30:00Z",
            "since": "2026-11-01",
            "until": "2026-11-01",
            "timezone": "America/Lima",
            "source": "codex",
            "model": "gpt-5",
        },
        [("source", "codex"), ("model", "gpt-5")],
    ),
}
SUMMARY = """
SELECT COUNT(*) AS events, COUNT(DISTINCT canonical) AS sessions, COUNT(DISTINCT local_day) AS active_days,
       COALESCE(SUM(total_tokens),0) AS tokens, COALESCE(SUM(input_tokens),0) AS input,
       COALESCE(SUM(cache_read_tokens),0) AS cache_read, COALESCE(SUM(cache_creation_tokens),0) AS cache_write,
       COALESCE(SUM(output_tokens),0) AS output, COALESCE(SUM(reasoning_output_tokens),0) AS reasoning,
       COALESCE(SUM(MAX(total_tokens-input_tokens-cache_read_tokens-cache_creation_tokens-output_tokens,0)),0) AS unclassified,
       COALESCE(SUM(MAX(input_tokens+cache_read_tokens+cache_creation_tokens+output_tokens-total_tokens,0)),0) AS excess,
       COUNT(*) FILTER (WHERE pricing_status != 'unpriced') AS priced,
       COALESCE(SUM(cost_with_cache_usd) FILTER (WHERE pricing_status != 'unpriced'),0) AS known_usd
"""


def evaluate(fixture):
    annotated = json.loads((fixture / "expected.json").read_text(encoding="utf8"))[
        "all"
    ]["recent"]
    rows = [(key, row["key"]) for row in annotated for key in row["members"]]
    result = {}
    with closing(
        sqlite3.connect((fixture / "llmusage.db").as_uri() + "?mode=ro", uri=True)
    ) as conn:
        conn.row_factory = sqlite3.Row
        conn.execute(
            "CREATE TEMP TABLE sessions (event_key TEXT PRIMARY KEY, canonical TEXT NOT NULL)"
        )
        conn.executemany("INSERT INTO sessions VALUES (?,?)", rows)
        for name, (query, filters) in CASES.items():
            zone = ZoneInfo(query.get("timezone", "America/New_York"))
            conn.create_function(
                "local_day",
                1,
                lambda ts: (
                    datetime.fromisoformat(ts).astimezone(zone).date().isoformat()
                ),
            )
            conn.create_function(
                "local_hour",
                1,
                lambda ts: (
                    datetime.fromisoformat(ts)
                    .astimezone(zone)
                    .replace(minute=0, second=0, microsecond=0)
                    .isoformat()
                ),
            )
            conn.execute("DROP TABLE IF EXISTS temp.selection")
            limits = {
                "rolling": ("2026-11-01T06:07:13Z", T),
                "fall_day": ("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z"),
                "codex_130": ("2026-11-01T05:00:00Z", "2026-11-01T05:30:00Z"),
            }.get(name)
            where = [f"{col} = ?" for col, _ in filters]
            values = [val for _, val in filters]
            if limits:
                where += ["event_at >= ?", "event_at < ?"]
                values.extend(limits)
            conn.execute(
                "CREATE TEMP TABLE selection AS SELECT e.*, s.canonical,local_day(event_at) AS local_day,local_hour(event_at) AS local_hour FROM usage_event e JOIN sessions s USING(event_key) WHERE "
                + " AND ".join(where or ["1"]),
                values,
            )
            entry = {"query": {"range": "all", "timezone": "America/New_York", **query}}
            summary = dict(conn.execute(SUMMARY + " FROM selection").fetchone())
            inputs = summary["input"] + summary["cache_read"] + summary["cache_write"]
            summary["cache_read_share"] = (
                (summary["cache_read"] / inputs) if inputs else None
            )
            entry["summary"] = summary
            for axis in ("source", "model", "local_day", "local_hour"):
                entry[axis] = [
                    dict(row)
                    for row in conn.execute(
                        f"SELECT {axis},COUNT(*) events,SUM(total_tokens) tokens,COUNT(*) FILTER(WHERE pricing_status!='unpriced') priced,COALESCE(SUM(cost_with_cache_usd) FILTER(WHERE pricing_status!='unpriced'),0) known_usd FROM selection GROUP BY {axis} ORDER BY tokens DESC,{axis}"
                    )
                ]
            entry["keys"] = [
                r[0]
                for r in conn.execute(
                    "SELECT event_key FROM selection ORDER BY event_at DESC,event_key DESC"
                )
            ]
            result[name] = entry
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "fixture",
        type=Path,
        help="Directory produced by tests/fixtures/spec-69-accounting.py",
    )
    parser.add_argument(
        "output",
        type=Path,
        help="Destination for expected metrics and event memberships",
    )
    args = parser.parse_args()
    expected = evaluate(args.fixture.resolve())
    args.output.write_text(
        json.dumps(expected, indent=2, ensure_ascii=False) + "\n", encoding="utf8"
    )
