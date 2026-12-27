"""Measure one independent old/both-build interval per round; never opens the original for writes."""
import argparse
import hashlib
import json
import sqlite3
import statistics
import subprocess
import sys
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

PATHS = ("summary.all", "duration", "recent.2")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def expected(db):
    # #63 defines exactly 16 consecutive one-minute events per named session.
    # The IDs and token amounts come from raw rows, not a client response.
    sessions = db.execute("""
        SELECT source || ':' || session_id, SUM(total_tokens), MAX(event_at),
               COUNT(*), COUNT(DISTINCT event_at), MAX(unixepoch(event_at))-MIN(unixepoch(event_at))
        FROM usage_event GROUP BY source, session_id ORDER BY 1
    """).fetchall()
    if (len(sessions) != 1440 or sum(row[1] for row in sessions) != 528240
            or any(row[3:] != (16, 16, 900) for row in sessions)):
        raise ValueError("Expected #63 main fixture with 1440 complete named sessions")
    recent = sorted(sessions, key=lambda row: row[2], reverse=True)
    if recent[0][2] != "2026-12-03T23:15:00Z":
        raise ValueError("Wrong reference day")
    return {
        "summary.all": [23040, 1440, 528240, 298320, 23040, 34560, 160800, 11520],
        "duration": [[key, tokens, 15] for key, tokens, *_ in sessions[:10]],
        # The public cursor uses nanosecond precision, including integral seconds.
        "recent.2": [[key, tokens, at.removesuffix("Z") + ".000000000Z"]
                     for key, tokens, at, *_ in recent[20:40]],
    }


def main(args):
    if args.rounds < 1:
        raise ValueError("Expected at least one round")
    binaries = {"old": args.old}
    if args.candidate:
        binaries["candidate"] = args.candidate
    stats = {label: {name: [] for name in PATHS} for label in binaries}
    with args.out.open("x", encoding="utf-8") as output, TemporaryDirectory() as folder:
        def record(**fields):
            print(json.dumps(fields, separators=(",", ":")), file=output, flush=True)

        record(database=sha(args.database), programs={k: sha(v) for k, v in binaries.items()},
               reference="2026-12-03T12:00:00Z", system=args.system, rounds=args.rounds)
        with closing(sqlite3.connect(args.database.as_uri() + "?mode=ro&immutable=1", uri=True)) as source:
            answers = expected(source)
            record(oracle=answers)
            for n in range(args.rounds):
                for label, program in binaries.items():
                    runtime = Path(folder) / f"{n}-{label}"
                    runtime.mkdir()
                    with closing(sqlite3.connect(runtime / "llmusage.db")) as db:
                        source.backup(db)
                    attempt = {"round": n + 1, "build": label}
                    record(**attempt, started=True)
                    try:
                        result = subprocess.run([program, runtime], capture_output=True, timeout=60, check=True)
                        rows = [json.loads(line) for line in result.stdout.splitlines()]
                        record(**attempt, observations=rows)
                        for phase in ("warmup", "sample"):
                            actual = [r for r in rows if r["phase"] == phase]
                            if [r["path"] for r in actual] != list(PATHS):
                                raise ValueError(f"Incomplete {phase}")
                            for row in actual:
                                name = row["path"]
                                if row["value"] != answers[name] or not 0 < row["open_ns"] < row["total_ns"]:
                                    raise ValueError(f"Invalid {phase}: {name}")
                                if phase == "sample":
                                    stats[label][name].append(row["total_ns"])
                    except (ValueError, KeyError, subprocess.SubprocessError) as exc:
                        record(**attempt, failed=type(exc).__name__)
                        raise
        for label, paths in stats.items():
            for name, values in paths.items():
                p95 = sorted(values)[(95 * len(values) + 99) // 100 - 1]
                record(build=label, path=name, count=len(values), p95_ns=p95, median_ns=statistics.median(values))
                print(label, name, "n", len(values), "p95 ms", p95 / 1e6)
        if args.rounds < 20:
            print("Smoke only: fewer than 20 samples", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("old", "candidate", "database", "out"):
        parser.add_argument("--" + name, type=lambda p: Path(p).resolve(), required=name != "candidate")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--system", required=True, help="Isolated system and environment record identifier")
    main(parser.parse_args())
