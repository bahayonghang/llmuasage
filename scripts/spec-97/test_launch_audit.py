"""Each attempted replay must account for its on-disk evidence and exported scenarios."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from frame_probe.attempts import audit


class LaunchAuditTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.log = self.root / "series-22-1.jsonl"
        self.folder = self.root / "series-22-1-001-edge-sync"
        self.driver = "d" * 64

    def check(self, entry, rows=()):
        line = dict(folder=self.folder.name, attempt_id=self.folder.name,
                    number=1, side="base")
        line.update(entry)
        self.log.write_text(json.dumps(line) + "\n", encoding="utf8")
        return audit(self.root, rows, self.driver)

    def export(self, profile, mode, names, side="base", **extra):
        self.folder.mkdir(exist_ok=True)
        receipt = dict(profile=profile, scenario=mode, driver_sha256=self.driver,
                       semantic_path_complete=True, **extra)
        path = self.folder / "receipt.json"
        path.write_text(json.dumps(receipt), encoding="utf8")
        entry = dict(ok=True, error="", rejected=[], side=side, receipt_sha256=digest(path))
        rows = [dict(profile=profile, scenario=name, side=side, round=1,
                     evidence=f"{self.folder.name}/{name}.json") for name in names]
        return self.check(entry, rows)

    def test_overview_needs_both_scenarios_exactly_once(self):
        names = ["cold.overview", "overview.trend"]
        self.assertEqual(self.export("edge", "overview", names)["accepted"], 1)
        for bad in (names[:1], names + names[:1], names[:1] * 2, names + ["records.prev"]):
            with self.subTest(names=bad), self.assertRaises(ValueError):
                self.export("edge", "overview", bad)

    def test_busy_desktop_cannot_hide_an_unsealed_failure(self):
        busy = dict(ok=False, error="desktop busy")
        self.folder.with_suffix(".log").write_text("busy 7241\n", encoding="utf8")
        self.assertEqual(self.check(busy)["excluded"][0]["reason"], "desktop busy")
        self.folder.mkdir()
        receipt = dict(driver_sha256=self.driver, semantic_path_complete=False,
                       detail="wrong sync overview scope")
        (self.folder / "receipt.json").write_text(json.dumps(receipt), encoding="utf8")
        with self.assertRaises(ValueError):
            self.check(busy)

    def test_busy_desktop_conflicts_with_launch_traces_even_without_receipt(self):
        busy = dict(ok=False, error="desktop busy")
        self.folder.with_suffix(".log").write_text("available 9135\n", encoding="utf8")
        with self.assertRaises(ValueError):
            self.check(busy)
        self.folder.with_suffix(".log").write_text("busy 244\n", encoding="utf8")
        self.folder.mkdir()
        (self.folder / "pm.csv").write_bytes(b"trace")
        with self.assertRaises(ValueError):
            self.check(busy)

    def test_explore_cannot_export_only_the_startup_pair(self):
        names = ["cold.overview", "overview.trend", "filter.open", "filter.type",
                 "filter.clear", "records.next", "records.prev", "sessions.duration",
                 "status.costs", "behavior.activity", "usage.explorer", "quota.offline",
                 "range.burst"]
        self.assertEqual(self.export("wide", "explore", names)["accepted"], 1)
        for bad in (names[:2], names[:-1], names + ["settings.open"]):
            with self.subTest(names=bad), self.assertRaises(ValueError):
                self.export("wide", "explore", bad, "candidate")

    def test_only_old_stress_sync_can_omit_browse(self):
        finish = ["sync.finish"]
        pair = ["sync.browse", "sync.finish"]
        timeout = dict(terminal_only_after_failed_browse=True)
        self.assertEqual(self.export("stress", "sync", finish, **timeout)["accepted"], 1)
        self.assertEqual(self.export("main", "sync", pair)["accepted"], 1)
        self.assertEqual(self.export("stress", "sync", pair, "candidate")["accepted"], 1)
        for profile, side in (("main", "base"), ("stress", "candidate")):
            with self.subTest(profile=profile, side=side):
                with self.assertRaises(ValueError):
                    self.export(profile, "sync", finish, side)
                with self.assertRaises(ValueError):
                    self.export(profile, "sync", pair, side, **timeout)
        with self.assertRaises(ValueError):
            self.export("stress", "sync", pair)

    def test_candidate_settings_and_idle_are_separate_launches(self):
        names = ["settings.open"]
        self.assertEqual(self.export("edge", "settings", names, "candidate")["accepted"], 1)
        self.assertEqual(self.export("main", "idle", ["idle"])["accepted"], 1)
        for profile, mode, side, rows in (
            ("edge", "settings", "base", names),
            ("fresh", "settings", "candidate", names),
            ("edge", "settings", "candidate", names + ["cold.overview"]),
            ("main", "idle", "candidate", names),
            ("fresh", "overview", "base", ["cold.overview"]),
        ):
            with self.subTest(profile=profile, mode=mode, side=side), self.assertRaises(ValueError):
                self.export(profile, mode, rows, side)
