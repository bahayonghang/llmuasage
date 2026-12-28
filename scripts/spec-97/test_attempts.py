"""An accepted replay must not hide an earlier failure of the same round."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest


class AttemptTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.ledger = self.root / "series-21-1.jsonl"
        self.driver = "d" * 64

    def launch(self, i, error=""):
        name = f"series-21-1-{i:03}-fresh-overview"
        folder = self.root / name
        folder.mkdir()
        rec = dict(profile="fresh", scenario="overview", driver_sha256=self.driver,
                   semantic_path_complete=not error, detail=error)
        receipt = folder / "receipt.json"
        receipt.write_text(json.dumps(rec), encoding="utf8")
        return dict(folder=name, attempt_id=name, number=1, side="base", ok=not error,
                    error=error, rejected=[], receipt_sha256=digest(receipt))

    def check(self, attempts, accepted):
        from frame_probe.attempts import audit

        self.ledger.write_text("".join(json.dumps(a) + "\n" for a in attempts), encoding="utf8")
        row = dict(evidence=accepted["folder"] + "/startup.migrate.json",
                   side="base", profile="fresh", scenario="startup.migrate", round=1)
        return audit(self.root, [row], self.driver)

    def test_prior_business_failure_cannot_disappear(self):
        failed = self.launch(1, "wrong sync overview scope")
        success = self.launch(2)
        for attempts in ([failed, success], [success], [failed, success, success],
                         [dict(failed, ok=True, error="", rejected=[["sync.finish", "wrong total"]]), success]):
            with self.assertRaises(ValueError):
                self.check(attempts, success)

    def test_only_documented_observation_interruptions_can_be_retried(self):
        stopped = self.launch(1, "input resumed or foreground unavailable")
        success = self.launch(2)
        result = self.check([stopped, success], success)
        self.assertEqual(result["accepted"], 1)
        self.assertEqual(result["excluded"][0]["attempt_id"], stopped["attempt_id"])
        stopped["error"] = "desktop busy"
        with self.assertRaises(ValueError):
            self.check([stopped, success], success)
