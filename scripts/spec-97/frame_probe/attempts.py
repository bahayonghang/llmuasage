"""Pair exports with append-only launch records, including refused observations."""

import csv
import json
import os
import re
from collections import defaultdict
from hashlib import sha256
from pathlib import Path

from fixtures import PROFILES, require
from window_evidence import evidence_file, read_capture


# Both interrupted launches had already been labelled complete by the older
# driver. Keep their original bytes. Neither may contribute any timing.
OCCLUDED = "ae0a91f5bf554fa69cdd99bb131c6d5ea7259131f8340debe298411a4f763f06"


def check_sync_logs(folder):
    # The pinned recorder may emit these two startup/stop warnings on this machine.
    # Reject unrecognized output even if a success line follows a recording error.
    def message(name):
        data = evidence_file(folder, name).read_bytes()
        text = data.decode("utf-16" if data.startswith(b"\xff\xfe") else "utf-8-sig")
        return " ".join(text.split())

    access = (
        "warning: PresentMon requires elevated privilege in order to query processes that are "
        "short-running or started on another account. Without it, those processes will be listed "
        "as '<unknown>' and they can't be targeted by --process_name nor trigger --terminate_on_proc_exit."
    )
    stats = "warning: --no_console_stats added because stdout does not support statistics reporting."
    stopped = "warning: --terminate_existing_session exits without capturing anything; ignoring all other options."
    require(message("pm.log").removeprefix(access).strip() == "Started recording."
            and message("pm-stop.log").removesuffix(stats).strip() == stopped, "sync recorder log")


def check_sync_recorder(folder, pid, before):
    from frame_probe.timing import PM

    meta = json.loads(evidence_file(folder, "pm.json").read_bytes())
    numbers = {"pid", "pm_exit", "stop_exit", "prelaunch_ns", "resumed_ns", "pm_started_ns"}
    require(isinstance(meta, dict) and set(meta) == numbers | {"clock", "recorder_sha256"}
            and all(type(meta[k]) is int for k in numbers)
            and meta["recorder_sha256"] == PM and meta["pid"] == pid
            and meta["pm_exit"] == meta["stop_exit"] == 0, "wrong sync recorder")
    clock = meta["clock"]
    require(isinstance(clock, dict) and set(clock) <= {"samples", "start_qpc_ns", "created_ft"}
            and isinstance(clock.get("samples"), list) and type(clock.get("start_qpc_ns")) is int,
            "missing sync clock")
    samples, created = clock["samples"], clock["start_qpc_ns"]
    require(0 < meta["prelaunch_ns"] <= created <= meta["resumed_ns"] <= meta["pm_started_ns"] < before
            and all(isinstance(s, list) and len(s) == 2 and all(type(v) is int for v in s)
                    for s in samples), "sync launch clock")
    estimates = [t for delay, t in samples if 0 <= delay <= 20000]
    require(len(estimates) >= 3 and max(estimates) - min(estimates) < 20000
            and min(samples)[1] == created, "sync recorder clock drift")
    check_sync_logs(folder)
    check_sync_presents(folder, pid, meta["pm_started_ns"], before)


def check_sync_presents(folder, pid, last, before):
    # No application trace is flushed on this aborted launch. Correlate the
    # recorder to the window only. These presents cannot supply sample timing.
    chain = None
    with evidence_file(folder, "pm.csv").open(encoding="utf-8-sig", newline="") as source:
        records = csv.DictReader(source)
        fields = records.fieldnames or []
        require(len(set(fields)) == len(fields), "duplicate recorder column")
        for row in records:
            require(row.get("Application") == "llmusage-native.exe" and row.get("Runtime") == "DXGI"
                    and row.get("ProcessID") == str(pid) and None not in row and None not in row.values(),
                    "wrong sync recorder target")
            address = int(row.get("SwapChainAddress", ""), 16)
            present = int(row.get("QPCTime", "")) * 100
            require(address > 0 and chain in (None, address)
                    and last < present < before, "mismatched sync present")
            last, chain = present, address
    require(chain is not None, "missing sync presents")


def check_foreground_timeout(folder, entry, receipt):
    from compare import original_protocol
    from frame_probe.composition import BASELINES

    check = receipt.get("foreground_check")
    launches = receipt.get("launches")
    profile, mode = receipt.get("profile"), receipt.get("scenario")
    release = original_protocol()["release"]["desktop"]
    collection = {"idle", "visibility", "trace_sha256", "composed_sha256",
                  "adjusted_before_observation", "terminal_only_after_failed_browse"}
    failure = "unresolved launch failure " + folder.name
    require(
        entry["ok"] is False and entry.get("side") == "base"
        and type(entry.get("steps")) is int and entry["steps"] == 0
        and entry.get("terminal_only") is False and entry.get("rejected", []) == []
        and receipt.get("lane") == "foreground" and mode in ("idle", "sync")
        and profile in PROFILES and folder.name.endswith(f"-{profile}-{mode}")
        and receipt.get("reserved") is True and receipt.get("clock") == "QPC"
        and receipt.get("semantic_path_complete") is False and receipt.get("detail") == entry["error"],
        failure,
    )
    # The frozen driver waits for an unobscured window before the first action.
    # A later timeout, including one inside idle_run(), has a different stack.
    require(
        receipt.get("error") == "TimeoutError"
        and receipt.get("trace") == [["frames.py", 827], ["frames.py", 668], ["first_window.py", 142]]
        and isinstance(launches, list) and len(launches) == 1 and isinstance(launches[0], dict)
        and all(type(launches[0].get(k)) is int and launches[0][k] > 0 for k in ("pid", "hwnd"))
        and isinstance(check, dict) and type(check.get("ns")) is int and check["ns"] > 0
        and check.get("unobscured") is False,
        failure,
    )
    # The driver overwrites this check at each poll. Only the final poll
    # distinguishes an inactive idle window from a focused but obscured one.
    state = ("owner_active", "active", "focus")
    inactive = mode == "idle" and all(check.get(k) is False for k in state)
    if inactive:
        seconds = entry.get("seconds")
        require(type(seconds) in (int, float) and 3 <= seconds < float("inf"), failure)
    else:
        require(all(check.get(k) is True for k in state), failure)
    allowed = {"receipt.json", "sandbox"}
    if mode == "sync":
        require(receipt.get("instrumented") is True and receipt.get("exe_sha256") in BASELINES - {release},
                failure)
        allowed.update({"pm.json", "pm.csv", "pm.log", "pm-stop.log"})
        check_sync_recorder(folder, launches[0]["pid"], check["ns"])
    else:
        require("instrumented" not in receipt and receipt.get("exe_sha256") == release, failure)
    require(
        receipt.get("actions") == [] and collection.isdisjoint(receipt)
        and all(p.name in allowed for p in folder.iterdir())
        and not os.path.lexists(folder / "sandbox/user/.llmusage/spec97.tsv")
        and re.fullmatch(rb"available [0-9]+",
                         evidence_file(folder.parent, folder.name + ".log").read_bytes().strip()),
        failure,
    )
    return {"foreground_at_timeout": "inactive"} if inactive else {}


def refusal(folder, entry, receipt):
    error = entry["error"]
    context = {}
    if receipt is None:
        require(error == "desktop busy" and not entry["ok"], "unexplained missing receipt")
    elif error == "foreground unavailable":
        context = check_foreground_timeout(folder, entry, receipt)
    elif not entry["ok"]:
        require(not receipt["semantic_path_complete"] and receipt["detail"] == error
                and error in {"input resumed or foreground unavailable",
                              "composed client obscured", "UIA query failed: Unexpected UIA process"},
                "unresolved launch failure " + entry["folder"])
    else:
        rejected = entry["rejected"]
        failure = "unresolved measurement failure " + entry["folder"]
        require(isinstance(rejected, list) and rejected, failure)
        scenarios = launch_scenarios(receipt, entry["side"])
        for row in rejected:
            require(isinstance(row, list) and len(row) == 2 and isinstance(row[0], str)
                    and row[0] in scenarios and row[1] == "display outside observed foreground",
                    failure)
            scenarios.remove(row[0])
        error = rejected[0][1]
    return dict(attempt_id=entry["attempt_id"], reason=error, receipt=entry.get("receipt_sha256"), **context)


def launch_scenarios(receipt, side):
    from compare import original_protocol

    profile, mode = receipt["profile"], receipt["scenario"]
    cases = original_protocol()["window"]
    require(side in {"base", "candidate"} and profile in cases, "unknown launch")
    old_stress_sync = (side, profile, mode) == ("base", "stress", "sync")
    flag = "terminal_only_after_failed_browse"
    if flag in receipt:
        require(old_stress_sync and receipt[flag] is True, "invalid terminal-only launch")
    if profile == "fresh":
        require(mode == "overview", "expected migration launch")
        return set(cases[profile])
    if mode == "sync":
        return {"sync.finish"} if old_stress_sync else {"sync.browse", "sync.finish"}
    if mode == "overview":
        return {"cold.overview", "overview.trend"}
    if mode == "explore":
        return {name for name, case in cases[profile].items()
                if not case["candidate_only"] and not name.startswith("sync.") and name != "idle"}
    if mode == "idle":
        return {"idle"}
    if mode == "settings":
        require(side == "candidate", "settings is candidate-only")
        return {"settings.open"}
    raise ValueError("unknown launch mode")


def audit(root, rows, driver):
    by_launch = defaultdict(list)
    for row in rows:
        by_launch[Path(row["evidence"]).parent.as_posix()].append(row)
    accepted, seen, excluded, ledgers = set(), set(), [], {}
    for file in sorted(root.glob("series-*.jsonl")):
        require(re.fullmatch(r"series-[0-9]+(-[0-9]+)?", file.stem), "invalid attempt log")
        data = evidence_file(root, file.name).read_bytes()
        ledgers[file.name] = sha256(data).hexdigest()
        for line in data.splitlines():
            entry = json.loads(line)
            folder = entry["folder"]
            require(folder.startswith(file.stem + "-") and folder not in seen
                    and Path(folder).name == folder, "duplicate or invalid attempt ID")
            seen.add(folder)
            seal = entry.get("receipt_sha256")
            if seal is None:
                # The prelaunch check runs before the driver creates its output directory.
                require(not os.path.lexists(root / folder), "unsealed launch artifacts " + folder)
                log = folder + ".log"
                if entry.get("attempt_id") and os.path.lexists(root / log):
                    require(re.fullmatch(rb"busy [0-9]+", evidence_file(root, log).read_bytes().strip()),
                            "inconsistent prelaunch log " + folder)
                receipt = None
            else:
                receipt = read_capture(root, folder + "/receipt.json", seal)
            if ledgers[file.name] == OCCLUDED:
                require(folder not in by_launch and receipt, "occluded launch in export")
                excluded.append(dict(attempt_id=folder, reason="system overlay", receipt=seal))
                continue
            if not entry.get("attempt_id"):
                # Earlier calibration logs predate per-attempt IDs. Never admit
                # them as evidence, nor allow a current driver into this branch.
                require(int(file.stem.split("-")[1]) <= 20 and folder not in by_launch
                        and (not receipt or receipt.get("driver_sha256") != driver),
                        "missing attempt ID")
                continue
            require(entry["attempt_id"] == folder and (receipt is None
                    or receipt.get("driver_sha256") == driver), "wrong attempt or driver")
            if entry["ok"]:
                require(entry["ok"] is True and entry["error"] == "" and receipt
                        and receipt.get("semantic_path_complete") is True
                        and not receipt.get("error") and not receipt.get("detail"),
                        "inconsistent successful launch " + folder)
            else:
                require(entry["ok"] is False and entry.get("rejected", []) == [],
                        "measurement rejection on failed launch " + folder)
            if not entry["ok"] or entry.get("rejected"):
                require(folder not in by_launch, "refused sample in export")
                excluded.append(refusal(root / folder, entry, receipt))
                continue
            require(entry["rejected"] == [] and folder in by_launch, "missing successful launch")
            expected = receipt["profile"], entry["number"], entry["side"]
            for row in by_launch[folder]:
                require((row["profile"], row["round"], row["side"]) == expected,
                        "wrong launch association")
            scenarios = launch_scenarios(receipt, entry["side"])
            names = [row["scenario"] for row in by_launch[folder]]
            require(set(names) == scenarios and len(names) == len(scenarios),
                    "incomplete or duplicate launch scenarios " + folder)
            accepted.add(folder)
    actual = {p.name for p in root.glob("series-*") if p.is_dir()}
    require(ledgers and accepted == set(by_launch) and actual <= seen, "unaccounted launch")
    return dict(ledger_sha256=ledgers, attempted=len(seen), accepted=len(accepted),
                excluded=excluded, calibration=len(seen) - len(accepted) - len(excluded))
