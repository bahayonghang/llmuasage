"""Reconcile the visible #98 sync snapshots with the pre-optimization protocol."""

import json
import re
from hashlib import sha256

from fixtures import require
from window_evidence import evidence_file, terminal_only

# frames.py selects this start date before launching the sync workload.
SINCE = "2026-01-01"


def visible(folder, step, digests):
    data = evidence_file(folder, step + ".uia.json").read_bytes()
    require(
        sha256(data).hexdigest() == digests.get(step),
        "wrong sync snapshot digest " + step,
    )
    nodes = json.loads(data)
    require(
        isinstance(nodes, list)
        and nodes
        and all(
            isinstance(n, dict)
            and isinstance(n.get("name"), str)
            and type(n.get("offscreen")) is bool
            for n in nodes
        ),
        "invalid snapshot " + step,
    )
    return [n["name"] for n in nodes if not n["offscreen"]]


def number(text):
    require(re.fullmatch(r"[0-9]{1,3}(?:,[0-9]{3})*", text), "invalid sync total")
    value = int(text.replace(",", ""))
    require(f"{value:,}" == text, "noncanonical sync total")
    return value


def state(labels, expected):
    require(
        [s for s in labels if s in ("取消", "同步", "再次同步")] == [expected],
        "wrong sync state",
    )


def history(labels, expected, status="取消"):
    state(labels, status)
    scopes = [label for label in labels if " → " in label]
    require(len(scopes) == 1, "wrong historical scope")
    scope = re.fullmatch(
        rf"全部来源  ·  {SINCE} → ([0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}})  ·  UTC", scopes[0]
    )
    require(scope, "wrong historical scope")
    totals = [
        label for label in labels if " Token · " in label and " 条记录 · " in label
    ]
    require(len(totals) == 1, "missing or ambiguous history")
    match = re.fullmatch(
        r"([0-9,]+) Token · ([0-9,]+) 条记录 · [0-9,]+ 个会话", totals[0]
    )
    require(match, "invalid historical summary")
    result = {"tokens": number(match[1]), "events": number(match[2]), "until": scope[1]}
    require(result == expected, "wrong historical summary")
    return result


def overview(labels, scope, status):
    state(labels, status)
    require(
        labels.count("全部来源") == 1
        and [s for s in labels if s.startswith("时区 · ")] == ["时区 · UTC"]
        and [s for s in labels if " → " in s or s == "全部时间"] == [scope],
        "wrong sync overview scope",
    )
    result = {}
    for key, title in (("tokens", "Token 总量"), ("events", "记录")):
        require(labels.count(title) == 1 and labels[-1] != title, "missing sync total")
        result[key] = number(labels[labels.index(title) + 1])
    return result


def observed_sync(folder, receipt, raw):
    from compare import original_protocol

    protocol = original_protocol()
    require(
        raw.get("fixture_manifest_sha256")
        == protocol["raw_sha256"]["98/fixtures/manifest.json"],
        "wrong sync fixture",
    )
    timed_out = terminal_only(raw, receipt, measured=True)
    steps = ["sync.initial", "sync.start", "sync.browse", "sync.finish"]
    if timed_out:
        steps.append("sync.recovery")
    steps.extend(["sync.readback", "sync.all"])
    digests = raw.get("uia_sha256")
    require(
        raw.get("profile") == receipt.get("profile")
        and receipt.get("scenario") == "sync"
        and [a.get("id") for a in receipt["actions"]] == steps
        and (timed_out or all(a.get("observed") is True for a in receipt["actions"]))
        and isinstance(digests, dict)
        and set(digests) == set(steps),
        "incomplete sync replay",
    )
    snapshots = {step: visible(folder, step, digests) for step in steps}
    cases = protocol["window"][raw["profile"]]
    expected = cases["sync.browse"]["reference"]
    scope = f"{SINCE} → {expected['until']}"
    before = {key: expected[key] for key in ("events", "tokens")}
    require(
        overview(snapshots["sync.initial"], scope, "同步") == before,
        "wrong initial summary",
    )
    state(snapshots["sync.start"], "取消")
    reading = None
    if timed_out:
        # The failed observation may show a stale page or even the terminal state.
        # Only the separately recorded recovery can confirm its historical values.
        history(snapshots["sync.recovery"], expected, "再次同步")
    else:
        reading = history(snapshots["sync.browse"], expected)
    state(snapshots["sync.finish"], "再次同步")
    require(
        overview(snapshots["sync.readback"], scope, "再次同步") == before,
        "wrong history after sync",
    )
    final = overview(snapshots["sync.all"], "全部时间", "再次同步")
    original = cases["cold.overview"]["reference"]
    added = {key + "_added": final[key] - original[key] for key in final}
    require(added == cases["sync.finish"]["reference"], "wrong import")
    return added if raw["scenario"] == "sync.finish" else reading
