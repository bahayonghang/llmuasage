"""Fail-closed paired comparison of the predeclared #97 matrix."""
from collections import defaultdict
from math import isfinite
from pathlib import Path
from statistics import median

from fixtures import require
from scenarios import BUDGET
from window_evidence import Evidence


def p95(values):
    return sorted(values)[(95 * len(values) - 1) // 100]


def private_bytes(samples):
    require([point.get("second") for point in samples] == list(range(5, 11)), "unstable sampling window")
    for point in samples:
        tree = point.get("private")
        require(tree and all(type(n) is int and n > 0 for n in tree.values()), "missing process tree")
    return median(sum(point["private"].values()) for point in samples)


def enforce(key, pair, hotspot):
    base, candidate = pair.get("base"), pair["candidate"]
    for metric, measured in candidate.items():
        label = f"{key} {metric}={measured}"
        if metric == "feedback_ms":
            require(measured <= BUDGET["feedback_ms"], label)
        if metric == "extra_presents":
            require(measured <= BUDGET["max_extra_presents"], label)
        if not base:
            continue
        before = base[metric]
        if metric == "private_bytes":
            require(measured <= before * BUDGET["private_ratio"], label)
        elif metric == "query_ms" and key == hotspot:
            require(measured <= before * BUDGET["hotspot_ratio"], label)
        elif metric.endswith("_ms"):
            require(measured <= max(before * BUDGET["other_ratio"],
                                    before + BUDGET["other_floor_ms"]), label)


def validate(row, name, case, evidence):
    require(row.get("ok") is True and not row.get("error"), name + " failed attempt")
    require(row.get("oracle") == case["oracle"], name + " wrong output")
    metrics = row.get("metrics", {})
    require(set(metrics) == set(case["metrics"]), name + " missing or unexpected metrics")
    for k, value in metrics.items():
        require(type(value) in (float, int) and isfinite(value) and value >= 0, name + " invalid " + k)
    require(row.get("clock") == "QPC" and row.get("device"), name + " timing context")
    if name.startswith("rust."):
        require(metrics["query_ms"] > 0, name + " empty read")
        return
    require(row.get("foreground") is True and row.get("unobscured") is True, name + " not visible")
    require(type(row.get("lost")) is int and row["lost"] == 0, name + " dropped events")
    if name == "idle":
        require(row.get("quiet") is True and row.get("recorder_control") is True, "idle disturbed")
        require(metrics["idle_s"] == BUDGET["idle_seconds"], "idle interval")
        require(type(metrics["extra_presents"]) is int, "idle count")
        if row["side"] == "candidate":
            require(metrics["extra_presents"] <= BUDGET["max_extra_presents"], "idle redraw")
        points = row.get("stable", [])
        private_bytes(points)
        require(metrics["peak_bytes"] >= max(sum(p["private"].values()) for p in points), "peak bytes")
    else:
        require(row.get("present_source") in ("etw_displayed", "presentmon_displayed"),
                name + " missing displayed frames")
    evidence.check(row, case)


def compare(rows, contract, hotspot, *, paired=True, evidence_root=None, baseline_exe=None):
    evidence = Evidence(evidence_root, baseline_exe)
    result = {}
    groups = defaultdict(list)
    for row in rows:
        key = (row.get("profile"), row.get("scenario"))
        require(key in contract, f"unexpected or incomplete attempt {key}")
        validate(row, key[1], contract[key], evidence)
        groups[key].append(row)
    evidence.check_launch_pairs(contract)
    require(len({row["device"] for row in rows}) == 1, "missing samples or device mismatch")
    for key, case in contract.items():
        profile, name = key
        if case["candidate_only"] and not paired:
            require(not groups[key], name + " has no baseline")
            continue
        sides = ("base", "candidate") if paired else ("base",)
        if case["candidate_only"]:
            sides = ("candidate",)
        count, extra = divmod(len(groups[key]), len(sides))
        require(not extra and count >= BUDGET["min_valid"], f"{key} insufficient samples")
        expected = [(n, side) for n in range(1, count + 1)
                    for side in (sides if n % 2 else reversed(sides))]
        require([(r.get("round"), r.get("side")) for r in groups[key]] == expected,
                f"{key} duplicate, missing or unmatched rounds")
        pair = {}
        for side in sides:
            items = [r for r in groups[key] if r["side"] == side]
            values = {k: p95([item["metrics"][k] for item in items]) for k in case["metrics"]}
            values["n"] = count
            if name == "idle":
                values["private_bytes"] = median(private_bytes(item["stable"]) for item in items)
                values["peak_bytes"] = max(item["metrics"]["peak_bytes"] for item in items)
                values["extra_presents"] = max(item["metrics"]["extra_presents"] for item in items)
            pair[side] = values
        if paired:
            enforce(key, pair, hotspot)
        result.setdefault(profile, {})[name] = pair
    return result


def slowest(matrix):
    from scenarios import ELIGIBLE
    stress = matrix["stress"]
    return "stress", max(ELIGIBLE, key=lambda name: stress[name]["base"]["query_ms"])


def read_rows(path):
    import json
    return [json.loads(line) for line in path.read_bytes().splitlines()]


def rust_contract(oracles):
    from fixtures import PROFILES
    from scenarios import READS
    return {(profile, name): {"metrics": ["query_ms"], "oracle": oracles[profile][name],
                              "candidate_only": False}
            for profile in PROFILES for name in READS}


def main():
    import argparse
    import json

    from fixtures import REVISION, save
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frozen", type=Path, help="checked-in #98 baseline manifest")
    parser.add_argument("output", type=Path)
    parser.add_argument("--rust", type=Path, help="AB/BA samples.jsonl")
    parser.add_argument("--windows", type=Path, help="AB/BA scenarios.jsonl")
    parser.add_argument("--scope", choices=["all", "rust", "windows"], default="all")
    parser.add_argument("--baseline-only", action="store_true", help="validate a baseline without accepting a candidate")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh results path")
    frozen = json.loads(args.frozen.read_bytes())
    require(frozen["revision"] == REVISION and frozen["budget"] == BUDGET, "protocol mismatch")
    hotspot = tuple(frozen["hotspot"])
    require(hotspot == slowest(frozen["reads"]), "hotspot changed")
    paired = not args.baseline_only
    summary = {"scope": args.scope, "paired": paired, "hotspot": hotspot}
    if args.scope in ("all", "rust"):
        require(args.rust, "--rust samples required")
        rust = read_rows(args.rust)
        summary["rust"] = compare(rust, rust_contract(frozen["oracles"]), hotspot,
                                  paired=paired)
    if args.scope in ("all", "windows"):
        require(args.windows, "--windows samples required")
        cases = {(p, name): case for p, group in frozen["window"].items() for name, case in group.items()}
        windows = read_rows(args.windows)
        summary["windows"] = compare(windows, cases, hotspot, paired=paired,
                                     evidence_root=args.windows.parent,
                                     baseline_exe=frozen["release"]["desktop"])
        if args.scope == "all":
            require(rust[0]["device"] == windows[0]["device"], "Rust/window device mismatch")
    save(args.output, summary)
    print(f"verified {args.scope}, paired={paired}")


if __name__ == "__main__":
    main()
