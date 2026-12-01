"""Make the range-feedback benchmark profile from a pristine 96-row docs dashboard.

python tests/fixtures/spec-63-ranges.py SOURCE/llmusage.db NEW_DIRECTORY YYYY-MM-DD
The date is the UTC day of measurement. Both the input and built profile are synthetic.
"""
import argparse
from contextlib import closing
from datetime import date, timedelta
from pathlib import Path
import sqlite3


def insert_rows(db, table, rows):
    columns = list(rows[0])
    placeholders = ", ".join("?" for _ in columns)
    db.executemany(
        f"INSERT INTO {table} ({', '.join(columns)}) VALUES ({placeholders})",
        ([row[key] for key in columns] for row in rows),
    )


def build(source, destination, last_day):
    with closing(sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True)) as original:
        original.row_factory = sqlite3.Row
        events = list(original.execute("SELECT * FROM usage_event ORDER BY event_at"))
        buckets = list(original.execute("SELECT * FROM usage_bucket_30m ORDER BY hour_start"))
        if ([row["event_key"] for row in events] !=
                [f"{('codex', 'claude', 'opencode')[i % 3]}:fixture:{i}" for i in range(96)]
                or len(buckets) != 96):
            raise ValueError("expected the unchanged 96-row docs_dashboard_serve sample")
        destination.mkdir(parents=True, exist_ok=False)
        with closing(sqlite3.connect(destination / "llmusage.db")) as db:
            original.backup(db)
            with db:
                db.execute("DELETE FROM usage_event")
                db.execute("DELETE FROM usage_bucket_30m")
                for day in range(60):
                    current = last_day - timedelta(days=59 - day)
                    event_batch, bucket_batch = [], []
                    for hour in range(24):
                        index = (day % 4) * 24 + hour
                        event, bucket = dict(events[index]), dict(buckets[index])
                        prefix = f"{current.isoformat()}T{hour:02d}"
                        hour_start = f"{prefix}:00:00Z"
                        bucket.update(hour_start=hour_start, updated_at=hour_start)
                        for key in bucket:
                            if key.endswith("_tokens") or key.startswith("cost_") or key == "event_count":
                                bucket[key] *= 16
                        bucket_batch.append(bucket)
                        for minute in range(16):
                            ts = f"{prefix}:{minute:02d}:00Z"
                            key = f"{event['source']}:range-fixture:{day}:{hour}:{minute}"
                            event_batch.append(dict(event, event_key=key, hour_start=hour_start,
                                                    event_at=ts, created_at=ts, session_id=f"range-{day}-{hour}"))
                    insert_rows(db, "usage_event", event_batch)
                    insert_rows(db, "usage_bucket_30m", bucket_batch)
            if db.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
                raise ValueError("benchmark fixture did not pass integrity_check")
            for name in ("usage_event", "usage_bucket_30m"):
                print(name, db.execute(f"SELECT count(*), sum(total_tokens) FROM {name}").fetchone())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("through", type=date.fromisoformat)
    args = parser.parse_args()
    build(args.source, args.destination, args.through)
