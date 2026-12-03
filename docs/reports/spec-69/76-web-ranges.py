"""Collect five Web range rounds or check an existing receipt against the independent fixture."""

import argparse
import hashlib
import json
import math
import os
import shutil
import socket
import subprocess
import sys
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
BASE = HERE / "baseline-receipt"
CLOCK = "2026-12-03T12:00:00Z"


def digest(file):
    with Path(file).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, value):
    Path(path).write_text(
        json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf8"
    )


@contextmanager
def service(exe, fixture, work):
    os.environ.update(
        LLMUSAGE_BENCH_OUTPUT=str(work), LLMUSAGE_BENCH_FIXTURE=str(fixture)
    )
    sys.path.insert(0, str(BASE / "drivers"))
    from common import FLAGS, backup, isolate, stop, wait_url

    env = isolate("web")
    backup(fixture, Path(env["LLMUSAGE_HOME"]) / "llmusage.db")
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    with (work / "serve.log").open("w", encoding="utf8") as log:
        process = subprocess.Popen(
            [exe, "serve", "--no-open", "--port", str(port)],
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


def collect(args):
    script = HERE.parents[2] / "scripts" / "benchmark-dashboard-range.mjs"
    runs = []
    out = {
        "product": args.revision,
        "fixture_sha256": digest(args.fixture),
        "cli_sha256": digest(args.cli),
        "clock": CLOCK,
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
                    script,
                    "--url",
                    origin,
                    "--as-of",
                    CLOCK,
                    "--chrome",
                    args.edge,
                    "--output",
                    path,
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
                run.pop("url")
                run["browser"].pop("chrome")
                runs.append(run)
                save(args.output, out)
                print(f"Collected round {i + 1}", flush=True)
    return out


def percentile(values):
    return sorted(values)[math.ceil(0.95 * len(values)) - 1]


def verify(out):
    oracle = json.loads((BASE / "fixture.json").read_text("utf8"))["oracle"]
    expected = {key: item["result"]["total_tokens"] for key, item in oracle.items()}
    assert out["clock"] == CLOCK and len(out["rounds"]) == 5
    totals = {key: [] for key in expected}
    clicks, all_bytes = [], []
    for run in out["rounds"]:
        assert set(expected) == set(run["http"])
        for key, stats in run["http"].items():
            assert len(stats["samples"]) == 5
            for sample in stats["samples"]:
                assert sample["total_tokens"] == expected[key]
                totals[key].append(sample["duration_ms"])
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
    p95 = {k: percentile(v) for k, v in totals.items()}
    summary = {
        "http_samples": len(all_bytes),
        "click_samples": len(clicks),
        "p95_by_range_ms": p95,
        "http_p95_ms": percentile([n for group in totals.values() for n in group]),
        "feedback_p95_ms": percentile([a["feedback_ms"] for a in clicks]),
        "content_p95_ms": percentile([a["critical_render_ms"] for a in clicks]),
        "max_json_bytes": max(all_bytes),
    }
    print(json.dumps(summary, indent=2))
    assert (
        max(p95.values()) <= 400
        and summary["feedback_p95_ms"] <= 100
        and max(all_bytes) <= 131072
    )
    return summary


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["collect", "verify"])
    p.add_argument("--cli", type=Path)
    p.add_argument("--fixture", type=Path)
    p.add_argument("--edge", type=Path)
    p.add_argument("--revision", help="Source commit of the supplied binary")
    p.add_argument("--output", type=Path, default=HERE / "76-web-ranges.json")
    a = p.parse_args()
    if a.action == "collect" and not all([a.cli, a.fixture, a.edge, a.revision]):
        p.error("collect requires --cli, --fixture, --edge and --revision")
    data = (
        collect(a) if a.action == "collect" else json.loads(a.output.read_text("utf8"))
    )
    verify(data)
