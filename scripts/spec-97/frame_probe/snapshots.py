"""Recheck the sealed synthetic facts independently of reported sample results."""

import json
from hashlib import sha256

from calibrate_frames import overview_ready, readback
from fixtures import DB, require, verify
from frames import ranking_visible, sessions_settled
from window_evidence import evidence_file, observed_action


# The frozen foreground driver interleaves ten drilldowns with returns to the
# ranking. readback() also uses these auxiliary files outside the timed actions.
OVERVIEW = ("cold.overview", "overview.trend")
EXPLORE = (
    *OVERVIEW,
    "filter.form", "filter.open", "filter.type", "filter.clear", "filter.close", "filter.cancel",
    "records.open", "records.next", "records.prev",
    "sessions.open", "sessions.ready", "sessions.duration",
    *(f"sessions.{step}.{rank}" for rank in range(1, 11) for step in ("member", "ranking")),
    "status.open", "status.costs", "behavior.activity", "usage.explorer", "quota.offline",
    "overview.return", "range.prepare", "range.burst",
)
SNAPSHOT_STEPS = {
    "overview": OVERVIEW,
    "explore": EXPLORE,
    "idle": ("cold.overview",),
    "settings": ("cold.overview", "settings.open"),
}


def snapshots(folder, receipt, digests, *, profile=None):
    steps = tuple(step["id"] for step in receipt["actions"])
    if (profile or receipt.get("profile")) == "fresh":
        require(receipt.get("scenario", "overview") == "overview", "wrong migration launch")
        expected = ("startup.migrate",)
    else:
        expected = SNAPSHOT_STEPS.get(receipt.get("scenario"))
    require(steps == expected and set(steps) == set(digests), "incomplete snapshot list")
    require(all(p.name.removesuffix(".uia.json") in digests for p in folder.glob("*.uia.json")),
            "unsealed snapshot")
    result = {}
    previous_start = previous_end = 0
    for step in steps:
        start, observed = observed_action(receipt, step)
        if step == "overview.trend":
            # The overview and its trend both start at process creation.
            require(start == previous_start and previous_end <= observed, "wrong trend timing")
        else:
            require(previous_end <= start, "overlapping replay action " + step)
        previous_start, previous_end = start, observed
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
    nodes = snapshots(folder, receipt, digests, profile=profile)
    size = receipt["launches"][0]["initial_client"]
    if profile == "fresh":
        require(list(nodes) == ["startup.migrate"] and on_screen(
            nodes["startup.migrate"], size, lambda name: "还没有用量记录" in name
        ), "wrong migration snapshot")
        return {"startup.migrate"}
    expected = manifest["expected"][profile]
    if receipt["scenario"] == "settings":
        from frame_probe.settings_readback import verify_defaults

        verify_defaults(folder, receipt, nodes, expected)
        return {"settings.open"}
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
        markers = {k: markers[k] for k in OVERVIEW}
    else:
        ready, ranked = nodes["sessions.ready"], nodes["sessions.duration"]
        require(sessions_settled(ready)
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
        if raw["scenario"] == "settings.open":
            require(raw["side"] == "candidate", "settings needs a candidate launch")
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
