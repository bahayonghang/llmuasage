"""Emit audited window rows alongside sealed replays. Errors are retained per attempt."""

import argparse
import json
import platform
from hashlib import sha256
from pathlib import Path

from calibrate_frames import overview_ready, readback
from fixtures import DB, require, verify
from frame_probe.timing import action, endpoints, load_trace
from scenarios import fingerprint

PAIRS = {
    "content_ms": ("start", "content"),
    "feedback_ms": ("start", "feedback"),
    "query_ms": ("query_start", "query_end"),
    "migration_ms": ("migration_start", "migration_end"),
    "layout_paint_ms": ("layout", "paint"),
    "present_ms": ("paint", "content"),
}


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def names(path, step):
    values = json.loads((path / (step + ".uia.json")).read_bytes())
    return [v["name"] for v in values]


def confirmed(folder, data, name, expected, checks, ref):
    if name == "startup.migrate":
        require(
            "还没有用量记录" in " ".join(names(folder, name)) and ref == 0,
            "wrong migration",
        )
    elif name == "idle":
        require(
            overview_ready(
                names(folder, "cold.overview"), expected["all"], expected["channels"]
            ),
            "wrong idle summary",
        )
    elif name.startswith("sync."):
        initial = expected["before_sync"]
        require(
            f"{initial['tokens']:,}" in names(folder, "sync.initial"),
            "wrong initial summary",
        )
        if name == "sync.browse":
            found = names(folder, name)
            require(
                "取消" in found
                and "再次同步" not in found
                and f"{ref['tokens']:,} Token" in " ".join(found)
                and f"{ref['events']:,}" in " ".join(found)
                and ref["until"] in " ".join(found),
                "wrong historical page",
            )
        else:
            require("再次同步" in names(folder, name), "missing completion")
            final = names(folder, "sync.all")
            require(
                all(
                    f"{expected['all'][k] + ref[k + '_added']:,}" in final
                    for k in ("tokens", "events")
                ),
                "wrong import",
            )
    else:
        require(checks[name]["ok"], "incorrect result: " + name)


def make_row(
    path, receipt, manifest, stamp, case, scenario, checks, trace, number, side
):
    name = "cold.overview" if scenario == "idle" else scenario
    profile = receipt["profile"]
    act = action(receipt, name)
    confirmed(
        path,
        receipt,
        scenario,
        manifest["expected"].get(profile),
        checks,
        case["reference"],
    )
    (launch,) = receipt["launches"]
    device = fingerprint(
        [platform.win32_ver(), platform.machine(), platform.processor()]
    )
    row = {
        "profile": profile,
        "scenario": scenario,
        "device": device,
        "round": number,
        "side": side,
        "clock": "QPC",
        "oracle": case["oracle"],
        "foreground": True,
        "unobscured": True,
        "lost": 0,
        "ok": True,
        "present_source": "etw_dxgi" if scenario == "idle" else "presentmon_displayed",
    }
    extra = {}
    if scenario == "idle":
        raw = receipt["idle"]
        row.update(
            quiet=True, recorder_control=raw["recorder_control"], stable=raw["stable"]
        )
        metrics = {m: raw[m] for m in case["metrics"]}
        extra["dxgi_sha256"] = digest(path / "dxgi.json")
    else:
        events = endpoints(*trace, receipt, scenario)
        extra["events_qpc_ns"] = events
        extra["capture_sha256"] = {
            n: digest(path / n) for n in ("pm.csv", "pm.log", "pm.json")
        }
        metrics = {
            m: (events[PAIRS[m][1]] - events[PAIRS[m][0]]) / 1e6
            for m in case["metrics"]
        }
    raw = {
        **row,
        **extra,
        "result": case["reference"],
        "pid": launch["pid"],
        "hwnd": launch["hwnd"],
        "replay_start_qpc_ns": act["start_qpc_ns"],
        "exe_sha256": receipt["exe_sha256"],
        "receipt_sha256": digest(path / "receipt.json"),
        "fixture_manifest_sha256": stamp,
        "uia_sha256": {x.name[:-9]: digest(x) for x in path.glob("*.uia.json")},
    }
    dest = path / (scenario + ".json")
    with dest.open("x", encoding="utf8", newline="\n") as out:
        json.dump(raw, out, ensure_ascii=False, indent=2)
    return {
        **row,
        "metrics": metrics,
        "evidence": path.name + "/" + dest.name,
        "evidence_sha256": digest(dest),
    }


def emit(folder, fixtures, side, number):
    data = json.loads((folder / "receipt.json").read_bytes())
    require(
        data["semantic_path_complete"]
        and data["lane"] == "foreground"
        and not data.get("error"),
        "replay failed",
    )
    verify(fixtures)
    seal = fixtures / "manifest.json"
    manifest = json.loads(seal.read_bytes())
    profile = data["profile"]
    mode = data["scenario"]
    cases = manifest["window"][profile]
    if mode == "idle":
        names_to_check = ["idle"]
    elif mode == "sync":
        names_to_check = (
            ["sync.finish"]
            if profile == "stress" and side == "base"
            else ["sync.browse", "sync.finish"]
        )
    elif profile == "fresh":
        names_to_check = ["startup.migrate"]
    else:
        names_to_check = [
            k
            for k in cases
            if not k.startswith("sync.") and k not in ("idle", "settings.open")
        ]
        if mode == "overview":
            names_to_check = ["cold.overview", "overview.trend"]
    trace = load_trace(folder, data) if mode != "idle" else None
    checks = {}
    if mode in ("explore", "overview") and profile != "fresh":
        checks = readback(
            folder, fixtures / profile / DB, manifest["expected"][profile]
        )
    for name in names_to_check:
        try:
            row = make_row(
                folder,
                data,
                manifest,
                digest(seal),
                cases[name],
                name,
                checks,
                trace,
                number,
                side,
            )
        except (ValueError, RuntimeError, KeyError) as e:
            row = {
                "profile": profile,
                "scenario": name,
                "round": number,
                "side": side,
                "ok": False,
                "error": str(e),
            }
        yield row


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--side", choices=["base", "candidate"], required=True)
    parser.add_argument("--number", type=int, required=True)
    args = parser.parse_args()
    for item in emit(
        args.folder.resolve(), args.fixtures.resolve(), args.side, args.number
    ):
        print(json.dumps(item, ensure_ascii=False))
