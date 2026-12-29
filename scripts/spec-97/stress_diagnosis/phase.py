"""Separate private #98 control. Move the browse click to a partially committed import."""

import argparse
import json
import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

from replay import SEAL, check_inputs, fixtures, require, state

# isort: split
# replay loads the pinned script directory before this import.
import frames


def align(out):
    # The archived seed starts at 230592. Repricing changes all 230400 old
    # events, then ten shards each add 2048 new events out of 32768.
    target = 230_592 + 230_400 + 20_480
    path = out / "sandbox/user/.llmusage/llmusage.db"
    stop = time.monotonic() + 90
    prev = None
    with (
        closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db,
        (out / "change.jsonl").open("x") as f,
    ):
        while time.monotonic() < stop:
            start, end, revision, version, pricing, files = state(db)
            now = (revision, pricing, files, version)
            if now != prev:
                f.write(json.dumps([start, end, *now]) + "\n")
                if (
                    not pricing
                    and files == 64
                    and revision == target
                    and prev
                    and prev[0] == revision
                    and prev[3] != version
                ):
                    return now
                if revision > target:
                    break
                prev = now
            time.sleep(0.01)
    raise TimeoutError("missed active import phase")


class PhaseReplay(frames.Replay):
    def step(self, name, *args, **kwargs):
        if name == "sync.browse":
            self.receipt["phase_trigger"] = align(self.args.out)
        return super().step(name, *args, **kwargs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("dest", type=Path)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    from scope_window import private_desktop

    if not args.desktop:
        return private_desktop()
    exe = args.evidence.resolve() / "baseline/llmusage-native.exe"
    dest = args.dest.resolve()
    check_inputs(dest / "fixtures")
    require(
        SEAL["release"]["desktop"] == fixtures.digest(exe),
        "baseline executable mismatch",
    )
    sys.argv = [
        sys.argv[0],
        "--profile",
        "stress",
        "--scenario",
        "sync",
        "--fixtures",
        str(dest / "fixtures"),
        "--exe",
        str(exe),
        "--out",
        str(dest / "phase-1"),
        "--desktop",
        args.desktop,
    ]
    frames.Replay = PhaseReplay
    return frames.main()


if __name__ == "__main__":
    sys.exit(main())
