"""Offline checks must reject missing and re-sealed, semantically wrong readbacks."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from frame_probe.snapshots import inspect


class SnapshotTest(unittest.TestCase):
    def test_missing_changed_or_wrong_startup_snapshot(self):
        with TemporaryDirectory() as folder:
            path = Path(folder)
            name = "startup.migrate"
            data = path / (name + ".uia.json")
            action = dict(id=name, observed=True, start_qpc_ns=1, uia_observed_qpc_ns=2)
            run = dict(actions=[action], launches=[dict(initial_client=[1600, 1000])])
            hashes = {name: "a" * 64}

            def check():
                return inspect(path, run, "fresh", {}, None, hashes)

            with self.assertRaisesRegex(ValueError, "missing evidence"):
                check()
            pane = dict(name="llmusage", role="ControlType.Pane", x=800, y=500, offscreen=False)
            node = dict(pane, role="ControlType.StatusBar", name="还没有用量记录。")
            data.write_text(json.dumps([pane, node]), encoding="utf8")
            with self.assertRaisesRegex(ValueError, "digest"):
                check()
            hashes[name] = digest(data)
            self.assertEqual(check(), {name})
            for invalid in [dict(node, name="旧记录"), dict(node, y=1050), dict(node, offscreen=True)]:
                data.write_text(json.dumps([pane, invalid]), encoding="utf8")
                hashes[name] = digest(data)
                with self.assertRaisesRegex(ValueError, "migration snapshot"):
                    check()
