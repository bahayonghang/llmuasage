"""Replay bounds for the two documented #98 measurement cases."""

import json
import unittest
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from test_stress_browse import ARCHIVE, CASES, FROZEN, sync_rows
from window_evidence import check_timings


def action(name, posted, observed):
    return {
        "id": name,
        "start_qpc_ns": posted,
        "uia_observed_qpc_ns": observed,
        "observed": True,
    }


class OptionsPrefetchTests(unittest.TestCase):
    def test_only_the_immediately_preceding_form_can_supply_the_complete_read(self):
        receipt = {
            "scenario": "explore",
            "actions": [action("filter.form", 1, 9), action("filter.open", 10, 30)],
        }
        raw = {
            "scenario": "filter.open",
            "replay_start_qpc_ns": 10,
            "events_qpc_ns": {
                "start": 12,
                "query_start": 2,
                "query_end": 6,
                "feedback": 16,
                "layout": 20,
                "paint": 21,
                "content": 25,
            },
        }
        metrics = {
            "content_ms": 13e-6,
            "feedback_ms": 4e-6,
            "query_ms": 4e-6,
            "layout_paint_ms": 1e-6,
            "present_ms": 4e-6,
        }
        with self.assertRaisesRegex(ValueError, "read outside"):
            check_timings(raw, metrics, receipt)
        self.assertEqual(check_timings(raw, metrics, receipt, measured=True), (10, 25))
        for change in (
            lambda actions: actions.pop(0),
            lambda actions: actions.insert(1, action("filter.type", 5, 8)),
            lambda actions: actions[0].update(observed=False),
            lambda actions: actions[0].update(error="timeout"),
            lambda actions: actions[0].update(start_qpc_ns=3),
            lambda actions: actions[0].update(uia_observed_qpc_ns=14),
            lambda actions: actions.insert(0, actions[0].copy()),
        ):
            altered = deepcopy(receipt)
            change(altered["actions"])
            with self.assertRaises(ValueError):
                check_timings(raw, metrics, altered, measured=True)
        for name, start in (("records.next", 2), ("filter.open", 9)):
            altered = deepcopy(receipt)
            altered["actions"][1]["id"] = name
            events = dict(raw["events_qpc_ns"], query_start=start, query_end=start + 4)
            with self.assertRaises(ValueError):
                check_timings(
                    dict(raw, scenario=name, events_qpc_ns=events),
                    metrics,
                    altered,
                    measured=True,
                )


class TerminalReplayTests(unittest.TestCase):
    def setUp(self):
        self.raw = {
            "side": "base",
            "profile": "stress",
            "scenario": "sync.finish",
            "replay_start_qpc_ns": 10,
        }
        self.receipt = {
            "scenario": "sync",
            "terminal_only_after_failed_browse": True,
            "actions": [
                action("sync.initial", 1, 9),
                action("sync.start", 10, 20),
                {
                    "id": "sync.browse",
                    "start_qpc_ns": 30,
                    "uia_observed_qpc_ns": 22_000_000_031,
                    "error": "browse timeout",
                },
                action("sync.finish", 10, 23_000_000_000),
                {
                    "id": "sync.recovery",
                    "observed": True,
                    "uia_observed_qpc_ns": 24_000_000_000,
                },
                action("sync.readback", 25_000_000_000, 26_000_000_000),
                action("sync.all", 27_000_000_000, 28_000_000_000),
            ],
        }

    def test_timeout_never_certifies_browsing_or_another_side_profile_or_build(self):
        from window_evidence import terminal_only

        self.assertTrue(terminal_only(self.raw, self.receipt, measured=True))
        with self.assertRaises(ValueError):
            terminal_only(self.raw, self.receipt, measured=False)
        for change in (
            {"side": "candidate"},
            {"profile": "main"},
            {"scenario": "sync.browse"},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                terminal_only(dict(self.raw, **change), self.receipt, measured=True)
        for change in (
            lambda r: r.pop("terminal_only_after_failed_browse"),
            lambda r: (
                r.pop("terminal_only_after_failed_browse"),
                r["actions"].pop(2),
                r["actions"].pop(3),
            ),
            lambda r: r["actions"].pop(2),
            lambda r: r["actions"][2].update(observed=True),
            lambda r: r["actions"][2].update(error="other failure"),
            lambda r: r["actions"][2].update(uia_observed_qpc_ns=31),
            lambda r: r["actions"][3].update(observed=False),
            lambda r: r["actions"][3].update(start_qpc_ns=40),
            lambda r: r["actions"][4].update(error="timeout"),
            lambda r: r["actions"].pop(),
        ):
            altered = deepcopy(self.receipt)
            change(altered)
            with self.assertRaises(ValueError):
                terminal_only(self.raw, altered, measured=True)

    def test_resealed_terminal_flag_cannot_escape_the_opt_in(self):
        from compare import validate
        from window_evidence import Evidence

        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for row in sync_rows(root, rounds=1):
                event = root / row["evidence"]
                replay = event.with_name("receipt.json")
                raw = json.loads(event.read_bytes())
                receipt = json.loads(replay.read_bytes())
                receipt.update(terminal_only_after_failed_browse=True)
                replay.write_bytes(json.dumps(receipt).encode())
                raw["receipt_sha256"] = digest(replay)
                event.write_bytes(json.dumps(raw).encode())
                row["evidence_sha256"] = digest(event)
                key = row["profile"], row["scenario"]
                with (
                    self.subTest(side=row["side"], key=key),
                    self.assertRaisesRegex(ValueError, "terminal-only"),
                ):
                    validate(
                        row,
                        key[1],
                        CASES[key],
                        Evidence(root, FROZEN["release"]["desktop"]),
                    )

    def test_archived_terminal_needs_both_reconciliations_and_the_failed_snapshot(self):
        from compare import check_stress_snapshots
        from window_evidence import terminal_only

        folder = ARCHIVE / "frames/m01-004-stress-sync"
        if not (folder / "receipt.json").exists():
            self.skipTest("requires archived stress timeout")
        receipt = json.loads((folder / "receipt.json").read_bytes())
        raw = dict(
            self.raw,
            replay_start_qpc_ns=receipt["actions"][1]["start_qpc_ns"],
            fixture_manifest_sha256=FROZEN["raw_sha256"]["98/fixtures/manifest.json"],
            uia_sha256={f.name[:-9]: digest(f) for f in folder.glob("*.uia.json")},
        )
        self.assertTrue(terminal_only(raw, receipt, measured=True))
        check_stress_snapshots(folder, raw, terminal=True)
        for step in ("sync.initial", "sync.browse", "sync.finish", "sync.all"):
            altered = deepcopy(raw)
            del altered["uia_sha256"][step]
            with self.subTest(step=step), self.assertRaises(ValueError):
                check_stress_snapshots(folder, altered, terminal=True)
        with self.assertRaises(ValueError):
            check_stress_snapshots(folder, raw, terminal=False)
