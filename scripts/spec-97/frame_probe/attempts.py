"""Pair exports with append-only launch records, including refused observations."""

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


def check_idle_obstruction(folder, entry, receipt):
    from compare import original_protocol

    check = receipt.get("foreground_check")
    launches = receipt.get("launches")
    profile = receipt.get("profile")
    collection = {"idle", "visibility", "trace_sha256", "composed_sha256", "instrumented",
                  "adjusted_before_observation", "terminal_only_after_failed_browse"}
    failure = "unresolved launch failure " + folder.name
    require(
        entry["ok"] is False and entry.get("side") == "base"
        and type(entry.get("steps")) is int and entry["steps"] == 0
        and entry.get("terminal_only") is False and entry.get("rejected", []) == []
        and receipt.get("lane") == "foreground" and receipt.get("scenario") == "idle"
        and profile in PROFILES and folder.name.endswith(f"-{profile}-idle")
        and receipt.get("reserved") is True and receipt.get("clock") == "QPC"
        and receipt.get("exe_sha256") == original_protocol()["release"]["desktop"]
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
        and check.get("unobscured") is False
        and all(check.get(k) is True for k in ("owner_active", "active", "focus")),
        failure,
    )
    require(
        receipt.get("actions") == [] and collection.isdisjoint(receipt)
        and all(p.name in {"receipt.json", "sandbox"} for p in folder.iterdir())
        and not os.path.lexists(folder / "sandbox/user/.llmusage/spec97.tsv")
        and re.fullmatch(rb"available [0-9]+",
                         evidence_file(folder.parent, folder.name + ".log").read_bytes().strip()),
        failure,
    )


def refusal(folder, entry, receipt):
    error = entry["error"]
    if receipt is None:
        require(error == "desktop busy" and not entry["ok"], "unexplained missing receipt")
    elif error == "foreground unavailable":
        check_idle_obstruction(folder, entry, receipt)
    elif not entry["ok"]:
        require(not receipt["semantic_path_complete"] and receipt["detail"] == error
                and error in {"input resumed or foreground unavailable",
                              "composed client obscured", "UIA query failed: Unexpected UIA process"},
                "unresolved launch failure " + entry["folder"])
    else:
        rejected = entry["rejected"]
        require(not error and rejected and all(reason == "display outside observed foreground"
                for _, reason in rejected), "unresolved measurement failure " + entry["folder"])
        error = rejected[0][1]
    return dict(attempt_id=entry["attempt_id"], reason=error, receipt=entry.get("receipt_sha256"))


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
            if not entry["ok"] or entry.get("rejected"):
                require(folder not in by_launch, "refused sample in export")
                excluded.append(refusal(root / folder, entry, receipt))
                continue
            require(receipt and receipt["semantic_path_complete"] and not entry["error"]
                    and entry["rejected"] == [] and folder in by_launch, "missing successful launch")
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
