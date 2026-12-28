"""Offline replay must protect the auxiliary UIA files used for correctness."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from frame_probe.snapshots import SnapshotAudit, inspect, snapshots
from test_stress_browse import ARCHIVE


class SnapshotArchiveTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)

    def test_overview_requires_the_exact_order_and_no_unsealed_files(self):
        names = ["cold.overview", "overview.trend"]
        hashes = {}
        for name in names:
            path = self.folder / (name + ".uia.json")
            path.write_bytes(b'[{"name":"test","offscreen":false}]')
            hashes[name] = digest(path)

        def replay(steps, scenario="overview"):
            receipt = dict(profile="edge", scenario=scenario, actions=[dict(id=s) for s in steps])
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
