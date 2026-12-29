"""Summarize raw stress diagnostics without treating offline observations as timings."""

import argparse
import json
from itertools import pairwise
from pathlib import Path
from statistics import median

from replay import SEAL, fixtures, require

ORACLE = SEAL["window"]["stress"]["sync.browse"]["reference"]


def historical(names):
    scope = f"全部来源  ·  2026-01-01 → {ORACLE['until']}  ·  UTC"
    totals = f"{ORACLE['tokens']:,} Token · {ORACLE['events']:,} 条记录 · "
    return (
        {"取消", scope} <= names
        and "再次同步" not in names
        and any(label.startswith(totals) for label in names)
    )


def window(path):
    receipt = json.loads((path / "receipt.json").read_bytes())
    require(
        receipt["lane"] == "private-desktop"
        and receipt["profile"] == "stress"
        and receipt["scenario"] == "sync",
        "wrong replay",
    )
    require(receipt["exe_sha256"] == SEAL["release"]["desktop"], "wrong baseline")
    action = next((a for a in receipt["actions"] if a["id"] == "sync.browse"), {})
    snap = path / "sync.browse.uia.json"
    names = (
        {n["name"] for n in json.loads(snap.read_bytes()) if not n["offscreen"]}
        if snap.exists()
        else set()
    )
    return {
        "receipt": fixtures.digest(path / "receipt.json"),
        "snapshot": fixtures.digest(snap) if snap.exists() else None,
        "driver": receipt["driver_sha256"],
        "error": receipt.get("detail"),
        "reloaded": len(action.get("stale_reloads_qpc_ns", [])),
        "stale_while_busy": {"取消", "读取期间数据已更改。请刷新。", "重新加载第一页"}
        <= names,
        "terminal_in_browse": "再次同步" in names,
        "correct_while_busy": historical(names)
        and action.get("observed") is True
        and not action.get("error"),
        "path_complete": receipt["semantic_path_complete"],
    }


def reads(path):
    groups = {}
    for line in path.read_bytes().splitlines():
        row = json.loads(line)
        require(
            (row["events"], row["tokens"], row["rows"])
            == (ORACLE["events"], ORACLE["tokens"], 20),
            "wrong read totals",
        )
        require(
            row["changed"] == (row["before"] != row["after"]), "inconsistent observer"
        )
        first = int(row["before"].split(":")[1])
        last = int(row["after"].split(":")[1])
        if first == last == 230_592:
            stage = "initial"
        elif first < 460_992:
            stage = "repricing" if last <= 460_992 else "crossing"
        else:
            stage = "importing" if first < 493_760 else "after_last_shard"
        groups.setdefault(stage, []).append(row)
    require(groups, "missing reads")
    report = {"sha256": fixtures.digest(path)}
    for stage, group in groups.items():
        report[stage] = {
            "n": len(group),
            "changed": sum(r["changed"] for r in group),
            "median_ms": {
                key: median(r[key] for r in group)
                for key in ("summary_ms", "logs_ms", "read_ms")
            },
        }
    return report


def cadence(path):
    rows = [json.loads(r) for r in path.read_bytes().splitlines()]
    report = {"sha256": fixtures.digest(path), "n": len(rows)}
    for name, phase in [
        ("repricing", [r for r in rows if r[4]]),
        ("importing", [r for r in rows if not r[4] and r[5] == 64]),
    ]:
        report[name] = {}
        for key, i in [("revision", 2), ("data_version", 3)]:
            changes = [b[0] for a, b in pairwise(phase) if a[i] != b[i]]
            require(len(changes) > 1, "missing phase transitions")
            report[name][key] = {
                "changes": len(changes),
                "median_gap_ms": median(b - a for a, b in pairwise(changes)) / 1e6,
            }
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("attempts", type=Path, nargs="+")
    args = parser.parse_args()
    report = {}
    for folder in args.attempts:
        key = folder.resolve().relative_to(args.evidence.resolve()).as_posix()
        item = {}
        for file, label, analyze in [
            ("receipt.json", "window", lambda p: window(p.parent)),
            ("reads.jsonl", "reads", reads),
            ("poll.jsonl", "cadence", cadence),
        ]:
            if (folder / file).exists():
                item[label] = analyze(folder / file)
        if (folder / "change.jsonl").exists():
            item["phase_sha256"] = fixtures.digest(folder / "change.jsonl")
        require(item and key not in report, "missing or duplicate attempt")
        report[key] = item
    print(json.dumps(report, ensure_ascii=False, indent=2))
