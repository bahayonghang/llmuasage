"""Run #98 isolated reads, or replay a frozen baseline/candidate alternating pair."""
import argparse
import json
from pathlib import Path
import platform
import subprocess
import time

from fixtures import CLOCK, HERE, PROFILES, REVISION, digest, require, save, verify, workload
from link import script_digest
from scenarios import READS, SAMPLES, fingerprint


def check_output(name, value, oracle):
    """Compare with independent event facts before sealing the entire result."""
    totals, facts = oracle["all"], oracle["facts"]
    if name == "rust.summary":
        expected = {"event_count": totals["events"], "total_tokens": totals["tokens"],
                    "session_count": totals["sessions"], "priced_records": totals["priced"],
                    "cost_usd": totals["cost"], **oracle["channels"]}
        require(all(value[k] == v for k, v in expected.items()), "summary")
    elif name == "rust.trend":
        for axis in ("periods", "models", "sources"):
            for source, key in (("total_tokens", "tokens"), ("event_count", "events"),
                                ("priced_records", "priced")):
                require(sum(item[source] for item in value[axis]) == totals[key], axis + " " + key)
            require(sum(item["cost_usd"] or 0 for item in value[axis]) == (totals["cost"] or 0),
                    axis + " costs")
    elif name == "rust.models":
        require(len(value["rows"]) == facts["models"] and
                sum(r["total_tokens"] for r in value["rows"]) == totals["tokens"], "models")
    elif name == "rust.options":
        sources, models, _, projects = value
        require((len(sources), len(models), len(projects)) ==
                (facts["sources"], facts["models"], facts["projects"]), "option cardinality")
        require(sum(facts["needle"] in s for s in models) == 1, "unique model")
    elif name == "rust.duration":
        require([[r["session_id"], r["active_minutes"], r["total_tokens"]] for r in value]
                == facts["duration"], "ranking")
    elif name == "rust.explorer":
        require(value["pricing"]["total"] == [totals["events"], totals["priced"]] and
                value["payload"]["totals"]["value"] == (totals["cost"] or 0), "cost coverage")
    elif name == "rust.costs":
        require(value == facts["costs"], "source/model costs")
    elif name == "rust.records":
        require([[r["event_key"] for r in page["records"]] for page in value]
                == facts["pages"], "page order")
    elif name == "rust.activity":
        require(not value["support"]["supported"] and not value["breakdown"], "empty activity")
    else:
        raise ValueError("undeclared measurement")


def probe(exe, directory, env, plan):
    result = subprocess.run([exe, "plan" if plan else "time", CLOCK, *READS], cwd=directory, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)
    if result.returncode:
        (directory / "stderr.txt").write_bytes(result.stderr)
        raise RuntimeError(f"probe failed ({result.returncode})")
    payload = [json.loads(line) for line in result.stdout.splitlines()]
    require([item["scenario"] for item in payload] == list(READS), "missing or reordered result")
    return payload


def build_info(exe):
    info = json.loads(exe.with_suffix(".json").read_bytes())
    require(info["sha256"] == digest(exe) and info["profile"] == "release", "unsealed executable")
    require(info["sources"] == {p.name: script_digest(p) for p in HERE.glob("*.rs")}, "probe changed")
    return info


def append(path, data):
    with path.open("ab") as stream:
        stream.write((json.dumps(data, ensure_ascii=False, allow_nan=False) + "\n").encode())


def replay(root, output, base, candidate=None, rounds=SAMPLES):
    manifest = verify(root)
    builds = {"base": base}
    if candidate:
        builds["candidate"] = candidate
    info = {side: build_info(exe) for side, exe in builds.items()}
    require(info["base"]["revision"] == REVISION, "unlocked baseline")
    output.mkdir(parents=True)
    device = fingerprint([platform.win32_ver(), platform.machine(), platform.processor()])
    save(output / "builds.json", {"device": device, "runs": info, "manifest": digest(root / "manifest.json")})
    rows = []
    for profile in PROFILES:
        print(profile, flush=True)
        runtimes = {}
        expected = manifest["expected"][profile]
        hashes = {}
        for side, exe in builds.items():
            folder = output / profile / side
            env = workload.stage(root, folder, profile)
            runtimes[side] = folder, env
            (Path(env["LLMUSAGE_HOME"]) / ".spec-97").write_text(profile, encoding="ascii")
            plans = probe(exe, folder, env, True)
            save(folder / "plans.json", plans)
            for item in plans:
                name = item["scenario"]
                require(item["sql"] and all(row["plan"] for row in item["sql"]), name + " missing plan")
                check_output(name, item["output"], expected)
                if side == "base":
                    hashes[name] = fingerprint(item["output"])
                require(fingerprint(item["output"]) == hashes[name], name + " output mismatch")
            warm = probe(exe, folder, env, False)
            for item in warm:
                require(fingerprint(item["output"]) == hashes[item["scenario"]], "warmup mismatch")
        for n in range(1, rounds + 1):
            # AB, BA, AB ... in the same session, profile and OS cache regime.
            for side in (list(builds) if n % 2 else list(reversed(builds))):
                folder, env = runtimes[side]
                start = time.perf_counter_ns()
                try:
                    result = probe(builds[side], folder, env, False)
                except (ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
                    append(output / "samples.jsonl", {"profile": profile, "side": side, "round": n,
                           "ok": False, "error": type(error).__name__})
                    raise
                for item in result:
                    name = item["scenario"]
                    actual = fingerprint(item["output"])
                    row = {"profile": profile, "scenario": name, "round": n, "side": side,
                           "device": device, "clock": "QPC", "round_start_ns": start,
                           "oracle": actual, "ok": actual == hashes[name],
                           "metrics": {"query_ms": item["query_ms"]}}
                    append(output / "samples.jsonl", row)
                    rows.append(row)
                    if not row["ok"]:
                        save(folder / f"wrong-{name}-{n}.json", item)
                        raise ValueError(name + " wrong result")
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("new_directory", type=Path)
    parser.add_argument("--candidate", type=Path)
    args = parser.parse_args()
    replay(args.fixtures.resolve(), args.new_directory.resolve(), args.baseline.resolve(),
           args.candidate and args.candidate.resolve())
