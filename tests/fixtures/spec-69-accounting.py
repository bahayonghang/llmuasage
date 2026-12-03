"""Build a small accounting / navigation oracle from the synthetic #63 SQLite schema.

The 23,040-event mother database is opened read-only. This script writes a new
directory and records expected identities at event creation, independently of
llmusage's SQL. Timestamps are UTC.
"""

import argparse
import itertools
import json
import sqlite3
from collections import defaultdict
from contextlib import closing
from datetime import datetime, timedelta
from pathlib import Path


def make_events():
    rows = []

    def add(
        key,
        source,
        when,
        canonical,
        *,
        sid=None,
        path=None,
        model="gpt-5",
        host="local",
        project="north",
        channels=(1, 0, 0, 0, 0),
        total=1,
        price="unpriced",
        usd=0,
        label=None,
    ):
        instant = datetime.fromisoformat(when)
        bucket = instant.replace(
            minute=30 * (instant.minute // 30), second=0, microsecond=0
        )
        rows.append(
            (
                canonical,
                {
                    "event_key": key,
                    "source": source,
                    "model": model,
                    "host_id": host,
                    "event_at": when,
                    "hour_start": bucket.strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "input_tokens": channels[0],
                    "cache_read_tokens": channels[1],
                    "cache_creation_tokens": channels[2],
                    "output_tokens": channels[3],
                    "reasoning_output_tokens": channels[4],
                    "total_tokens": total,
                    "cost_with_cache_usd": usd,
                    "cost_without_cache_usd": usd,
                    "pricing_status": price,
                    "pricing_source": "fixture" if price != "unpriced" else None,
                    "project_hash": project,
                    "project_label": project.title() if project else None,
                    "project_ref": project or None,
                    "provider_label": "",
                    "path_hash": "fixture-path",
                    "session_id": sid,
                    "session_label": label,
                    "source_path_hash": path,
                    "created_at": when,
                },
            )
        )

    key = "codex:shared"
    # Both local 01:15 hours on the 25-hour New York day have observations.
    add(
        "codex:exact",
        "codex",
        "2026-11-01T05:15:00Z",
        key,
        sid=" shared ",
        channels=(60, 40, 0, 30, 10),
        total=130,
        price="static",
        usd=0.125,
        label="Shared",
    )
    add(
        "codex:second-hour",
        "codex",
        "2026-11-01T06:15:00Z",
        key,
        sid="shared",
        channels=(0, 0, 3, 0, 0),
        total=5,
        label="Shared",
    )
    add(
        "claude:same-id",
        "claude",
        "2026-11-01T06:15:00Z",
        "claude:shared",
        sid="shared",
        model="sonnet",
        total=0,
        channels=(0, 0, 0, 0, 0),
        price="snapshot",
        host="lab",
        project="south",
        label="Shared",
    )
    # IDs with no usable native ID exercise each historically supported fallback.
    add(
        "omp:with-path",
        "omp",
        "2026-11-01T06:45:00Z",
        "omp:stable-path",
        sid="  ",
        path="stable-path",
        model='=synthetic,"routed"',
        project="",
        channels=(1, 2, 3, 4, 0),
        total=9,
        price="source_reported",
        usd=0.25,
    )
    for source in ["codex", "claude"]:
        for part in [1, 2]:
            add(
                f"{source}:archive:run:{part}",
                source,
                f"2026-11-01T07:0{part}:00Z",
                f"{source}:archive:run",
                model="legacy",
            )
    add(
        "single-event-fallback",
        "opencode",
        "2026-11-01T08:00:00Z",
        "single-event-fallback",
        model="long-" + "model-name-" * 12,
    )
    # One cross-day session has a ten-minute active interval followed by long gaps.
    for idx, when in enumerate(
        [
            "2026-11-01T03:55:00Z",
            "2026-11-01T04:05:00Z",
            "2026-11-02T04:59:59Z",
            "2026-11-02T05:00:00Z",
        ]
    ):
        add(f"codex:cross:{idx}", "codex", when, "codex:cross", sid="cross")
    # 55 sessions with the exact same last activity; one session has 25 same-time rows.
    for idx in range(55):
        name = f"tied-{idx:02d}"
        for row in range(25 if idx == 0 else 1):
            add(
                f"codex:tied:{idx:02d}:{row:02d}",
                "codex",
                "2026-11-01T10:10:00Z",
                f"codex:{name}",
                sid=name,
                model="ties",
                total=(55 - idx),
                channels=(55 - idx, 0, 0, 0, 0),
            )
    # [T-24h,T) for T=2026-11-02T06:07:13Z hits both incomplete half-hour buckets.
    for idx, when in enumerate(
        [
            "2026-11-01T06:07:12Z",
            "2026-11-01T06:07:13Z",
            "2026-11-02T06:07:12Z",
            "2026-11-02T06:07:13Z",
        ]
    ):
        add(
            f"codex:boundary:{idx}",
            "codex",
            when,
            "codex:boundary",
            sid="boundary",
            model="bounds",
            total=2**idx,
            channels=(2**idx, 0, 0, 0, 0),
        )
    return rows


def expected(rows):
    sessions = defaultdict(list)
    for canonical, event in rows:
        sessions[canonical].append(event)

    def session_row(item):
        canonical, events = item
        times = sorted(datetime.fromisoformat(e["event_at"]) for e in events)
        gaps = [(b - a) // timedelta(minutes=1) for a, b in itertools.pairwise(times)]
        return {
            "key": canonical,
            "tokens": sum(e["total_tokens"] for e in events),
            "active_minutes": sum(m for m in gaps if 0 < m <= 30),
            "last": max(e["event_at"] for e in events),
            "members": [
                e["event_key"]
                for e in sorted(
                    events, key=lambda e: (e["event_at"], e["event_key"]), reverse=True
                )
            ],
        }

    listing = sorted(map(session_row, sessions.items()), key=lambda s: s["key"])
    listing.sort(key=lambda s: s["last"], reverse=True)
    return {
        "events": len(rows),
        "sessions": len(sessions),
        "tokens": sum(e["total_tokens"] for _, e in rows),
        "priced": sum(e["pricing_status"] != "unpriced" for _, e in rows),
        "cost": sum(e["cost_with_cache_usd"] for _, e in rows),
        "recent": listing,
    }


def build(source, destination):
    source = source.resolve()
    with closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as original:
        check = original.execute(
            "SELECT COUNT(*), SUM(total_tokens), COUNT(*) FILTER (WHERE event_key LIKE '%:range-fixture:%') FROM usage_event"
        ).fetchone()
        if check != (23040, 528240, 23040):
            raise ValueError("expected the unmodified #63 synthetic fixture")
        destination.mkdir(parents=True, exist_ok=False)
        with closing(sqlite3.connect(destination / "llmusage.db")) as target:
            original.backup(target)
            rows = make_events()
            with target:
                target.execute("DELETE FROM usage_event")
                target.execute("DELETE FROM usage_bucket_30m")
                for _, event in rows:
                    columns = ", ".join(event)
                    params = ", ".join(":" + col for col in event)
                    target.execute(
                        f"INSERT INTO usage_event ({columns}) VALUES ({params})", event
                    )
                target.execute("""
                    INSERT INTO usage_bucket_30m (host_id, source, provider_label, model, hour_start,
                        project_hash, project_label, project_ref, input_tokens, cache_read_tokens,
                        cache_creation_tokens, output_tokens, reasoning_output_tokens, total_tokens,
                        cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                        event_count, updated_at)
                    SELECT host_id, source, provider_label, model, hour_start, project_hash,
                        MAX(project_label), MAX(project_ref), SUM(input_tokens), SUM(cache_read_tokens),
                        SUM(cache_creation_tokens), SUM(output_tokens), SUM(reasoning_output_tokens),
                        SUM(total_tokens), SUM(cost_with_cache_usd), SUM(cost_without_cache_usd),
                        CASE WHEN COUNT(DISTINCT pricing_status)=1 THEN MIN(pricing_status)
                             ELSE 'mixed' END, MAX(pricing_source), COUNT(*), MAX(created_at)
                    FROM usage_event GROUP BY host_id, source, provider_label, model, hour_start, project_hash
                """)
            assert target.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            all_expected = expected(rows)
            assert target.execute(
                "SELECT COUNT(*),SUM(total_tokens) FROM usage_event"
            ).fetchone() == (all_expected["events"], all_expected["tokens"])
            assert target.execute(
                "SELECT SUM(event_count),SUM(total_tokens) FROM usage_bucket_30m"
            ).fetchone() == (all_expected["events"], all_expected["tokens"])
    ranges = {
        "all": (None, None),
        "ny_fall_day": ("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z"),
        "rolling": ("2026-11-01T06:07:13Z", "2026-11-02T06:07:13Z"),
    }
    answers = {
        name: expected(
            [
                (c, e)
                for c, e in rows
                if (lo is None or e["event_at"] >= lo)
                and (hi is None or e["event_at"] < hi)
            ]
        )
        for name, (lo, hi) in ranges.items()
    }
    (destination / "expected.json").write_text(
        json.dumps(answers, indent=2) + "\n", encoding="utf-8"
    )
    for name, answer in answers.items():
        print(name, {key: val for key, val in answer.items() if key != "recent"})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    build(args.source, args.destination)
