"""Collect five Web range rounds with a parameterized clock and independent SQL oracle verification."""

import argparse
import hashlib
import json
import math
import os
import shutil
import socket
import statistics
import subprocess
import sys
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

REPO = Path(__file__).resolve().parents[5]
BASE = REPO / "docs" / "reports" / "spec-69" / "baseline-receipt"


def digest(file):
    with Path(file).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, value):
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(
        json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf8"
    )


def percentile(values, q=0.95):
    s = sorted(values)
    return round(s[math.ceil(q * len(s)) - 1], 2)


def median_val(values):
    return round(statistics.median(values), 2)


@contextmanager
def service(exe, fixture, work):
    os.environ.update(
        LLMUSAGE_BENCH_OUTPUT=str(work), LLMUSAGE_BENCH_FIXTURE=str(fixture)
    )
    drivers = str(BASE / "drivers")
    if drivers not in sys.path:
        sys.path.insert(0, drivers)
    from common import FLAGS, backup, isolate, stop, wait_url

    env = isolate("web")
    backup(fixture, Path(env["LLMUSAGE_HOME"]) / "llmusage.db")
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    with (work / "serve.log").open("w", encoding="utf8") as log:
        process = subprocess.Popen(
            [str(exe), "serve", "--no-open", "--port", str(port)],
            env=env,
            stdout=log,
            stderr=log,
            creationflags=FLAGS,
        )
        try:
            wait_url(origin + "/api/health")
            yield origin, env
        finally:
            stop(process)


def verify(out, oracle_path: Path):
    oracle_doc = json.loads(oracle_path.read_text("utf8"))
    oracle = oracle_doc.get("oracle", oracle_doc)["ranges"]
    expected = {k: v["total_tokens"] for k, v in oracle.items()}
    assert len(out["rounds"]) == 5
    totals = {k: [] for k in expected}
    bytes_by_range = {k: [] for k in expected}
    clicks, all_bytes = [], []
    for run in out["rounds"]:
        assert set(expected) == set(run["http"]), (set(expected), set(run["http"]))
        for key, stats in run["http"].items():
            assert len(stats["samples"]) == 5
            for sample in stats["samples"]:
                assert sample["total_tokens"] == expected[key], (
                    key,
                    sample["total_tokens"],
                    expected[key],
                )
                totals[key].append(sample["duration_ms"])
                bytes_by_range[key].append(sample["bytes"])
                all_bytes.append(sample["bytes"])
        actions = run["browser"]["clicks"]
        assert [a["preset"] for a in actions] == [
            "7d",
            "30d",
            "all",
            "today",
            "rolling24h",
        ]
        assert all(a["visible_tokens"] == expected[a["preset"]] for a in actions)
        assert run["browser"]["rapid_switch"]["active_preset"] == "all"
        clicks.extend(actions)

    comparable = [n for k in ("7d", "30d", "all") for n in totals[k]]
    p95_by_range = {k: percentile(v) for k, v in totals.items()}
    med_by_range = {k: median_val(v) for k, v in totals.items()}
    max_bytes_by_range = {k: max(v) for k, v in bytes_by_range.items()}
    summary = {
        "http_samples": len(all_bytes),
        "comparable_http_samples": len(comparable),
        "comparable_median_ms": median_val(comparable),
        "comparable_p95_ms": percentile(comparable),
        "click_samples": len(clicks),
        "median_by_range_ms": med_by_range,
        "p95_by_range_ms": p95_by_range,
        "max_bytes_by_range": max_bytes_by_range,
        "http_p95_ms": percentile([n for group in totals.values() for n in group]),
        "feedback_p95_ms": percentile([a["feedback_ms"] for a in clicks]),
        "content_p95_ms": percentile([a["critical_render_ms"] for a in clicks]),
        "max_json_bytes": max(all_bytes),
        "budgets_ok": (
            max(p95_by_range.values()) <= 400
            and percentile([a["feedback_ms"] for a in clicks]) <= 100
            and max(all_bytes) <= 131072
        ),
    }
    assert summary["budgets_ok"], summary
    return summary


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--edge", type=Path, required=True)
    p.add_argument("--revision", required=True)
    p.add_argument("--clock", default="2026-12-04T12:00:00Z")
    p.add_argument("--oracle", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()

    script = REPO / "scripts" / "benchmark-dashboard-range.mjs"
    runs = []
    out = {
        "product": args.revision,
        "fixture_sha256": digest(args.fixture),
        "cli_sha256": digest(args.cli),
        "clock": args.clock,
        "viewport": [1440, 900],
        "rounds": runs,
    }
    with TemporaryDirectory(prefix="llmusage-web-ranges-") as directory:
        work = Path(directory)
        with service(args.cli, args.fixture, work) as (origin, env):
            for i in range(5):
                path = work / f"round-{i + 1}.json"
                cmd = [
                    shutil.which("node"),
                    str(script),
                    "--url",
                    origin,
                    "--as-of",
                    args.clock,
                    "--chrome",
                    str(args.edge),
                    "--output",
                    str(path),
                    "--iterations",
                    "5",
                ]
                job = subprocess.run(
                    cmd,
                    check=False,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf8",
                    env={**os.environ, "TEMP": env["TEMP"], "TMP": env["TMP"]},
                )
                if job.returncode:
                    raise RuntimeError(job.stderr)
                run = json.loads(path.read_text("utf8"))
                run.pop("url", None)
                run["browser"].pop("chrome", None)
                runs.append(run)
                print(f"Collected round {i + 1}/5", flush=True)
    out["summary"] = verify(out, args.oracle)
    save(args.output, out)
    print(json.dumps(out["summary"], indent=2), flush=True)


if __name__ == "__main__":
    main()
