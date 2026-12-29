"""Offline replay must protect the auxiliary UIA files used for correctness."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from frame_probe.snapshots import EXPLORE, SnapshotAudit, inspect, snapshots
from test_stress_browse import ARCHIVE


class SnapshotArchiveTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)

    def write_snapshots(self, names):
        hashes = {}
        for name in names:
            path = self.folder / (name + ".uia.json")
            path.write_bytes(b'[{"name":"test","offscreen":false}]')
            hashes[name] = digest(path)
        return hashes

    def test_overview_requires_the_exact_order_and_no_unsealed_files(self):
        names = ["cold.overview", "overview.trend"]
        hashes = self.write_snapshots(names)

        def replay(steps, scenario="overview"):
            actions = [dict(id=step, observed=True, start_qpc_ns=1, uia_observed_qpc_ns=i)
                       for i, step in enumerate(steps, 2)]
            receipt = dict(profile="edge", scenario=scenario, actions=actions)
            return snapshots(self.folder, receipt, {s: hashes[s] for s in steps})

        self.assertEqual(list(replay(names)), names)
        for bad in (names[:1], names[::-1], names + names[:1]):
            with self.subTest(steps=bad), self.assertRaises(ValueError):
                replay(bad)
        with self.assertRaises(ValueError):
            replay(names, "explore")
        (self.folder / "range.prepare.uia.json").write_bytes(b"[]")
        with self.assertRaises(ValueError):
            replay(names)

    def test_explore_requires_successful_observations_before_dependent_actions(self):
        hashes = self.write_snapshots(EXPLORE)
        actions = [dict(id=name, observed=True, start_qpc_ns=2 * i, uia_observed_qpc_ns=2 * i + 1)
                   for i, name in enumerate(EXPLORE, 1)]
        by_name = {a["id"]: a for a in actions}
        by_name["overview.trend"]["start_qpc_ns"] = by_name["cold.overview"]["start_qpc_ns"]
        burst = by_name["range.burst"]["start_qpc_ns"]
        by_name["range.prepare"]["uia_observed_qpc_ns"] = burst
        receipt = dict(profile="edge", scenario="explore", actions=actions)
        self.assertIn("range.burst", snapshots(self.folder, receipt, hashes))
        for step, changes in (
            ("range.prepare", dict(observed=False)),
            ("range.prepare", dict(uia_observed_qpc_ns=burst + 1)),
            ("overview.trend", dict(start_qpc_ns=3)),
            ("filter.close", dict(error="TimeoutError")),
            ("sessions.member.10", dict(uia_observed_qpc_ns=None)),
        ):
            altered = [dict(a, **changes) if a["id"] == step else a for a in actions]
            with self.subTest(step=step, changes=changes), self.assertRaises(ValueError):
                snapshots(self.folder, dict(receipt, actions=altered), hashes)

    def test_explore_readback_cannot_rely_on_unsealed_files(self):
        source = ARCHIVE / "frames/series-22-1-003-edge-explore"
        fixtures = (ARCHIVE / "98/fixtures").resolve()
        if not (source / "receipt.json").is_file() or not (fixtures / "manifest.json").is_file():
            self.skipTest("requires archived series-22-1 and fixtures")
        manifest = json.loads((fixtures / "manifest.json").read_bytes())
        receipt = json.loads((source / "receipt.json").read_bytes())
        hashes = json.loads((source / "cold.overview.json").read_bytes())["uia_sha256"]
        self.assertIn("sessions.duration", inspect(source, receipt, "edge", manifest, fixtures, hashes))
        for step in ["sessions.member.1", "sessions.member.10", "range.prepare", "filter.close"]:
            actions = [a for a in receipt["actions"] if a["id"] != step]
            reduced = {k: v for k, v in hashes.items() if k != step}
            with self.subTest(step=step), self.assertRaises(ValueError):
                inspect(source, dict(receipt, actions=actions), "edge", manifest, fixtures, reduced)
        with self.assertRaises(ValueError):
            inspect(source, dict(receipt, actions=receipt["actions"][::-1]),
                    "edge", manifest, fixtures, hashes)

    def test_settings_are_rejected_on_the_baseline_before_loading_fixtures(self):
        row = dict(side="base", profile="edge", scenario="settings.open")
        with self.assertRaisesRegex(ValueError, "candidate"):
            SnapshotAudit(self.folder, "unused").check(self.folder, {"scenario": "settings"}, row)
