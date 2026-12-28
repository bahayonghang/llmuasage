"""Emit audited window rows alongside sealed replays. Errors are retained per attempt."""

import argparse
import json
import platform
from hashlib import sha256
from pathlib import Path

from calibrate_frames import overview_ready, readback
from fixtures import DB, require, verify
from frame_probe.rendered import check_render
from frame_probe.timing import action, endpoints, load_trace
from scenarios import fingerprint
from window_evidence import evidence_file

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


def confirmed(folder, data, sample, expected, checks, ref):
    name = sample["scenario"]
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
    elif name == "settings.open":
        from frame_probe.settings_readback import verify_defaults
        from frame_probe.snapshots import snapshots

        require(sample["side"] == "candidate" and sample["profile"] == data["profile"],
                "settings needs a candidate launch")
        nodes = snapshots(folder, data, sample["uia_sha256"])
        result = verify_defaults(folder, data, nodes, expected)
        require(result == ref, "wrong settings defaults")
        return result
    elif name.startswith("sync."):
        from frame_probe.sync_readback import observed_sync

        result = observed_sync(folder, data, sample)
        require(result == ref, "wrong sync result")
        return result
    else:
        require(checks[name]["ok"], "incorrect result: " + name)
    return ref


def make_row(
    path, receipt, manifest, stamp, case, scenario, checks, trace, number, side
):
    name = "cold.overview" if scenario == "idle" else scenario
    profile = receipt["profile"]
    act = action(receipt, name)
    sample = {
        "scenario": scenario,
        "profile": profile,
        "side": side,
        "replay_start_qpc_ns": act["start_qpc_ns"],
        "fixture_manifest_sha256": stamp,
        "uia_sha256": {
            x.name[:-9]: digest(evidence_file(path, x.name))
            for x in path.glob("*.uia.json")
        },
    }
    result = confirmed(
        path,
        receipt,
        sample,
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
        check_render(trace[0], scenario, events, result)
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
        "result": result,
        "pid": launch["pid"],
        "hwnd": launch["hwnd"],
        **sample,
        "exe_sha256": receipt["exe_sha256"],
        "receipt_sha256": digest(path / "receipt.json"),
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
    elif mode == "settings":
        require(side == "candidate" and profile != "fresh", "invalid settings launch")
        names_to_check = ["settings.open"]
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
