"""Seal the initial #98 reference after completing the isolated baseline, before optimization."""
import argparse
import json
import os
from pathlib import Path
import platform
import subprocess

from compare import compare, read_rows, rust_contract, slowest
from fixtures import CLOCK, DB, HERE, PROFILES, REVISION, digest, require, save, verify
from link import script_digest
from measure import build_info, check_output
from scenarios import BUDGET, ELIGIBLE, READS, STOPS, WINDOW, fingerprint


def load(path):
    return json.loads(path.read_bytes())


def read_reference(directory, manifest):
    oracles = {}
    sql = {}
    for profile in PROFILES:
        detail = load(directory / profile / "base" / "plans.json")
        expected = manifest["expected"][profile]
        oracles[profile], sql[profile] = {}, {}
        require([item["scenario"] for item in detail] == list(READS), "plan inventory")
        for entry in detail:
            name = entry["scenario"]
            output = entry["output"]
            check_output(name, output, expected)
            oracles[profile][name] = fingerprint(output)
            statements = entry["sql"]
            sql[profile][name] = {
                "statements": len(statements),
                "fullscan_steps": sum(stmt["fullscan_steps"] for stmt in statements),
                "sorts": sum(stmt["sorts"] for stmt in statements),
                "vm_steps": sum(stmt["vm_steps"] for stmt in statements),
                "calls": {"model_breakdown": 1} if name == "rust.options" else
                         {"cost_breakdown": 1, "statistics_summary": len(output)}
                         if name == "rust.costs" else {},
            }
    samples = read_rows(directory / "samples.jsonl")
    reads = compare(samples, rust_contract(oracles), None, paired=False)
    profile, name = slowest(reads)
    trace = next(m for m in load(directory / profile / "base" / "plans.json") if m["scenario"] == name)
    return {
        "hotspot": [profile, name], "eligible": list(ELIGIBLE),
        "selection": "Highest baseline nearest-rank p95 among eligible direct reads on stress",
        "hotspot_plan": [{"sql_sha256": fingerprint(stmt["sql"]), "plan": stmt["plan"]}
                         for stmt in trace["sql"]],
        "reads": reads, "oracles": oracles, "sql": sql,
    }


def scripts():
    root = HERE.parents[1]
    files = [p for p in HERE.iterdir() if p.suffix in (".py", ".rs") and "frames" not in p.name]
    files += [root / p for p in ("scripts/spec-77/workload.py", "tests/fixtures/spec-63-ranges.py",
                                 "tests/fixtures/spec-69-accounting.py", "scripts/spec-77/first_window.py",
                                 "scripts/spec-77/scope_window.py",
                                 "docs/reports/spec-69/baseline-receipt/drivers/knownfolders.py")]
    return {p.relative_to(root).as_posix(): script_digest(p) for p in sorted(files)}


def frame_receipts(directory, destination):
    # UIA observations are indexed separately and never converted to frame times.
    require(not destination.exists(), "cannot overwrite window evidence")
    files = sorted(directory.glob("*/receipt.json")) + sorted(directory.glob("idle-*.json"))
    records = {}
    for file in files:
        value = load(file)
        row = {"sha256": digest(file)}
        for key in ("lane", "profile", "scenario", "semantic_path_complete", "eligible",
                    "maximum_idle_ms", "seconds", "error", "driver_sha256", "exe_sha256"):
            if key in value:
                row[key] = value[key]
        if "actions" in value:
            row["observed_actions"] = [step["id"] for step in value["actions"] if step.get("observed")]
        if "idle" in value:
            idle = value["idle"]
            row["idle"] = {k: idle[k] for k in ("idle_s", "extra_presents", "recorder_control",
                "present_source", "peak_bytes", "cpu_ms") if k in idle}
            if len(idle["stable"]) == 6:
                from compare import private_bytes
                row["idle"]["private_bytes"] = private_bytes(idle["stable"])
        records[file.relative_to(directory.parent).as_posix()] = row
    sources = [HERE / "frames.py", HERE / "test_frames.py", *(HERE / "frames_dxgi").glob("*")]
    save(destination, {"revision": REVISION, "receipts": records, "scripts_sha256_lf": {
        p.relative_to(HERE).as_posix(): script_digest(p) for p in sources
        if p.suffix in (".py", ".hpp", ".cpp", ".cmd")}})


def freeze(checkout, evidence, destination):
    require(not destination.exists(), "cannot overwrite a frozen baseline")
    require(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
            == REVISION, "wrong baseline")
    root = evidence / "98"
    directory = root / "base"
    builds = load(directory / "builds.json")
    require(list(builds["runs"]) == ["base"] and builds["runs"]["base"]["revision"] == REVISION,
            "baseline data only")
    require(build_info(root / "probe.exe") == builds["runs"]["base"], "probe identity changed")
    manifest = verify(root / "fixtures")
    require(digest(root / "fixtures/manifest.json") == builds["manifest"], "fixture seal changed")
    raw = [root / "fixtures/manifest.json", root / "sync/counts.json", directory / "samples.jsonl",
           directory / "builds.json", root / "smoke/samples.jsonl"]
    raw += [directory / p / "base/plans.json" for p in PROFILES]
    data = read_reference(directory, manifest)
    data.update(
        revision=REVISION, clock=CLOCK, timezone="UTC", range="all", budget=BUDGET,
        device={"windows": platform.win32_ver()[1], "arch": platform.machine(),
                "logical_cpu": os.cpu_count(), "processor": platform.processor(), "id": builds["device"]},
        release={
            "root": builds["runs"]["base"], "desktop_rust": "1.100.1",
            "desktop_lock": digest(checkout / "desktop/native/Cargo.lock"),
            "desktop": digest(evidence / "baseline/llmusage-native.exe"),
            "cli": digest(evidence / "target-cli/release/llmusage.exe"),
            "example": manifest["example_sha256"],
            "sqlite_fixture": manifest["sqlite"], "python": platform.python_version(),
        },
        scripts_sha256_lf=scripts(),
        inputs={p: {"sha256": manifest["sha256"][p + "/" + DB],
                    "totals": manifest["expected"][p]["all"],
                    "channels": manifest["expected"][p]["channels"],
                    "sync_input": "kimi_code" if p == "edge" else "claude"}
                for p in PROFILES},
        entries=READS,
        read_protocol={"unit": "ms", "clock": "Rust Instant / QPC", "begin": "before public read",
                       "end": "materialized return before JSON and hashing",
                       "warmup": "one traced plan pass and one untimed pass, fresh process per round",
                       "caches": "OS warm, new Dashboard per scenario, no application result reuse",
                       "pairing": "AB on odd rounds, BA on even rounds; same machine and fixture"},
        window=manifest["window"], client_dip=WINDOW, stop_events=STOPS,
        raw_sha256={path.relative_to(evidence).as_posix(): digest(path) for path in raw},
    )
    save(destination, data)
    print(data["hotspot"], data["reads"]["stress"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("new_report", type=Path)
    parser.add_argument("--windows-only", action="store_true")
    args = parser.parse_args()
    if args.windows_only:
        frame_receipts(args.evidence.resolve() / "frames", args.new_report)
    else:
        freeze(args.baseline.resolve(), args.evidence.resolve(), args.new_report)
