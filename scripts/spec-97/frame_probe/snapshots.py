"""Recheck the sealed synthetic facts independently of reported sample results."""

import json
from hashlib import sha256

from calibrate_frames import overview_ready, readback
from fixtures import DB, require, verify
from frames import ranking_visible, sessions_settled
from window_evidence import evidence_file, observed_action


def snapshots(folder, receipt, digests):
    steps = [step["id"] for step in receipt["actions"]]
    require(steps and len(set(steps)) == len(steps) and set(steps) == set(digests),
            "incomplete snapshot list")
    result = {}
    for step in steps:
        data = evidence_file(folder, step + ".uia.json").read_bytes()
        require(sha256(data).hexdigest() == digests[step], "wrong snapshot digest " + step)
        nodes = json.loads(data)
        require(isinstance(nodes, list) and nodes and all(
            isinstance(n, dict) and isinstance(n.get("name"), str)
            and type(n.get("offscreen")) is bool for n in nodes
        ), "invalid snapshot " + step)
        result[step] = nodes
    return result


def on_screen(nodes, size, marker):
    width, height = size
    panes = [n for n in nodes if n["role"] == "ControlType.Pane" and n["name"] == "llmusage"]
    require(len(panes) == 1, "ambiguous application pane")
    pane = panes[0]
    return any(not n["offscreen"] and marker(n["name"])
               and abs(n["x"] - pane["x"]) < 0.49 * width
               and abs(n["y"] - pane["y"]) < 0.48 * height for n in nodes)


def inspect(folder, receipt, profile, manifest, root, digests):
    nodes = snapshots(folder, receipt, digests)
    size = receipt["launches"][0]["initial_client"]
    if profile == "fresh":
        require(list(nodes) == ["startup.migrate"] and on_screen(
            nodes["startup.migrate"], size, lambda name: "还没有用量记录" in name
        ), "wrong migration snapshot")
        return {"startup.migrate"}
    expected = manifest["expected"][profile]
    if receipt["scenario"] == "idle":
        require(list(nodes) == ["cold.overview"] and overview_ready(
            [n["name"] for n in nodes["cold.overview"] if not n["offscreen"]],
            expected["all"], expected["channels"]
        ), "wrong idle snapshot")
        return {"idle"}
    require(receipt["scenario"] in ("overview", "explore"), "unknown snapshot protocol")
    checks = readback(folder, root / profile / DB, expected)
    markers = {
        "cold.overview": "Token 总量", "overview.trend": "Token 趋势",
        "filter.open": "返回", "filter.type": expected["facts"]["needle"],
        "filter.clear": "返回", "records.next": "展开记录 21 · ",
        "records.prev": "展开记录 1 · ", "status.costs": " · ".join(expected["facts"]["costs"][0][:2]),
        "behavior.activity": "缺少回合记录", "usage.explorer": "总计 · 归因费用 · USD",
        "quota.offline": "未找到凭据。", "range.burst": "Token 总量",
    }
    if receipt["scenario"] == "overview":
        markers = {k: markers[k] for k in ("cold.overview", "overview.trend")}
    else:
        ready, ranked = nodes["sessions.ready"], nodes["sessions.duration"]
        _, observed = observed_action(receipt, "sessions.ready")
        start, _ = observed_action(receipt, "sessions.duration")
        require(observed <= start and sessions_settled(ready)
                and ranking_visible(ready, size) and ranking_visible(ranked, size),
                "rank not visible across sort")
        require(checks["sessions.duration"]["ok"] and checks["range.prepare"]["ok"],
                "wrong session or range snapshot")
    for key, label in markers.items():
        require(checks[key]["ok"] and on_screen(nodes[key], size, lambda name, s=label: s in name),
                "wrong or clipped snapshot " + key)
    return set(markers) | ({"sessions.duration"} if receipt["scenario"] == "explore" else set())


class SnapshotAudit:
    def __init__(self, root, stamp):
        self.root = root
        self.stamp = stamp
        self.manifest = None
        self.checked = {}

    def check(self, folder, receipt, raw):
        hashes = raw.get("uia_sha256")
        require(isinstance(hashes, dict) and hashes
                and raw.get("fixture_manifest_sha256") == self.stamp, "missing snapshot or fixture seal")
        if self.manifest is None:
            require(sha256(evidence_file(self.root, "manifest.json").read_bytes()).hexdigest()
                    == self.stamp, "changed fixture manifest")
            self.manifest = verify(self.root)
        identity = (raw["receipt_sha256"], raw["profile"], raw["round"], raw["side"], hashes)
        if folder not in self.checked:
            passed = inspect(folder, receipt, raw["profile"], self.manifest, self.root, hashes)
            self.checked[folder] = identity, passed
        previous, passed = self.checked[folder]
        require(previous == identity and raw["scenario"] in passed, "different launch or snapshot")
