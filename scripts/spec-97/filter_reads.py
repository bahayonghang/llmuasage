"""#105 paired projection measurement, keeping the frozen #98 reader intact."""
import argparse
import json
from pathlib import Path
import shutil
from statistics import median
import subprocess

from fixtures import CLOCK, HERE, PROFILES, digest, require, save, verify, workload
import link
from measure import append, build_info, check_output
from scenarios import BUDGET, SAMPLES, fingerprint


def link_candidate(folder, cargo, revision):
    # Only replace the three full breakdown calls inside the sealed options arm.
    source = (HERE / "probe.rs").read_text(encoding="utf8")
    start = source.index("            let models: Vec<_> = db.model_breakdown(&f)?")
    end = source.index("            (sources, models, hosts, projects)", start)
    source = source[:start] + """            let models = db.model_options(&f)?;
            let hosts = db.host_options(&f)?;
            let projects = db.project_options(&f)?;
""" + source[end:]
    folder.mkdir()
    (folder / "probe.rs").write_text(source, encoding="utf8")
    shutil.copyfile(HERE / "trace.rs", folder / "trace.rs")
    previous = link.HERE
    try:
        link.HERE = folder
        link.link(HERE.parents[1], cargo, folder / "probe.exe", revision)
    finally:
        link.HERE = previous
    return folder / "probe.exe"


def probe(exe, folder, env, plan=False):
    result = subprocess.run([exe, "plan" if plan else "time", CLOCK, "rust.options"],
                            cwd=folder, env=env, capture_output=True, timeout=120, check=True)
    item = json.loads(result.stdout)
    require(item["scenario"] == "rust.options", "unexpected response")
    return item


def measure_profile(profile, args, builds, oracle):
    runtimes, times = {}, {side: [] for side in builds}
    summary = {}
    for side, exe in builds.items():
        folder = args.out / profile / side
        env = workload.stage(args.fixtures, folder, profile)
        runtimes[side] = exe, folder, env
        (Path(env["LLMUSAGE_HOME"]) / ".spec-97").write_text(profile, encoding="ascii")
        plan = probe(exe, folder, env, plan=True)
        save(folder / "plan.json", plan)
        check_output("rust.options", plan["output"], oracle)
        if side == "base":
            expected = fingerprint(plan["output"])
        require(fingerprint(plan["output"]) == expected, "plan output mismatch")
        require(len(plan["sql"]) == (5 if side == "base" else 4), "statement count")
        warm = probe(exe, folder, env)
        require(fingerprint(warm["output"]) == expected, "warmup output mismatch")
        summary[side] = dict(sql=len(plan["sql"]), result=expected,
                             counts=list(map(len, plan["output"])))
    for n in range(1, SAMPLES + 1):
        for side in (list(builds) if n % 2 else list(reversed(builds))):
            row = dict(profile=profile, side=side, round=n, ok=False)
            try:
                item = probe(*runtimes[side])
                row.update(ms=item["query_ms"], sha256=fingerprint(item["output"]))
                require(row["sha256"] == expected, "rank, key or label mismatch")
                times[side].append(row["ms"])
                row["ok"] = True
            finally:
                append(args.out / "samples.jsonl", row)
    for side in builds:
        summary[side].update(p50=median(times[side]), p95=sorted(times[side])[(95*SAMPLES-1)//100])
    limit = summary["base"]["p95"]
    summary["within_budget"] = summary["candidate"]["p95"] <= max(limit + BUDGET["other_floor_ms"],
                                                            BUDGET["other_ratio"] * limit)
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for attr in ("fixtures", "base", "cargo", "out"):
        parser.add_argument("--" + attr, type=lambda v: Path(v).resolve(), required=True)
    parser.add_argument("--revision", required=True)
    args = parser.parse_args()
    manifest = verify(args.fixtures)
    base = build_info(args.base)
    require(base["revision"] == manifest["revision"], "wrong baseline")
    args.out.mkdir()
    exe = link_candidate(args.out / "probe", args.cargo, args.revision)
    candidate = json.loads(exe.with_suffix(".json").read_bytes())
    require(candidate["sha256"] == digest(exe), "candidate binary changed")
    save(args.out / "builds.json", dict(base=base, candidate=candidate))
    builds = {"base": args.base, "candidate": exe}
    results = {}
    for profile in PROFILES:
        results[profile] = measure_profile(profile, args, builds, manifest["expected"][profile])
        print(profile, results[profile], flush=True)
    save(args.out / "results.json", results)
    require(all(r["within_budget"] for r in results.values()), "p95 regression")


if __name__ == "__main__":
    main()
