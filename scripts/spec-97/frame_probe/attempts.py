"""Pair exports with append-only launch records, including refused observations."""

import json
import re
from collections import defaultdict
from hashlib import sha256
from pathlib import Path

from fixtures import require
from window_evidence import evidence_file, read_capture


# Both interrupted launches had already been labelled complete by the older
# driver. Keep their original bytes. Neither may contribute any timing.
OCCLUDED = "ae0a91f5bf554fa69cdd99bb131c6d5ea7259131f8340debe298411a4f763f06"


def refusal(entry, receipt):
    error = entry["error"]
    if not receipt:
        require(error == "desktop busy" and not entry["ok"], "unexplained missing receipt")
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
            receipt = read_capture(root, folder + "/receipt.json", seal) if seal else None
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
            require(entry["attempt_id"] == folder and (not receipt
                    or receipt["driver_sha256"] == driver), "wrong attempt or driver")
            if not entry["ok"] or entry.get("rejected"):
                require(folder not in by_launch, "refused sample in export")
                excluded.append(refusal(entry, receipt))
                continue
            require(receipt and receipt["semantic_path_complete"] and not entry["error"]
                    and entry["rejected"] == [] and folder in by_launch, "missing successful launch")
            expected = receipt["profile"], entry["number"], entry["side"]
            for row in by_launch[folder]:
                require((row["profile"], row["round"], row["side"]) == expected,
                        "wrong launch association")
            accepted.add(folder)
    actual = {p.name for p in root.glob("series-*") if p.is_dir()}
    require(ledgers and accepted == set(by_launch) and actual <= seen, "unaccounted launch")
    return dict(ledger_sha256=ledgers, attempted=len(seen), accepted=len(accepted),
                excluded=excluded, calibration=len(seen) - len(accepted) - len(excluded))
