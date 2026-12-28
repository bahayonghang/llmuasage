"""Fail-closed paired comparison of the predeclared #97 matrix."""
import json
from collections import defaultdict
from functools import cache
from hashlib import sha256
from math import isfinite
from pathlib import Path
from statistics import median

from fixtures import PROFILES, REVISION, digest, require
from scenarios import BUDGET
from window_evidence import Evidence, read_capture, replay_action

# #98 locked the protocol before optimization and archived the diagnosis separately.
BROWSE = ("stress", "sync.browse")
FINISH = ("stress", "sync.finish")
FROZEN = Path(__file__).resolve().parents[2] / "docs/reports/spec-97/98.json"
FROZEN_SHA256_LF = "f66d4064876e4346d733efb5cf78e4a2c918b5dbc5a7d9ed136cad8ebc0106f7"
DIAGNOSIS = "diagnosis/summary-final.json"
DIAGNOSIS_SHA256 = "5952d9c01e1495faff8f2a6406ae088d625de486b1a8381ca5613cb92cb333f9"


def frozen_protocol(path):
    data = path.read_bytes().replace(b"\r\n", b"\n")
    require(sha256(data).hexdigest() == FROZEN_SHA256_LF, "expected original #98 protocol")
    return json.loads(data)


@cache
def original_protocol():
    return frozen_protocol(FROZEN)


def review_stress_diagnosis(root):
    report = read_capture(root, DIAGNOSIS, DIAGNOSIS_SHA256)
    timeouts = changes = 0
    for folder, item in report.items():
        window = item.get("window", {})
        files = {
            "receipt.json": window.get("receipt"),
            "sync.browse.uia.json": window.get("snapshot"),
            "reads.jsonl": item.get("reads", {}).get("sha256"),
            "poll.jsonl": item.get("cadence", {}).get("sha256"),
            "change.jsonl": item.get("phase_sha256"),
        }
        for name, expected in files.items():
            if expected:
                path = root / folder / name
                require(path.is_file() and digest(path) == expected, f"missing or changed {folder}/{name}")
        if window.get("snapshot"):
            require(window["correct_while_busy"] is False and window["path_complete"] is False,
                    "unexpected successful replay")
            timeouts += 1
        for stage in ("repricing", "importing"):
            changes += item.get("reads", {}).get(stage, {}).get("changed", 0)
    require((timeouts, changes) == (12, 49), "incomplete historical diagnosis")
    return {"status": "failed", "revision": REVISION, "n": 0, "timeouts": timeouts,
            "version_changes": changes, "diagnosis": DIAGNOSIS, "diagnosis_sha256": DIAGNOSIS_SHA256}


def check_stress_sync(root, browse, finish):
    """Corroborate one candidate's displayed result with the active and terminal replay."""
    raw = read_capture(root, browse["evidence"], browse["evidence_sha256"])
    end = read_capture(root, finish["evidence"], finish["evidence_sha256"])
    require(raw["receipt_sha256"] == end["receipt_sha256"], "different stress sync replay")
    folder = Path(browse["evidence"].replace("\\", "/")).parent
    receipt = read_capture(root, (folder / "receipt.json").as_posix(), raw["receipt_sha256"])
    frozen = original_protocol()
    require(receipt.get("exe_sha256") != frozen["release"]["desktop"], "candidate reused old binary")
    actions = receipt.get("actions", [])
    expected = ["sync." + step for step in ("initial", "start", "browse", "finish", "readback", "all")]
    require(receipt.get("scenario") == "sync" and [a.get("id") for a in actions] == expected
            and all(a.get("observed") is True and not a.get("error") for a in actions),
            "incomplete stress sync replay")
    _, busy = replay_action(end, receipt, "sync.start")
    posted, observed = replay_action(raw, receipt, "sync.browse")
    _, terminal = replay_action(end, receipt, "sync.finish")
    content = raw["events_qpc_ns"]["content"]
    require(busy < posted < content <= observed < terminal and content < end["events_qpc_ns"]["content"],
            "stress browse not displayed during active sync")
    require(raw.get("fixture_manifest_sha256") == frozen["raw_sha256"]["98/fixtures/manifest.json"],
            "wrong stress fixture")

    def names(action):
        path = root / folder / (action + ".uia.json")
        require(path.is_file() and not path.is_symlink() and path.stat().st_nlink == 1,
                "missing sync snapshot")
        data = path.read_bytes()
        require(sha256(data).hexdigest() == raw.get("uia_sha256", {}).get(action),
                "wrong sync snapshot digest")
        return [node["name"] for node in json.loads(data) if node["offscreen"] is False]

    def overview(action, expected, tokens, count):
        labels = names(action)
        require(expected <= set(labels) and labels.count("Token 总量") == labels.count("记录") == 1,
                "wrong " + action + " scope")
        for key, total in (("Token 总量", tokens), ("记录", count)):
            index = labels.index(key) + 1
            require(labels[index:index + 1] == [total], "wrong " + action + " totals")

    overview("sync.initial", {"同步", "全部来源", "2026-01-01 → 2026-11-14", "时区 · UTC"},
             "3,608,640", "157,440")
    history = set(names("sync.browse"))
    require({"取消", "全部来源  ·  2026-01-01 → 2026-11-14  ·  UTC"} <= history
            and "再次同步" not in history
            and any(label.startswith("3,608,640 Token · 157,440 条记录 · ") for label in history),
            "missing correct history during active stress sync")
    overview("sync.all", {"再次同步", "全部时间", "时区 · UTC"}, "5,708,384", "263,168")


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


def compare(rows, contract, hotspot, *, paired=True, evidence_root=None, baseline_exe=None,
            stress_diagnosis=None):
    for (profile, name), case in contract.items():
        require(case["candidate_only"] is (name == "settings.open" and profile in PROFILES),
                f"{profile} {name} invalid candidate_only flag")
    if stress_diagnosis is not None or BROWSE in contract:
        frozen = original_protocol()
        require(stress_diagnosis is not None, "missing --stress-diagnosis archive")
        require(BROWSE in contract and FINISH in contract and baseline_exe == frozen["release"]["desktop"]
                and hotspot == tuple(frozen["hotspot"])
                and all(case == frozen["window"].get(p, {}).get(name)
                        for (p, name), case in contract.items()), "wrong #98 stress protocol")
        failure = review_stress_diagnosis(stress_diagnosis)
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
        if key == BROWSE and not paired:
            require(not groups[key], "unexpected new baseline stress sync.browse attempt")
            result.setdefault(profile, {})[name] = {"base": failure}
            continue
        if case["candidate_only"] and not paired:
            require(not groups[key], name + " has no baseline")
            continue
        sides = ("base", "candidate") if paired else ("base",)
        if case["candidate_only"] or key == BROWSE:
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
            if key == BROWSE:
                pair["base"] = failure
        result.setdefault(profile, {})[name] = pair
    if paired and BROWSE in contract:
        finishes = [row for row in groups[FINISH] if row["side"] == "candidate"]
        require(len(finishes) == len(groups[BROWSE]), "unmatched candidate sync rounds")
        # Both sequences already have consecutive, unique round numbers from 1.
        for browse, finish in zip(groups[BROWSE], finishes, strict=True):
            check_stress_sync(evidence.root, browse, finish)
    return result


def slowest(matrix):
    from scenarios import ELIGIBLE
    stress = matrix["stress"]
    return "stress", max(ELIGIBLE, key=lambda name: stress[name]["base"]["query_ms"])


def read_rows(path):
    return [json.loads(line) for line in path.read_bytes().splitlines()]


def rust_contract(oracles):
    from scenarios import READS
    return {(profile, name): {"metrics": ["query_ms"], "oracle": oracles[profile][name],
                              "candidate_only": False}
            for profile in PROFILES for name in READS}


def main():
    import argparse

    from fixtures import save
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frozen", type=Path, help="checked-in #98 baseline manifest")
    parser.add_argument("output", type=Path)
    parser.add_argument("--rust", type=Path, help="AB/BA samples.jsonl")
    parser.add_argument("--windows", type=Path, help="AB/BA scenarios.jsonl")
    parser.add_argument("--stress-diagnosis", type=Path,
                        help="#98 evidence root containing diagnosis/summary-final.json")
    parser.add_argument("--scope", choices=["all", "rust", "windows"], default="all")
    parser.add_argument("--baseline-only", action="store_true", help="validate a baseline without accepting a candidate")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh results path")
    require(not args.stress_diagnosis or args.scope != "rust",
            "--stress-diagnosis is only for window comparisons")
    frozen = json.loads(args.frozen.read_bytes())
    if args.scope != "rust" and (args.stress_diagnosis or
                                 frozen["release"]["desktop"] == original_protocol()["release"]["desktop"]):
        frozen = frozen_protocol(args.frozen)
        require(args.stress_diagnosis, "missing --stress-diagnosis archive")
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
                                     baseline_exe=frozen["release"]["desktop"],
                                     stress_diagnosis=args.stress_diagnosis)
        if args.scope == "all":
            require(rust[0]["device"] == windows[0]["device"], "Rust/window device mismatch")
    save(args.output, summary)
    print(f"verified {args.scope}, paired={paired}")
    if args.stress_diagnosis:
        print("stress sync.browse baseline failed (n=0). No relative comparison.")


if __name__ == "__main__":
    main()
