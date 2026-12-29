"""Status reads on disposable #98 copies. Timed runs never install a SQL tracer."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
from statistics import median

from fixtures import DB, PROFILES, digest, require, save, verify, workload
import measure
from link import script_digest
from scenarios import fingerprint


def reference(path, models):
    group = "model" if models else "source, model"
    origin = "''" if models else "source"
    priced = "pricing_status IN ('static','snapshot','source_reported')"
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        events = {row[:2]: list(row) for row in db.execute(f"""
            SELECT {origin},model,SUM(total_tokens),COUNT(*),
                   COUNT(*) FILTER (WHERE {priced}),
                   SUM(cost_with_cache_usd) FILTER (WHERE {priced})
            FROM usage_event GROUP BY {group}""")}
        # Reproduce the old status branches, including homogeneous model
        # buckets whose static price can differ from the original event.
        rows = []
        for src, model, tokens, count, low, high, usd in db.execute(f"""
                SELECT {origin},model,SUM(total_tokens),SUM(event_count),MIN(pricing_status),
                       MAX(pricing_status),SUM(cost_with_cache_usd)
                FROM usage_bucket_30m GROUP BY {group} ORDER BY 3 DESC,1,2"""):
            row = events.pop((src, model))
            require(row[2:4] == [tokens, count], "Bucket totals")
            if models and low == high and low != "mixed":
                row[4:] = [0, None] if low == "unpriced" else [count, usd]
            rows.append(row)
        require(not events, "Missing groups")
        return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("base", "candidate", "fixtures", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    args = parser.parse_args()
    manifest = verify(args.fixtures)
    args.out.mkdir(exist_ok=False)
    builds = {}
    for name, exe in (("base", args.base), ("candidate", args.candidate)):
        info = json.loads(exe.with_suffix(".json").read_bytes())
        require(info["profile"] == "release" and info["sha256"] == digest(exe), "Wrong binary")
        here = Path(__file__).resolve().parent
        source = here / "status_probe" if name == "candidate" else here
        require(info["sources"] == {p.name: script_digest(p) for p in source.glob("*.rs")},
                "Stale probe")
        builds[name] = info
    require(builds["base"]["revision"] == manifest["revision"], "Wrong baseline")
    save(args.out / "builds.json", builds)
    result = {}
    for profile in PROFILES:
        local = {}
        for side in builds:
            folder = args.out / profile / side
            env = workload.stage(args.fixtures, folder, profile)
            root = Path(env["LLMUSAGE_HOME"])
            (root / ".spec-97").write_text(profile, encoding="ascii")
            local[side] = folder, env, root

        def run(side, plan=False, all_rows=False, reverse_pairs=False):
            folder, env, _ = local[side]
            if all_rows:
                measure.READS = ["new.costs.all", "new.models.all"]
            elif side == "base":
                measure.READS = ["rust.costs"]
            else:
                measure.READS = ["new.costs"]
                if profile != "wide":
                    measure.READS.extend(["old.models", "new.models"])
                if profile == "wide":
                    pair = ("new", "old") if reverse_pairs else ("old", "new")
                    for group in ("costs", "models", "health"):
                        for count in ("one", "six" if group != "health" else "all"):
                            measure.READS.extend(f"{prefix}.{group}.{count}" for prefix in pair)
            return {item["scenario"]: item for item in
                    measure.probe(getattr(args, side), folder, env, plan)}

        root = local["candidate"][2]
        full = run("candidate", all_rows=True)
        for key, row in full.items():
            expected = reference(root / DB, "models" in key)
            if row["output"] != expected:
                save(args.out / profile / "mismatch.json", dict(key=key, actual=row["output"], expected=expected))
                raise ValueError(f"{profile}: all rows {key}")
            row["count"] = len(expected)
            row["sha256"] = fingerprint(expected)
        save(args.out / profile / "all.json", full)
        if profile == "wide":
            require(all(r[3:] == [16, 8, .75] for r in full["new.models.all"]["output"]),
                    "Wrong mixed coverage")
        plans = {**run("base", True), **run("candidate", True)}
        save(args.out / profile / "plans.json", plans)
        for key, item in plans.items():
            if key == "rust.costs":
                measure.check_output(key, item["output"], manifest["expected"][profile])
            elif key.startswith("new."):
                old = "rust.costs" if key == "new.costs" else key.replace("new.", "old.")
                require(item["output"] == plans[old]["output"], "Per-row mismatch: " + key)
                require(item["connections"] == 1, "Connection fan-out: " + key)
                if "health" not in key:
                    require(len(item["sql"]) == 1, "Unexpected SQL: " + key)
            if key.endswith(".one") and "health" not in key:
                require(len(item["output"]) == 1, key)
            if key.endswith(".six"):
                require(len(item["output"]) == 6, key)
        if profile == "wide":
            require(plans["old.health.one"]["connections"] == 2 and
                    plans["old.health.all"]["connections"] > 2, "Legacy connections not traced")
            for group in ("costs", "models"):
                one = len(plans[f"old.{group}.one"]["sql"])
                six = len(plans[f"old.{group}.six"]["sql"])
                require(1 < one < six, "Legacy summaries not traced")
        samples = {key: [] for key in plans}
        for i in range(21):
            order = ("base", "candidate") if i % 2 else ("candidate", "base")
            for side in order:
                for key, row in run(side, reverse_pairs=i % 2 == 0).items():
                    ok = row["output"] == plans[key]["output"]
                    measure.append(args.out / "samples.jsonl", dict(
                        profile=profile, round=i, side=side, scenario=key,
                        output=fingerprint(row["output"]), ms=row["query_ms"], correct=ok))
                    require(ok, f"{profile} {key} #{i}")
                    if i:
                        samples[key].append(row["query_ms"])
        result[profile] = {}
        for key, times in samples.items():
            require(len(times) == 20, "Missing timing round")
            item = plans[key]
            result[profile][key] = dict(sql=len(item["sql"]), connections=item.get("connections", 1),
                p95=sorted(times)[18], median=median(times), rows=len(item["output"]))
        report = result[profile]
        print(profile, report, flush=True)
        save(args.out / profile / "result.json", report)
    save(args.out / "results.json", result)
    for profile, report in result.items():
        old = report["rust.costs"]["p95"]
        require(report["new.costs"]["p95"] <= old + max(5, old * .05), f"{profile} p95")


if __name__ == "__main__":
    main()
