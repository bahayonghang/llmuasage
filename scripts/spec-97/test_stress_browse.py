"""Comparator regressions for the single documented #98 baseline failure."""

import json
import os
import subprocess
import sys
import unittest
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

from compare import compare, review_stress_diagnosis
from test_compare import samples, seal

REPO = Path(__file__).resolve().parents[2]
FROZEN = json.loads((REPO / "docs/reports/spec-97/98.json").read_bytes())
ARCHIVE = Path(
    os.environ.get("SPEC97_EVIDENCE", REPO.parent / "llmusage-spec-97-evidence")
)
BROWSE = ("stress", "sync.browse")
FINISH = ("stress", "sync.finish")
HOTSPOT = ("stress", "rust.duration")
CASES = {key: FROZEN["window"]["stress"][key[1]] for key in (BROWSE, FINISH)}


class StressBrowseTests(unittest.TestCase):
    def test_contract_flag_cannot_remove_a_baseline(self):
        rows, cases, hotspot = samples()
        for key in (
            ("stress", "sync.browse"),
            ("main", "sync.browse"),
            ("stress", "sync.finish"),
            ("stress", "rust.duration"),
        ):
            with (
                self.subTest(key=key),
                self.assertRaisesRegex(ValueError, "candidate.only"),
            ):
                contract = {
                    hotspot: cases[hotspot],
                    key: dict(cases[hotspot], candidate_only=True),
                }
                compare(
                    [
                        row
                        for row in rows[:40]
                        if row["side"] == "base" and key != hotspot
                    ],
                    contract,
                    hotspot,
                    paired=False,
                )

    def test_cli_rejects_modified_protocol_before_reading_external_files(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            protocol = deepcopy(FROZEN)
            del protocol["window"]["stress"]["sync.browse"]
            file = root / "edited.json"
            file.write_bytes(json.dumps(protocol).encode())
            output = root / "report.json"
            for flags in ([], ["--stress-diagnosis", str(root)]):
                proc = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        str(Path(__file__).with_name("compare.py")),
                        str(file),
                        str(output),
                        "--scope",
                        "windows",
                        "--windows",
                        str(root / "attempts.jsonl"),
                        *flags,
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(proc.returncode, 0)
                self.assertIn("original #98 protocol", proc.stderr)
                self.assertFalse(output.exists())

    def test_stress_candidate_requires_one_active_sync_and_exact_snapshots(self):
        from compare import check_stress_sync

        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, finish, browse = sync_rows(root, rounds=1)
            check_stress_sync(root, browse, finish)
            for fault in (
                "different receipt",
                "early observation",
                "lighter workload",
                "recovery",
                "wrong history",
                "wrong import",
                "changed snapshot",
                "missing all",
                "earlier failure",
                "old binary",
            ):
                _, finish, browse = sync_rows(root, fault=fault, rounds=1)
                with self.subTest(fault=fault), self.assertRaises(ValueError):
                    check_stress_sync(root, browse, finish)

    def test_arbitrary_diagnosis_is_not_accepted(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "diagnosis").mkdir()
            (root / "diagnosis/summary-final.json").write_text(
                '{"timeouts":12,"version_changes":49}'
            )
            with self.assertRaisesRegex(ValueError, "digest"):
                review_stress_diagnosis(root)


@unittest.skipUnless(
    (ARCHIVE / "diagnosis/summary-final.json").exists(),
    "requires sealed #98 diagnostics",
)
class ArchivedStressTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)

    def compare(
        self, rows, cases=CASES, paired=False, exe=FROZEN["release"]["desktop"]
    ):
        return compare(
            rows,
            cases,
            HOTSPOT,
            paired=paired,
            baseline_exe=exe,
            evidence_root=self.root,
            stress_diagnosis=ARCHIVE,
        )

    def test_baseline_preserves_the_failure_and_requires_finish_samples(self):
        rows = [row for row in sync_rows(self.root) if row["side"] == "base"]
        result = self.compare(rows)["stress"]
        failure = result["sync.browse"]["base"]
        self.assertEqual(failure["status"], "failed")
        self.assertEqual(
            (failure["n"], failure["timeouts"], failure["version_changes"]), (0, 12, 49)
        )
        self.assertNotIn("content_ms", failure)
        self.assertNotIn("candidate", result["sync.browse"])
        self.assertEqual(result["sync.finish"]["base"]["n"], 20)
        with self.assertRaisesRegex(ValueError, "insufficient samples"):
            self.compare(rows[:-1])
        with self.assertRaisesRegex(ValueError, "failed attempt"):
            self.compare(
                rows
                + [dict(rows[0], scenario="sync.browse", ok=False, error="timeout")]
            )

    def test_neither_reduced_contract_nor_changed_binary_can_claim_the_exception(self):
        cases = deepcopy(CASES)
        cases[BROWSE]["reference"]["events"] = 96
        with self.assertRaisesRegex(ValueError, "wrong #98"):
            self.compare([], cases)
        with self.assertRaisesRegex(ValueError, "wrong #98"):
            self.compare([], exe="d" * 64)
        with self.assertRaisesRegex(ValueError, "wrong #98"):
            self.compare([], {BROWSE: CASES[BROWSE]})

    def test_partial_archive_without_raw_records_is_rejected(self):
        summary = Path("diagnosis/summary-final.json")
        (self.root / summary).parent.mkdir()
        (self.root / summary).write_bytes((ARCHIVE / summary).read_bytes())
        with self.assertRaisesRegex(ValueError, "missing or changed"):
            review_stress_diagnosis(self.root)

    def test_candidate_cannot_replace_or_omit_failures_and_missing_displays(self):
        rows = sync_rows(self.root)
        browse = next(r for r in rows if r["scenario"] == "sync.browse")
        for invalid in (
            [row for row in rows if row is not browse],
            [*rows, dict(browse, ok=False, error="timeout")],
            [dict(row, present_source="UIA") if row is browse else row for row in rows],
            [dict(row, oracle="wrong") if row is browse else row for row in rows],
        ):
            with self.assertRaises(ValueError):
                self.compare(invalid, paired=True)

    def test_terminal_recovery_cannot_replace_successful_browsing(self):
        with self.assertRaisesRegex(ValueError, "correct history"):
            self.compare(sync_rows(self.root, fault="recovery"), paired=True)

    def test_only_candidate_has_p95_and_absolute_feedback_limit_still_applies(self):
        rows = sync_rows(self.root)
        result = self.compare(rows, paired=True)["stress"]["sync.browse"]
        self.assertEqual(result["base"]["status"], "failed")
        self.assertEqual(
            result["candidate"],
            {
                "feedback_ms": 100,
                "content_ms": 224,
                "query_ms": 1,
                "layout_paint_ms": 1,
                "present_ms": 1,
                "n": 20,
            },
        )
        with self.assertRaisesRegex(ValueError, "feedback_ms"):
            self.compare(sync_rows(self.root, feedback=101), paired=True)


def sync_rows(root, feedback=100, fault=None, rounds=20):
    rows = []
    for template in samples()[0][40 : 40 + 2 * rounds]:
        for key in (FINISH, BROWSE):
            if key == BROWSE and template["side"] == "base":
                continue
            row = dict(template, scenario=key[1], oracle=CASES[key]["oracle"])
            duration = (
                template["metrics"]["content_ms"] + 200 if key == BROWSE else 3000
            )
            row["metrics"] = dict(
                template["metrics"],
                content_ms=duration,
                feedback_ms=feedback if key == BROWSE else 90,
            )

            seal_sync(root, row, key, fault)
            rows.append(row)
    return rows


def seal_sync(root, row, key, fault):
    def sync(receipt):
        if row["side"] == "base":
            receipt["exe_sha256"] = FROZEN["release"]["desktop"]
        start = receipt["actions"][0]["start_qpc_ns"]
        receipt["scenario"] = "sync"
        receipt["actions"] = [
            {
                "id": "sync." + name,
                "start_qpc_ns": start + posted * 1_000_000,
                "uia_observed_qpc_ns": start + observed * 1_000_000,
                "observed": True,
            }
            for name, posted, observed in [
                ("initial", -100, -50),
                ("start", 0, 100),
                ("browse", 200, 500),
                ("finish", 0, 3100),
                ("readback", 3200, 3300),
                ("all", 3400, 3500),
            ]
        ]

        if fault == "different receipt" and key == BROWSE:
            receipt["actions"][0]["start_qpc_ns"] -= 1
        if fault == "missing all":
            receipt["actions"].pop()
        if fault == "earlier failure":
            receipt["actions"][0]["error"] = "timeout"
        if fault == "old binary":
            receipt["exe_sha256"] = FROZEN["release"]["desktop"]
        if fault == "early observation":
            receipt["actions"][2]["uia_observed_qpc_ns"] = start + 205_000_000

    def capture(raw):
        raw["result"] = CASES[key]["reference"]
        if row["side"] == "base" or fault == "old binary":
            raw["exe_sha256"] = FROZEN["release"]["desktop"]
        if key == BROWSE:
            raw["fixture_manifest_sha256"] = FROZEN["raw_sha256"][
                "98/fixtures/manifest.json"
            ]
            if fault == "lighter workload":
                raw["fixture_manifest_sha256"] = "b" * 64
            snapshots = {
                "sync.initial": [
                    "同步",
                    "全部来源",
                    "2026-01-01 → 2026-11-14",
                    "时区 · UTC",
                    "Token 总量",
                    "3,608,640",
                    "记录",
                    "157,440",
                ],
                "sync.browse": [
                    "取消",
                    "全部来源  ·  2026-01-01 → 2026-11-14  ·  UTC",
                    "3,608,640 Token · 157,440 条记录 · 9,840 个会话",
                ],
                "sync.all": [
                    "再次同步",
                    "全部时间",
                    "时区 · UTC",
                    "Token 总量",
                    "5,708,384",
                    "记录",
                    "263,168",
                ],
            }
            if fault == "recovery":
                snapshots["sync.browse"].append("再次同步")
            if fault == "wrong history":
                snapshots["sync.initial"][-1] = "157,439"
            if fault == "wrong import":
                snapshots["sync.all"][-1] = "263,167"
            raw["uia_sha256"] = {}
            for name, labels in snapshots.items():
                data = json.dumps(
                    [{"name": label, "offscreen": False} for label in labels]
                ).encode()
                (root / row["evidence"]).with_name(name + ".uia.json").write_bytes(data)
                raw["uia_sha256"][name] = sha256(data).hexdigest()
            if fault == "changed snapshot":
                raw["uia_sha256"]["sync.browse"] = "a" * 64
            raw["replay_start_qpc_ns"] += 200_000_000
            for event in raw["events_qpc_ns"]:
                raw["events_qpc_ns"][event] += 200_000_000

    seal(root, row, "paired", change_receipt=sync, change_raw=capture)
