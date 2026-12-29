"""Verify the visible, archived sync results independently of frame timings."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from fixtures import digest
from frame_probe.emit import confirmed
from test_stress_browse import ARCHIVE, FROZEN

SCOPE = "2026-01-01 → 2026-11-14"
HISTORY = f"全部来源  ·  {SCOPE}  ·  UTC"
TOTAL = "360,864 Token · 15,744 条记录 · 984 个会话"


def replay(folder):
    initial = [
        "全部来源",
        SCOPE,
        "时区 · UTC",
        "Token 总量",
        "360,864",
        "记录",
        "15,744",
    ]
    steps = {
        "sync.initial": ["同步", *initial],
        "sync.start": ["取消", *initial],
        "sync.browse": ["取消", HISTORY, TOTAL],
        "sync.finish": ["再次同步", HISTORY, TOTAL],
        "sync.readback": ["再次同步", *initial],
        "sync.all": [
            "再次同步",
            "全部来源",
            "全部时间",
            "时区 · UTC",
            "Token 总量",
            "954,224",
            "记录",
            "55,808",
        ],
    }
    for name, labels in steps.items():
        nodes = [{"name": text, "offscreen": False} for text in labels]
        (folder / (name + ".uia.json")).write_bytes(json.dumps(nodes).encode())
    return {
        "profile": "main",
        "scenario": "sync",
        "actions": [
            {
                "id": name,
                "observed": True,
                "start_qpc_ns": 11 if name == "sync.finish" else i * 10 + 1,
                "uia_observed_qpc_ns": i * 10 + 9,
            }
            for i, name in enumerate(steps)
        ],
    }


class SyncReadbackTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.receipt = replay(self.folder)

    def confirm(self, name="sync.browse"):
        cases = FROZEN["window"]["main"]
        expected = {
            "before_sync": cases["sync.browse"]["reference"],
            "all": cases["cold.overview"]["reference"],
        }
        sample = {
            "scenario": name,
            "profile": "main",
            "side": "candidate",
            "fixture_manifest_sha256": FROZEN["raw_sha256"][
                "98/fixtures/manifest.json"
            ],
            "uia_sha256": {
                p.name[:-9]: digest(p) for p in self.folder.glob("*.uia.json")
            },
        }
        return confirmed(
            self.folder, self.receipt, sample, expected, {}, cases[name]["reference"]
        )

    def test_same_round_must_not_mix_two_successful_imports(self):
        from compare import check_sync_pairs

        def row(replay, side="base"):
            return {"round": 1, "side": side, "evidence": replay + "/sample.json"}

        pairs = {
            ("edge", "sync.browse"): [row("a")],
            ("edge", "sync.finish"): [row("a")],
        }
        check_sync_pairs(pairs)
        for bad in ([row("b")], [], [row("a", "candidate")]):
            pairs["edge", "sync.finish"] = bad
            with self.assertRaisesRegex(ValueError, "unmatched sync"):
                check_sync_pairs(pairs)

    def test_browse_requires_exact_visible_history_while_busy(self):
        self.confirm()
        path = self.folder / "sync.browse.uia.json"
        original = path.read_bytes()
        for index, changes in [
            (0, {"offscreen": True}),
            (1, {"name": HISTORY.replace("2026-01", "2026-02")}),
            (1, {"name": HISTORY.replace("全部来源", "Claude")}),
            (1, {"name": HISTORY.replace("UTC", "本地")}),
            (2, {"offscreen": True}),
            (2, {"name": "1" + TOTAL}),
            (2, {"name": TOTAL.replace("15,744", "115,744")}),
        ]:
            nodes = json.loads(original)
            nodes[index].update(changes)
            path.write_bytes(json.dumps(nodes).encode())
            with (
                self.subTest(index=index, changes=changes),
                self.assertRaises(ValueError),
            ):
                self.confirm()

    def test_finish_checks_visible_scoped_totals_by_label(self):
        self.confirm("sync.finish")
        for name, index, changes in [
            ("initial", 2, {"name": "全部时间"}),
            ("initial", 7, {"name": "15,745"}),
            ("start", 0, {"offscreen": True}),
            ("finish", 0, {"offscreen": True}),
            ("readback", 3, {"name": "时区 · 本地"}),
            ("all", 1, {"name": "Claude"}),
            ("all", 2, {"name": SCOPE}),
            ("all", 5, {"offscreen": True}),
            ("all", 6, {"name": "会话"}),
        ]:
            path = self.folder / f"sync.{name}.uia.json"
            original = path.read_bytes()
            nodes = json.loads(original)
            nodes[index].update(changes)
            path.write_bytes(json.dumps(nodes).encode())
            with self.subTest(name=name, index=index), self.assertRaises(ValueError):
                self.confirm("sync.finish")
            path.write_bytes(original)

    def test_archived_browse_fails_offline_after_snapshot_replacement(self):
        from window_evidence import Evidence

        source = ARCHIVE / "frames/m01-002-main-sync"
        if not (source / "check-attempt.jsonl").exists():
            self.skipTest("requires archived m01 replay")
        row = json.loads((source / "check-attempt.jsonl").read_bytes().splitlines()[0])
        case = FROZEN["window"]["main"]["sync.browse"]
        folder = self.folder / source.name
        trace = "sandbox/user/.llmusage/spec97.tsv"
        (folder / trace).parent.mkdir(parents=True)
        for filename in [
            "receipt.json",
            "sync.browse.json",
            trace,
            "pm.csv",
            "pm.log",
            "pm.json",
            *(f.name for f in source.glob("*.uia.json")),
        ]:
            (folder / filename).write_bytes((source / filename).read_bytes())
        receipt = json.loads((folder / "receipt.json").read_bytes())
        probes = {
            "driver": receipt["driver_sha256"],
            "base": {"measured": receipt["exe_sha256"]},
        }
        # The archived b04 run predates the per-frame surface marker. Its UIA
        # snapshot is correct, but the full display proof must be rejected.
        from frame_probe.sync_readback import observed_sync

        raw = json.loads((folder / "sync.browse.json").read_bytes())
        self.assertEqual(observed_sync(folder, receipt, raw), case["reference"])
        with self.assertRaisesRegex(ValueError, "missing or ambiguous surface"):
            Evidence(self.folder, None, probes).check(row, case)
        path = folder / "sync.browse.uia.json"
        path.write_bytes(path.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "snapshot digest"):
            Evidence(self.folder, None, probes).check(row, case)
        nodes = json.loads(path.read_bytes())
        next(n for n in nodes if n["name"] == HISTORY)["offscreen"] = True
        path.write_bytes(json.dumps(nodes).encode())
        sample = folder / "sync.browse.json"
        raw = json.loads(sample.read_bytes())
        raw["uia_sha256"]["sync.browse"] = digest(path)
        sample.write_bytes(json.dumps(raw).encode())
        row["evidence_sha256"] = digest(sample)
        with self.assertRaisesRegex(ValueError, "historical scope"):
            Evidence(self.folder, None, probes).check(row, case)

    def test_wrong_seal_or_missing_snapshot_cannot_be_replaced_by_summary(self):
        from frame_probe.sync_readback import observed_sync

        raw = {
            "profile": "main",
            "scenario": "sync.finish",
            "side": "base",
            "fixture_manifest_sha256": FROZEN["raw_sha256"][
                "98/fixtures/manifest.json"
            ],
            "uia_sha256": {
                p.name[:-9]: digest(p) for p in self.folder.glob("*.uia.json")
            },
        }
        result = observed_sync(self.folder, self.receipt, raw)
        self.assertEqual(result, {"events_added": 32768, "tokens_added": 425984})
        with self.assertRaises(ValueError):
            observed_sync(
                self.folder, self.receipt, dict(raw, fixture_manifest_sha256="f" * 64)
            )
        for step in raw["uia_sha256"]:
            seals = raw["uia_sha256"].copy()
            del seals[step]
            with self.subTest(step=step), self.assertRaises(ValueError):
                observed_sync(self.folder, self.receipt, dict(raw, uia_sha256=seals))

    def test_archived_stress_timeout_certifies_only_the_old_terminal(self):
        from frame_probe.sync_readback import observed_sync

        folder = ARCHIVE / "frames/m01-004-stress-sync"
        if not (folder / "sync.finish.json").exists():
            self.skipTest("requires archived m01 stress replay")
        raw = json.loads((folder / "sync.finish.json").read_bytes())
        receipt = json.loads((folder / "receipt.json").read_bytes())
        result = observed_sync(folder, receipt, raw)
        self.assertEqual(result, {"events_added": 32768, "tokens_added": 425984})
        for change in (
            {"scenario": "sync.browse"},
            {"side": "candidate"},
            {"profile": "main"},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                observed_sync(folder, receipt, dict(raw, **change))
