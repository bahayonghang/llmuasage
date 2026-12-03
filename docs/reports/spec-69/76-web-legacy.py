"""Repeat the frozen legacy Web measurements using the same machine, UTC date and fixture."""

import argparse
import json
import os
import subprocess
import sys
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
BASE = HERE / "baseline-receipt"


def workloads(requests):
    return {
        "calls": len(requests),
        "bytes": sum(r["bytes"] for r in requests),
        "endpoints": dict(Counter(r["name"] for r in requests)),
    }


def run(args):
    with TemporaryDirectory(prefix="llmusage-pair-old-") as tmp:
        work = Path(tmp)
        env = {
            **os.environ,
            "PYTHONDONTWRITEBYTECODE": "1",
            "LLMUSAGE_BENCH_REPO": str(args.repo.resolve()),
            "LLMUSAGE_BENCH_OUTPUT": str(work),
            "LLMUSAGE_BENCH_FIXTURE": str(args.fixture.resolve()),
            "LLMUSAGE_BENCH_CLI": str(args.cli.resolve()),
            "LLMUSAGE_BENCH_EDGE": str(args.edge.resolve()),
        }
        for mode in ("web", "rounds"):
            subprocess.run(
                [sys.executable, BASE / "drivers/measure.py", mode, "--tag", "pair"],
                env=env,
                check=True,
            )
        doc = json.loads((work / "pair-web/result.json").read_text("utf8"))
        cold = workloads(doc["cold"]["requests"])
        correct = next(t for t in doc["cold"]["totals"] if t["number"] == 528240)
        cold.update(correct_dom_ms=round(correct["at"], 2))
        traffic = doc["trace"]["requests"]
        visits = {}
        for action in doc["actions"]:
            visit = workloads(traffic[action["before"]["r"] : action["after"]["r"]])
            click = doc["trace"]["clicks"][action["before"]["c"]]
            assert click["trusted"]
            if click["destination"] == "session-drill":
                at = next(
                    entry["at"]
                    for entry in doc["trace"]["logs"]
                    if entry["at"] > click["start"]
                    and entry["row"] == action["first_row"]
                )
            else:
                at = click["core_at"]
            visit.update(
                correct_dom_ms=round(at - click["start"], 2),
                first_row=action["first_row"],
            )
            visits[action["name"]] = visit
        rounds = []
        for i in range(1, 6):
            r = json.loads((work / f"pair-rounds/round-{i}.json").read_text("utf8"))
            r.pop("url", None)
            r["browser"].pop("chrome", None)
            rounds.append(r)
        out = {
            "baseline": json.loads((BASE / "summary.json").read_text("utf8"))["commit"],
            "fixture_sha256": doc["fixture"],
            "started": doc["started"],
            "cold": cold,
            "visits": visits,
            "rounds": rounds,
        }
        expected = json.loads((BASE / "summary.json").read_text("utf8"))["web"]["cold"]
        cold["by_endpoint_bytes"] = {
            row["name"]: row["bytes"] for row in doc["cold"]["requests"]
        }
        out["frozen_cold_bytes"] = expected["bytes"]
        out["frozen_cold_byte_delta"] = cold["bytes"] - expected["bytes"]
        args.output.write_text(
            json.dumps(out, indent=2, ensure_ascii=False) + "\n", encoding="utf8"
        )
        assert cold["endpoints"] == expected["commands"], (cold, expected)
        assert all(row["status"] == 200 for row in doc["cold"]["requests"])
        assert sum(len(s["samples"]) for r in rounds for s in r["http"].values()) == 100
        assert all(
            r["browser"]["rapid_switch"]["active_preset"] == "all" for r in rounds
        )
        print("Legacy cold, 6 visits, 100 warmed HTTP and 20 clicks verified.")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for flag in ("repo", "cli", "fixture", "edge", "output"):
        p.add_argument("--" + flag, type=Path, required=True)
    run(p.parse_args())
