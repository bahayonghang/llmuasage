"""Check an isolated /api/statistics/distribution and /api/logs against its SQLite copy."""
import argparse
import json
import math
import re
import sqlite3
from datetime import datetime
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen


def instant(stamp):
    # Python's datetime stops at microseconds. Preserve the stored fraction separately.
    fraction = re.search(r"[.,](\d+)", stamp)
    seconds = int(datetime.fromisoformat(stamp).replace(microsecond=0).timestamp())
    return seconds, int(fraction.group(1).ljust(9, "0")[:9]) if fraction else 0


def check(total, rows):
    prices = [r["cost_with_cache_usd"] or 0 for r in rows
              if r["pricing_status"] in ("static", "snapshot", "source_reported")]
    assert total["event_count"] == len(rows)
    assert total["total_tokens"] == sum(r["total_tokens"] for r in rows)
    assert total["priced_records"] == len(prices)
    if prices:
        assert math.isclose(total["cost_usd"], sum(prices), abs_tol=1e-9)
    else:
        assert total["cost_usd"] is None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, required=True)
    parser.add_argument("--url", required=True, help="Loopback URL of the isolated local server")
    args = parser.parse_args()
    with sqlite3.connect(args.db.resolve().as_uri() + "?mode=ro", uri=True) as db:
        db.row_factory = sqlite3.Row
        rows = db.execute("""SELECT event_key, event_at, source, model, total_tokens,
                             pricing_status, cost_with_cache_usd FROM usage_event""").fetchall()
    rows.sort(key=lambda r: (instant(r["event_at"]), r["event_key"]), reverse=True)

    def read(path, **query):
        params = {"timezone": "UTC", "range": "all", **query}
        with urlopen(args.url.rstrip("/") + "/api/" + path + "?" + urlencode(params), timeout=30) as response:
            return json.load(response)

    actual = []
    cursor = {}
    while True:
        page = read("logs", page_size=20, **cursor)
        assert len(page["records"]) <= 20
        assert all(row.get("raw_json") is None for row in page["records"])
        actual.extend(row["event_key"] for row in page["records"])
        assert len(actual) <= len(rows)
        if not page.get("next_cursor"):
            break
        assert page["records"]
        cursor = {"cursor": page["next_cursor"]}
    assert actual == [row["event_key"] for row in rows]

    for metric in ("tokens", "records", "cost"):
        for split in ("model", "source"):
            data = read("statistics/distribution", metric=metric, split=split)
            ranks = data[split + "s"]
            names = {rank["name"] for rank in ranks if rank["name"] is not None}

            def belongs(row, rank):
                name = ranks[rank]["name"]
                return row[split] == name if name is not None else row[split] not in names

            for i, rank in enumerate(ranks):
                check(rank, [r for r in rows if belongs(r, i)])
            count = 0
            for i, period in enumerate(data["periods"]):
                start, end = instant(period["start_at"]), instant(period["end_at"])
                members = [r for r in rows if start <= instant(r["event_at"]) < end]
                check(period, members)
                points = [p for p in data.get("series", []) if p["period"] == i]
                assert sum(p["event_count"] for p in points) == len(members)
                for point in points:
                    check(point, [r for r in members if belongs(r, point["rank"])])
                count += len(members)
            assert count == len(rows)
    print(f"{len(rows)} ordered events and six grouped distributions match SQLite")


if __name__ == "__main__":
    main()
