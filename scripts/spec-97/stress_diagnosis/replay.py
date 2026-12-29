"""Private #98 diagnostics only. Each window attempt retains frames.py's exit code."""

import argparse
import json
import shutil
import sqlite3
import subprocess
import sys
import time
from contextlib import closing
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import fixtures
import link

SEAL = json.loads((HERE.parents[2] / "docs/reports/spec-97/98.json").read_bytes())
require = fixtures.require


def check_inputs(root):
    manifest = root / "manifest.json"
    require(
        fixtures.digest(manifest) == SEAL["raw_sha256"]["98/fixtures/manifest.json"],
        "expected archived #98 manifest",
    )
    return json.loads(manifest.read_bytes())


def prepare(evidence, dest, checkout):
    """Recover the exact archived inputs without moving user files or copying SQLite sidecars."""
    src = evidence / "98/fixtures"
    manifest = check_inputs(src)
    dest.mkdir(parents=True)
    copies = dest / "fixtures"
    copies.mkdir()
    for key in [*manifest["sha256"], "manifest.json"]:
        target = copies / key
        target.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(src / key, target)
    fixtures.verify(copies)

    # link.py takes its standalone reader source and manifest inputs from HERE.
    link.HERE = HERE
    link.link(
        checkout, evidence / "baseline-cli.jsonl", dest / "probe.exe", fixtures.REVISION
    )
    check_reader(dest)


def check_reader(dest):
    build = json.loads((dest / "probe.json").read_bytes())
    for key in ("inputs", "lock", "profile", "revision", "rustc"):
        require(build[key] == SEAL["release"]["root"][key], "different Release " + key)
    require(
        build["sha256"] == fixtures.digest(dest / "probe.exe"), "wrong reader binary"
    )
    require(
        build["sources"]["probe.rs"] == link.script_digest(HERE / "probe.rs"),
        "wrong reader source",
    )


def reads(dest, out, env, count):
    """Keep one real revision observer. Capture wall-clock bounds separately from Instant reads."""
    check_reader(dest)
    home = Path(env["LLMUSAGE_HOME"])
    (home / ".stress-diagnosis").touch(exist_ok=False)
    with (
        (out / "reads.jsonl").open("x") as f,
        subprocess.Popen(
            [dest / "probe.exe"],
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as child,
    ):
        for _ in range(count):
            start = time.perf_counter_ns()
            child.stdin.write("read\n")
            child.stdin.flush()
            row = json.loads(child.stdout.readline())
            row.update(start=start, finish=time.perf_counter_ns())
            f.write(json.dumps(row) + "\n")
    require(child.returncode == 0, "read probe failed")


def state(db):
    # PRAGMA data_version can only be compared on the same connection.
    start = time.perf_counter_ns()
    db.execute("BEGIN")
    revision, pricing, files = db.execute("""
        SELECT revision, EXISTS(SELECT 1 FROM meta WHERE key='pricing_recompute_in_progress'),
            (SELECT count(*) FROM source_file) FROM usage_revision WHERE id=1
        """).fetchone()
    version = db.execute("PRAGMA data_version").fetchone()[0]
    db.rollback()
    return start, time.perf_counter_ns(), revision, version, pricing, files


def observe(job, out, dest, mode, env):
    ready = "sync.initial" if mode == "observe" else "sync.start"
    while not (out / (ready + ".uia.json")).is_file():
        require(job.poll() is None, "replay failed before " + ready)
        time.sleep(0.01)
    home = out / "sandbox/user/.llmusage"
    with closing(
        sqlite3.connect((home / fixtures.DB).as_uri() + "?mode=ro", uri=True)
    ) as db:
        if mode == "observe":
            with (out / "poll.jsonl").open("x") as f:
                while job.poll() is None:
                    f.write(json.dumps(state(db)) + "\n")
                    time.sleep(0.01)
            return
        if mode == "importing":
            while (
                db.execute(
                    "SELECT count(*) FROM source_cursor WHERE source='claude'"
                ).fetchone()[0]
                < 4
            ):
                require(job.poll() is None, "no committed shard")
                time.sleep(0.01)
        env["LLMUSAGE_HOME"] = str(home)
        reads(dest, out, env, 13 if mode == "active" else 16)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("dest", type=Path)
    parser.add_argument(
        "mode", choices=("prepare", "static", "observe", "active", "importing")
    )
    parser.add_argument("--checkout", type=Path)
    args = parser.parse_args()
    evidence, dest = args.evidence.resolve(), args.dest.resolve()
    if args.mode == "prepare":
        if not args.checkout:
            parser.error("prepare requires --checkout pointing to clean 22f0ef8")
        prepare(evidence, dest, args.checkout.resolve())
        return 0
    check_inputs(dest / "fixtures")
    fixtures.verify(dest / "fixtures")
    out = dest / args.mode
    require(not out.exists(), "choose a new output directory")
    if args.mode == "static":
        reads(dest, out, fixtures.workload.stage(dest / "fixtures", out, "stress"), 6)
        return 0
    exe = evidence / "baseline/llmusage-native.exe"
    require(fixtures.digest(exe) == SEAL["release"]["desktop"], "different baseline")
    env = None
    if args.mode != "observe":
        env = fixtures.workload.isolate(dest / (args.mode + "-reader-home"))
        fixtures.workload.check_folders(env)
    with subprocess.Popen(
        [
            sys.executable,
            "-B",
            HERE.parent / "frames.py",
            "--exe",
            exe,
            "--fixtures",
            dest / "fixtures",
            "--profile",
            "stress",
            "--scenario",
            "sync",
            "--out",
            out,
        ]
    ) as job:
        observe(job, out, dest, args.mode, env)
    return job.returncode


if __name__ == "__main__":
    sys.exit(main())
