"""Fail-closed paired comparison of the predeclared #97 matrix."""
import json
import re
import subprocess
import tarfile
from collections import defaultdict
from functools import cache
from hashlib import sha256
from io import BytesIO
from math import isfinite
from pathlib import Path
from statistics import median

from fixtures import PROFILES, REVISION, digest, require
from scenarios import BUDGET
from window_evidence import Evidence, evidence_file, read_capture, replay_action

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


# Independently recorded before any candidate work. The release seals inputs.json and build.log.
BASE_PROBE_SEAL = "59cfae0b1170a31a20464e6012c630eb70af6458e2842b437d6c23507f851e22"
SCRIPTS = Path(__file__).resolve().parent


def verify_sources(stage, inputs):
    """Check Git archive bytes (including checkout EOLs) and the complete application overlay."""
    from probe_app import apply

    tree = stage / "tree"
    source = Path("desktop/native/src")
    backup = source / ".spec97-originals"
    # apply() verifies an existing overlay in place. Never allow it to create one here.
    require((tree / backup).is_dir() and inputs["api"] == apply(tree), "wrong application probes")
    revision = inputs["revision"]
    require(re.fullmatch("[0-9a-f]{40}", revision), "invalid Git revision")
    paths = ["Cargo.lock", "Cargo.toml", "build.rs", "src", "desktop/native"]
    archive = subprocess.run(["git", "archive", "--format=tar", revision, *paths],
                             cwd=SCRIPTS.parents[1], capture_output=True, check=False)
    require(archive.returncode == 0, "missing probe source revision")
    expected = set()
    with tarfile.open(fileobj=BytesIO(archive.stdout)) as files:
        for member in files:
            if not member.isreg():
                continue
            path = Path(member.name)
            original = files.extractfile(member).read()
            expected.add(path)
            if member.name in inputs["api"]:
                path = backup / path.relative_to(source)
                expected.add(path)
            elif path == source / "main.rs":
                anchor = b"fn main() -> std::process::ExitCode {"
                require(original.count(anchor) == 1, "wrong application entry point")
                original = original.replace(b"\r\n", b"\n").replace(
                    anchor, anchor + b"\n    let _measurement = gpui::spec97::start();")
            require(evidence_file(tree, str(path)).read_bytes() == original, "changed source " + member.name)
    actual = {p.relative_to(tree) for name in paths for p in
              ((tree / name).rglob("*") if (tree / name).is_dir() else [tree / name]) if p.is_file()}
    require(expected == actual, "unexpected application sources")


def verify_binary(path, expected, measured):
    data = evidence_file(path.parent, path.name).read_bytes()
    pe = int.from_bytes(data[60:64], "little")
    require(sha256(data).hexdigest() == expected and data.startswith(b"MZ")
            and data[pe:pe + 6] == b"PE\0\0d\x86" and b"LLMUSAGE_HOME" in data,
            "wrong x64 executable")
    for marker in (b"LLMUSAGE_SPEC97_MEASURE", b"spec97.tsv", b"input.accelerator"):
        require((marker in data) is measured, "wrong executable measurement mode")


def verify_probe(stage, seal, revision, idle, original, frozen):
    release = read_capture(stage, "release.json", seal)
    inputs = read_capture(stage, "inputs.json", release["inputs"])
    require(release["revision"] == inputs["revision"] == revision, "wrong probe revision")
    verify_binary(original, idle, measured=False)
    measured = release["sha256"]
    verify_binary(stage / "llmusage-native.exe", measured, measured=True)
    log = evidence_file(stage, "build.log")
    require(digest(log) == release["build_log"] and "Finished `release` profile" in log.read_text("utf8"),
            "wrong release build log")
    locks = {str(Path("Cargo.lock")): frozen["root"]["lock"],
             str(Path("desktop/native/Cargo.lock")): frozen["desktop_lock"]}
    require(release["locks"] == inputs["locks"] == locks, "wrong probe locks")
    for name, expected in locks.items():
        require(digest(evidence_file(stage, "tree/" + name)) == expected, "changed lockfile")
    for root, records in ((SCRIPTS, inputs["driver"]), (stage, inputs["hooks"])):
        for name, expected in records.items():
            require(digest(evidence_file(root, name)) == expected, "wrong probe hook or tool")
    verify_sources(stage, inputs)
    return {"revision": revision, "idle": idle, "measured": measured, "seal": seal}, inputs


def verify_probes(root, paired, base_probe, *, candidate_probe=None, candidate_revision=None,
                  candidate_release=None, candidate_sha256=None, candidate_probe_seal=None):
    candidate = (candidate_probe, candidate_revision, candidate_release, candidate_sha256,
                 candidate_probe_seal)
    require(all(candidate) if paired else not any(candidate), "wrong candidate probe arguments")
    if paired:
        require(re.fullmatch("[0-9a-f]{40}", candidate_revision) and candidate_revision != REVISION
                and subprocess.run(["git", "merge-base", "--is-ancestor", REVISION, candidate_revision],
                                   cwd=SCRIPTS, capture_output=True, check=False).returncode == 0,
                "invalid candidate revision")
    frozen = original_protocol()["release"]
    base, inputs = verify_probe(base_probe, BASE_PROBE_SEAL, REVISION, frozen["desktop"],
                                root / "baseline/llmusage-native.exe", frozen)
    result = {"base": base, "driver": digest(SCRIPTS / "frames.py")}
    if paired:
        other, records = verify_probe(candidate_probe, candidate_probe_seal, candidate_revision,
                                      candidate_sha256, candidate_release, frozen)
        require(len({base["idle"], base["measured"], other["idle"], other["measured"]}) == 4,
                "candidate reused a baseline binary")
        require(records["driver"] == inputs["driver"], "different probe tools")
        main = str(Path("tree/desktop/native/src/main.rs"))
        require(records["hooks"].keys() == inputs["hooks"].keys()
                and all(records["hooks"][key] == val for key, val in inputs["hooks"].items() if key != main),
                "different GPUI measurement hooks")
        result["candidate"] = other
    return result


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
    check_stress_snapshots(root / folder, raw, terminal=False)


def check_stress_snapshots(folder, raw, *, terminal):
    frozen = original_protocol()
    require(raw.get("fixture_manifest_sha256") == frozen["raw_sha256"]["98/fixtures/manifest.json"],
            "wrong stress fixture")

    def names(action):
        data = evidence_file(folder, action + ".uia.json").read_bytes()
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
    if terminal:
        # Preserve the timed-out snapshot. It cannot contribute a browsing measurement.
        finish = set(names("sync.finish"))
        require("再次同步" in finish and "取消" not in finish, "missing independent terminal state")
    else:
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


def check_sync_pairs(groups):
    # Each individual row already verified the sibling receipt and snapshot digests.
    # Both actions must originate in the same launch folder and import.
    def launches(profile, name):
        return [(r["round"], r["side"], Path(r["evidence"]).parent)
                for r in groups.get((profile, name), ())
                if not (profile == "stress" and r["side"] == "base")]

    for profile in PROFILES:
        require(launches(profile, "sync.browse") == launches(profile, "sync.finish"),
                "unmatched sync launches " + profile)


def compare(rows, contract, hotspot, *, paired=True, evidence_root=None, baseline_exe=None,
            stress_diagnosis=None, probes=None):
    if probes is not None:
        require(isinstance(probes, dict) and isinstance(probes.get("base_probe"), Path)
                and stress_diagnosis is not None, "expected probe archive paths")
        probes = verify_probes(stress_diagnosis, paired, **probes)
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
    fixtures = stress_diagnosis / "98/fixtures" if probes else None
    evidence = Evidence(evidence_root, baseline_exe, probes, fixtures=fixtures)
    result = {"probes": probes} if probes else {}
    groups = defaultdict(list)
    for row in rows:
        key = (row.get("profile"), row.get("scenario"))
        require(key in contract, f"unexpected or incomplete attempt {key}")
        validate(row, key[1], contract[key], evidence)
        groups[key].append(row)
    for folder, raw in evidence.terminal_timeouts:
        require(BROWSE in contract, "missing stress failure record")
        check_stress_snapshots(folder, raw, terminal=True)
        failure.setdefault("terminal_timeouts", []).append(
            {"round": raw["round"], "receipt_sha256": raw["receipt_sha256"]})
    evidence.check_launch_pairs(contract)
    require(len({row["device"] for row in rows}) == 1, "missing samples or device mismatch")
    if probes:
        from frame_probe.attempts import audit

        result["attempts"] = audit(evidence.root, rows, probes["driver"])
        check_sync_pairs(groups)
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


def check_devices(rust, windows):
    require({r["device"] for r in rust} == {w["device"] for w in windows}
            and len({r["device"] for r in rust}) == 1, "Rust/window device mismatch")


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
    parser.add_argument("--base-probe", type=Path, help="sealed baseline measurement directory")
    parser.add_argument("--candidate-probe", type=Path, help="paired measurement directory")
    parser.add_argument("--candidate-revision", help="full source commit of both candidate builds")
    parser.add_argument("--candidate-release", type=Path, help="unmodified candidate executable for idle")
    parser.add_argument("--candidate-sha256", help="independent SHA-256 of unmodified candidate executable")
    parser.add_argument("--candidate-probe-seal", help="independent SHA-256 of candidate probe release.json")
    parser.add_argument("--scope", choices=["all", "rust", "windows"], default="all")
    parser.add_argument("--baseline-only", action="store_true", help="validate a baseline without accepting a candidate")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh results path")
    require(not args.stress_diagnosis or args.scope != "rust",
            "--stress-diagnosis is only for window comparisons")
    candidate = {key: value for key, value in vars(args).items() if key.startswith("candidate_")}
    require(args.base_probe or not any(candidate.values()), "paired measurement requires --base-probe")
    require(not args.base_probe or args.stress_diagnosis, "--base-probe requires --stress-diagnosis")
    frozen = frozen_protocol(args.frozen)
    if args.scope != "rust":
        require(args.stress_diagnosis, "missing --stress-diagnosis archive")
        require(args.base_probe, "window comparison requires --base-probe")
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
        probes = {"base_probe": args.base_probe, **candidate}
        windows = read_rows(args.windows)
        summary["windows"] = compare(windows, cases, hotspot, paired=paired,
                                     evidence_root=args.windows.parent,
                                     baseline_exe=frozen["release"]["desktop"],
                                     stress_diagnosis=args.stress_diagnosis, probes=probes)
        summary["probes"] = summary["windows"].pop("probes")
        summary["attempts"] = summary["windows"].pop("attempts")
        if args.scope == "all":
            check_devices(rust, windows)
    save(args.output, summary)
    print(f"verified {args.scope}, paired={paired}")
    if args.stress_diagnosis:
        print("stress sync.browse baseline failed (n=0). No relative comparison.")


if __name__ == "__main__":
    main()
