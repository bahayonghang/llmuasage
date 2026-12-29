"""Confirm isolated passive import and idempotence through the locked CLI."""
import argparse
from contextlib import closing
from pathlib import Path
import sqlite3
import subprocess

from fixtures import DB, PROFILES, require, save, stage_sync, verify


def check(root, cli, output):
    info = verify(root)
    output.mkdir(parents=True)
    records = []
    for profile in PROFILES:
        folder = output / profile
        env = stage_sync(root, folder, profile)
        source = "kimi_code" if profile == "edge" else "claude"
        db = Path(env["LLMUSAGE_HOME"]) / DB
        before = info["expected"][profile]["all"]
        for run in ("first", "repeat"):
            child = subprocess.run([cli, "sync", "--source", source], cwd=folder, env=env,
                                   stdin=subprocess.DEVNULL, capture_output=True, timeout=90)
            (folder / (run + ".log")).write_bytes(child.stdout + child.stderr)
            require(child.returncode == 0, f"{profile} sync failed")
            with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
                counts = conn.execute("SELECT COUNT(*), SUM(total_tokens) FROM usage_event").fetchone()
            require(counts == (before["events"] + 32768, before["tokens"] + 425984),
                    f"{profile} {run} {counts}")
            records.append(dict(profile=profile, run=run, source=source, events=counts[0], tokens=counts[1]))
            print(records[-1], flush=True)
    save(output / "counts.json", records)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("cli", type=Path)
    parser.add_argument("new_directory", type=Path)
    args = parser.parse_args()
    check(args.fixtures.resolve(), args.cli.resolve(), args.new_directory.resolve())
