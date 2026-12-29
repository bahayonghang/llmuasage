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

    def obscured_idle(self, *, ledger=None, rows=(), log="available 9860", **changes):
        from compare import original_protocol

        self.folder = self.root / "series-22-1-001-stress-idle"
        self.folder.mkdir(exist_ok=True)
        self.folder.with_suffix(".log").write_text(log + "\n", encoding="utf8")
        receipt = dict(
            profile="stress", scenario="idle", lane="foreground", clock="QPC", reserved=True,
            driver_sha256=self.driver, exe_sha256=original_protocol()["release"]["desktop"],
            launches=[dict(pid=123, hwnd=456)], actions=[], semantic_path_complete=False,
            foreground_check=dict(ns=12345, unobscured=False, owner_active=True, active=True, focus=True),
            error="TimeoutError", detail="foreground unavailable",
            trace=[["frames.py", 827], ["frames.py", 668], ["first_window.py", 142]],
        )
        receipt.update(changes)
        path = self.folder / "receipt.json"
        path.write_text(json.dumps(receipt), encoding="utf8")
        entry = dict(ok=False, error="foreground unavailable", steps=0,
                     terminal_only=False, receipt_sha256=digest(path))
        entry.update(ledger or {})
        return self.check(entry, rows)

    def test_obscured_active_window_before_idle_is_retained_as_a_refusal(self):
        report = self.obscured_idle()
        self.assertEqual((report["attempted"], report["accepted"]), (1, 0))
        self.assertEqual(report["excluded"], [
            dict(attempt_id=self.folder.name, reason="foreground unavailable",
                 receipt=digest(self.folder / "receipt.json"))
        ])

    def test_idle_refusal_requires_the_original_guard_timeout_and_foreground_state(self):
        check = dict(ns=12, unobscured=False, owner_active=True, active=True, focus=True)
        for changes in (
            dict(foreground_check=None), dict(foreground_check=dict(check, unobscured=True)),
            dict(foreground_check=dict(check, focus=False)), dict(foreground_check=dict(check, ns=0)),
            dict(foreground_check=dict(check, active=False)), dict(foreground_check=dict(check, owner_active=False)),
            dict(lane="private-desktop"), dict(scenario="sync"), dict(launches=[]),
            dict(error="RuntimeError"), dict(trace=[]), dict(semantic_path_complete=True),
            dict(trace=[["frames.py", 827], ["frames.py", 686], ["first_window.py", 142]]),
            dict(detail="missed stable sample"),
            dict(detail="missed stable sample", ledger=dict(error="missed stable sample")),
            dict(exe_sha256="0" * 64), dict(ledger=dict(steps=1)), dict(ledger=dict(terminal_only=True)),
            dict(ledger=dict(side="candidate")), dict(ledger=dict(rejected=[["idle", "wrong total"]])),
        ):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.obscured_idle(**changes)

    def test_idle_replay_with_any_sign_of_collection_cannot_use_the_guard_refusal(self):
        for changes in (
            dict(actions=[{"id": "cold.overview"}]), dict(visibility={}), dict(idle={}),
            dict(composed_sha256={}), dict(trace_sha256="a" * 64), dict(instrumented=True),
            dict(adjusted_before_observation=True), dict(terminal_only_after_failed_browse=True),
            dict(profile="fresh"), dict(profile="main"), dict(reserved=False),
        ):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.obscured_idle(**changes)
        row = dict(evidence=self.folder.name + "/idle.json")
        with self.assertRaises(ValueError):
            self.obscured_idle(rows=[row])
        with self.assertRaises(ValueError):
            self.obscured_idle(log="busy 855")
        (self.folder / "dxgi.json").write_bytes(b"{}")
        with self.assertRaises(ValueError):
            self.obscured_idle()
