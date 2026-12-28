"""Synthetic comparator fixtures only. No GUI, network or production measurements."""

import json
import subprocess
import sys
import unittest
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory


def seal(root, row, variant="", *, change_receipt=None, change_raw=None, change_trace=None):
    if variant:
        row["evidence"] = f"{variant}/{row['scenario']}-{row['round']}-{row['side']}/event.json"
    path = root / row["evidence"]
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = {k: v for k, v in row.items() if k not in ("metrics", "evidence", "evidence_sha256")}
    ms = row["metrics"]
    second = (row["side"] == "candidate") == (row["round"] % 2 == 1)
    time = row["round"] * 200_000 + int(second) * 100_000
    if row["scenario"] != "idle":
        events = {
            "start": time,
            "layout": time + ms["content_ms"] - 2,
            "paint": time + ms["content_ms"] - 1,
            "content": time + ms["content_ms"],
        }
        if "feedback_ms" in ms:
            events["feedback"] = time + ms["feedback_ms"]
        if "query_ms" in ms:
            events.update(query_start=time + 1, query_end=time + 2)
        if "migration_ms" in ms:
            events.update(migration_start=time + 1, migration_end=time + 2)
        raw["events_qpc_ns"] = {k: v * 1_000_000 for k, v in events.items()}
    receipt = {
        "lane": "foreground",
        "semantic_path_complete": True,
        "profile": row["profile"],
        "clock": "QPC",
        "exe_sha256": ("b" if row["side"] == "base" else "c") * 64,
        "driver_sha256": "d" * 64,
        "launches": [{"pid": 1, "hwnd": 5, "dpi": 96, "initial_client": [1280, 800]}],
        "actions": [
            {
                "id": row["scenario"],
                "start_qpc_ns": time * 1_000_000 - 10,
                "observed": True,
                "uia_observed_qpc_ns": (time + 250) * 1_000_000,
            }
        ],
    }
    if row["scenario"] == "idle":
        receipt["scenario"] = "idle"
        receipt["actions"][0]["id"] = "cold.overview"
        start = time + 12_000
        end = start + 60_000
        receipt["idle"] = dict(
            lane="foreground",
            stable=row["stable"],
            thread=12,
            start_qpc_ns=start * 1_000_000,
            end_qpc_ns=end * 1_000_000,
            recorder_control=True,
            present_source="etw_dxgi",
            **ms,
        )
        ticks = [start - 10, *(start + n for n in range(ms["extra_presents"])), end + 1]
        trace = {
            "source": "etw_dxgi",
            "pid": 1,
            "qpc_hz": 1000,
            "chain_count": 1,
            "start_qpc": time,
            "end_qpc": end + 100,
            "trace_intact": True,
            "target_ended": False,
            "events_lost": 0,
            "buffers_lost": 0,
            "unmatched": 0,
            "unsupported": 0,
            "rejected": 0,
            "stop_result": 0,
            "read_result": 0,
            "close_result": 0,
            "frames": [
                {
                    "start_qpc": t,
                    "end_qpc": t + 1,
                    "tid": 12,
                    "chain": 1,
                    "flags": 0,
                    "sync_interval": 0,
                    "hresult": 0,
                }
                for t in ticks
            ],
        }
        if change_trace:
            change_trace(trace)
        dxgi = json.dumps(trace).encode()
        (path.parent / "dxgi.json").write_bytes(dxgi)
        raw["dxgi_sha256"] = sha256(dxgi).hexdigest()
    raw.update(exe_sha256=receipt["exe_sha256"], replay_start_qpc_ns=receipt["actions"][0]["start_qpc_ns"])
    if change_receipt:
        change_receipt(receipt)
    recorded = json.dumps(receipt).encode()
    (path.parent / "receipt.json").write_bytes(recorded)
    raw.update(result="synthetic", receipt_sha256=sha256(recorded).hexdigest(), pid=1, hwnd=5)
    if change_raw:
        change_raw(raw)
    data = json.dumps(raw).encode()
    path.write_bytes(data)
    row["evidence_sha256"] = sha256(data).hexdigest()


def samples():
    cases = {
        ("stress", "rust.duration"): ["query_ms"],
        ("stress", "records.next"): [
            "feedback_ms",
            "content_ms",
            "query_ms",
            "layout_paint_ms",
            "present_ms",
        ],
        ("main", "cold.overview"): ["content_ms", "query_ms", "layout_paint_ms", "present_ms"],
        ("stress", "idle"): ["idle_s", "extra_presents", "peak_bytes", "cpu_ms"],
    }
    contract = {
        key: {"reference": "synthetic", "oracle": "a" * 64, "metrics": metrics, "candidate_only": False}
        for key, metrics in cases.items()
    }
    rows = []
    for (profile, name), metrics in cases.items():
        for n in range(1, 21):
            for side in ("base", "candidate") if n % 2 else ("candidate", "base"):
                row = {
                    "profile": profile,
                    "scenario": name,
                    "round": n,
                    "side": side,
                    "ok": True,
                    "device": "device",
                    "clock": "QPC",
                    "oracle": "a" * 64,
                    "foreground": True,
                    "unobscured": True,
                    "present_source": "etw_displayed",
                    "lost": 0,
                    "evidence": f"captures/{profile}-{name}-{n}-{side}/event.json",
                }
                row["metrics"] = {key: 1 for key in metrics}
                if "content_ms" in metrics:
                    row["metrics"]["content_ms"] = n + 5
                if "feedback_ms" in metrics:
                    row["metrics"]["feedback_ms"] = n
                if name == "rust.duration":
                    row["metrics"]["query_ms"] = n
                if name == "rust.duration" and side == "candidate":
                    row["metrics"]["query_ms"] *= 0.8
                if name == "idle":
                    row.update(
                        quiet=True,
                        recorder_control=True,
                        present_source="etw_dxgi",
                        stable=[
                            {"second": sec, "offset": sec + 0.01, "private": {"1": x, "2": y}}
                            for sec, (x, y) in enumerate(
                                [(5, 5), (9, 1), (1, 9), (12, 1), (1, 2), (1, 2)], 5
                            )
                        ],
                    )
                    row["metrics"] = {"idle_s": 60, "extra_presents": 1, "peak_bytes": 13, "cpu_ms": 1}
                rows.append(row)
    return rows, contract, ("stress", "rust.duration")


class ComparisonTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.root = Path(folder.name)
        cls.cases = samples()
        for row in cls.cases[0]:
            if not row["scenario"].startswith("rust."):
                seal(cls.root, row)

    def dataset(self):
        return deepcopy(self.cases)

    def check(self, rows, contract, hotspot, **kwargs):
        from compare import compare

        return compare(rows, contract, hotspot, evidence_root=self.root, **kwargs)

    def test_missing_capture_never_counts_as_a_window_sample(self):
        rows, contract, hotspot = self.dataset()
        rows[40]["evidence"] = "NO_SUCH.json"
        with self.assertRaisesRegex(ValueError, "evidence"):
            self.check(rows, contract, hotspot)

    def test_cli_limits_relative_evidence_to_the_sample_directory(self):
        script = Path(__file__).resolve().with_name("compare.py")
        frozen = json.loads((script.parents[2] / "docs/reports/spec-97/98.json").read_bytes())
        rows, contract, _ = self.dataset()
        rows = rows[40:80]
        frozen["window"] = {"stress": {"records.next": contract["stress", "records.next"]}}
        frozen["release"]["desktop"] = "b" * 64
        manifest = self.root / "protocol.json"
        manifest.write_text(json.dumps(frozen), encoding="utf8")
        inputs = self.root / "scenarios.jsonl"
        output = self.root / "summary.json"

        def run(destination, *options):
            inputs.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf8")
            return subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(script),
                    str(manifest),
                    str(destination),
                    *options,
                    "--windows",
                    str(inputs),
                ],
                capture_output=True,
                text=True,
                check=False,
            )

        result = run(output, "--scope", "windows")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            json.loads(output.read_bytes())["windows"]["stress"]["records.next"]["base"]["n"], 20
        )
        rust = self.root / "synthetic-rust.jsonl"
        with rust.open("w", encoding="utf8") as file:
            for profile, reads in frozen["oracles"].items():
                for name, oracle in reads.items():
                    for sample in self.cases[0][:40]:
                        file.write(
                            json.dumps(
                                dict(sample, device="other", profile=profile, scenario=name, oracle=oracle)
                            )
                            + "\n"
                        )
        mixed = self.root / "mixed.json"
        self.assertIn("Rust/window device mismatch", run(mixed, "--rust", str(rust)).stderr)
        self.assertFalse(mixed.exists())
        path = rows[0]["evidence"]
        for bad in [
            "NO_SUCH.json",
            "../" + self.root.name + "/" + path,
            str(self.root / path),
            "C:dessert.json",
            "/root.json",
            "NUL.json",
            "data:ads.json",
        ]:
            rows[0]["evidence"] = bad
            with self.subTest(name=bad):
                destination = self.root / "unexpected.json"
                self.assertNotEqual(run(destination, "--scope", "windows").returncode, 0)
                self.assertFalse(destination.exists())

    def test_same_action_may_not_count_twice_even_when_resealed(self):
        rows, contract, hotspot = self.dataset()
        rows[41].update(evidence=rows[40]["evidence"], evidence_sha256=rows[40]["evidence_sha256"])
        with self.assertRaisesRegex(ValueError, "reused"):
            self.check(rows, contract, hotspot)

        rows, contract, hotspot = self.dataset()
        prior = json.loads((self.root / rows[40]["evidence"]).read_bytes())
        seal(
            self.root,
            rows[41],
            "replayed",
            change_raw=lambda raw: raw.update(events_qpc_ns=prior["events_qpc_ns"]),
        )
        with self.assertRaises(ValueError):
            self.check(rows, contract, hotspot)

    def test_valid_capture_cannot_certify_invented_durations(self):
        rows, contract, hotspot = self.dataset()
        row = rows[40]
        original = row["metrics"]
        for bad in [
            dict.fromkeys(original, 0),
            dict(original, present_ms=0.01),
            dict(original, layout_paint_ms=100),
            dict(original, feedback_ms=0.1),
        ]:
            row["metrics"] = bad
            with self.subTest(metrics=bad), self.assertRaisesRegex(ValueError, "timing"):
                self.check(rows, contract, hotspot)

    def test_window_needs_matching_successful_foreground_replay(self):
        for change in [
            lambda r: r.update(lane="private-desktop"),
            lambda r: r.update(error="timeout"),
            lambda r: r.update(semantic_path_complete=False),
            lambda r: r.update(profile="main"),
            lambda r: r["actions"][0].update(start_qpc_ns=1),
            lambda r: r.update(driver_sha256="e" * 64),
            lambda r: r.update(exe_sha256="c" * 64),
            lambda r: r["launches"][0].update(hwnd=99),
            lambda r: r["actions"][0].update(id="records.prev"),
            lambda r: r["actions"][0].update(start_qpc_ns=2**62),
            lambda r: r["actions"][0].update(observed=False),
        ]:
            rows, contract, hotspot = self.dataset()
            seal(self.root, rows[40], "invalid", change_receipt=change)
            with self.subTest(change=change.__code__.co_firstlineno), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)

    def test_idle_requires_raw_dxgi_and_memory_from_the_same_interval(self):
        for change in [
            lambda r: r["metrics"].update(extra_presents=0),
            lambda r: r["metrics"].update(cpu_ms=0),
            lambda r: r["stable"][0]["private"].update({"1": 6}),
        ]:
            rows, contract, hotspot = self.dataset()
            change(rows[120])
            with self.subTest(change=change.__code__.co_firstlineno), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)

    def test_idle_recounts_ordered_dxgi_events_and_rejects_incomplete_controls(self):
        for change in [
            lambda t: t.update(events_lost=1),
            lambda t: t["frames"].pop(),
            lambda t: t["frames"].pop(1),
            lambda t: t["frames"].reverse(),
            lambda t: t["frames"][1].update(end_qpc=1),
        ]:
            rows, contract, hotspot = self.dataset()
            seal(self.root, rows[120], "invalid", change_trace=change)
            with self.subTest(change=change.__code__.co_firstlineno), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)

    def test_raw_measurements_must_come_from_the_right_case_and_display(self):
        for change in [
            lambda r: r.update(side="candidate"),
            lambda r: r.update(round=True),
            lambda r: r.update(foreground=1),
            lambda r: r.update(profile="edge"),
            lambda r: r.update(oracle="f" * 64),
            lambda r: r.update(result="wrong result"),
            lambda r: r.update(receipt_sha256="a" * 64),
            lambda r: r["events_qpc_ns"].update(query_start=1, query_end=1_000_001),
        ]:
            rows, contract, hotspot = self.dataset()
            seal(self.root, rows[40], "invalid", change_raw=change)
            with self.subTest(change=change.__code__.co_firstlineno), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)
        rows, contract, hotspot = self.dataset()
        rows[40]["present_source"] = "client_pixels"
        seal(self.root, rows[40], "invalid")
        with self.assertRaises(ValueError):
            self.check(rows, contract, hotspot)

    def test_first_migration_uses_its_own_events(self):
        rows = self.dataset()[0][80:120]
        for row in rows:
            row.update(profile="fresh", scenario="startup.migrate")
            row["metrics"]["migration_ms"] = row["metrics"].pop("query_ms")
            seal(self.root, row, "migration")
        case = {
            "metrics": list(rows[0]["metrics"]),
            "reference": "synthetic",
            "oracle": "a" * 64,
            "candidate_only": False,
        }
        result = self.check(rows, {("fresh", "startup.migrate"): case}, None)
        self.assertEqual(result["fresh"]["startup.migrate"]["base"]["migration_ms"], 1)

    def test_accepts_all_pairs_with_exact_nearest_rank_and_tree_median(self):
        result = self.check(*self.dataset())
        self.assertEqual(result["stress"]["rust.duration"]["base"]["query_ms"], 19)
        self.assertEqual(result["stress"]["idle"]["candidate"]["private_bytes"], 10)

    def test_single_failing_metric_always_blocks_delivery(self):

        def regress(name, key, value):
            rows, contract, hotspot = self.dataset()
            for row in rows:
                if row["side"] == "candidate" and row["scenario"] == name:
                    row["metrics"][key] = value
                    if key == "feedback_ms":
                        row["metrics"]["content_ms"] = value + 5
                    if not name.startswith("rust."):
                        seal(self.root, row, "regress-" + key)
            with self.subTest(name=name, key=key), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)

        regress("rust.duration", "query_ms", 17)  # Smaller improvement than 15%.
        regress("records.next", "content_ms", 30)
        regress("records.next", "feedback_ms", 101)
        regress("cold.overview", "content_ms", 30)
        regress("idle", "extra_presents", 2)
        rows, contract, hotspot = self.dataset()
        for row in rows:
            if row["side"] == "candidate" and row["scenario"] == "idle":
                for point in row["stable"]:
                    point["private"]["1"] += 1
                row["metrics"]["peak_bytes"] += 1
                seal(self.root, row, "growth")
        with self.assertRaises(ValueError):
            self.check(rows, contract, hotspot)

    def test_failures_and_incomplete_or_unpaired_data_cannot_be_dropped(self):
        for broken in [
            lambda rs: rs.pop(),
            lambda rs: rs.append(dict(rs[-1])),
            lambda rs: rs[2].update(ok=False, error="timeout"),
            lambda rs: rs[0].update(oracle="wrong"),
            lambda rs: rs[40].pop("present_source"),
            lambda rs: rs[40].update(present_source="UIA"),
            lambda rs: rs[40].update(unobscured=False),
            lambda rs: rs[40].update(device="another PC"),
            lambda rs: rs[40]["metrics"].pop("present_ms"),
            lambda rs: rs[40]["metrics"].update(present_ms=float("nan")),
            lambda rs: rs[40]["metrics"].update(feedback_ms=-1),
            lambda rs: rs[-1].update(quiet=False),
            lambda rs: rs[-1]["stable"].pop(),
            lambda rs: rs[-1].update(lost=1),
            lambda rs: rs.reverse(),
            lambda rs: rs.clear(),
        ]:
            rows, contract, hotspot = self.dataset()
            broken(rows)
            with self.subTest(change=broken.__code__.co_firstlineno), self.assertRaises(ValueError):
                self.check(rows, contract, hotspot)

    def test_candidate_only_absolute_feedback_and_fail_closed_baseline(self):
        rows, contract, hotspot = self.dataset()
        contract[("stress", "settings.open")] = {
            "metrics": ["feedback_ms", "content_ms", "layout_paint_ms", "present_ms"],
            "oracle": "a" * 64,
            "reference": "synthetic",
            "candidate_only": True,
        }
        extra = [
            dict(
                row,
                scenario="settings.open",
                metrics={"feedback_ms": 99, "content_ms": 180, "layout_paint_ms": 1, "present_ms": 1},
            )
            for row in rows
            if row["scenario"] == "records.next" and row["side"] == "candidate"
        ]
        for row in extra:
            seal(self.root, row, "settings")
        comparison = self.check(rows + extra, contract, hotspot)
        self.assertNotIn("base", comparison["stress"]["settings.open"])
        for row in extra:
            row["metrics"]["feedback_ms"] = 101
            seal(self.root, row, "slow-settings")
        with self.assertRaises(ValueError):
            self.check(rows + extra, contract, hotspot)
        baseline = [row for row in rows if row["side"] == "base"]
        self.assertIn("stress", self.check(baseline, contract, hotspot, paired=False))
        baseline.pop()
        with self.assertRaises(ValueError):
            self.check(baseline, contract, hotspot, paired=False)

    def test_slowest_eligible_stress_read_wins_even_if_another_group_is_slower(self):
        from compare import slowest
        from scenarios import ELIGIBLE

        stress = {name: {"base": {"query_ms": n}} for n, name in enumerate(ELIGIBLE)}
        stress["rust.options"] = {"base": {"query_ms": 10000}}
        matrix = {"stress": stress, "edge": {"rust.models": {"base": {"query_ms": 50000}}}}
        self.assertEqual(slowest(matrix), ("stress", "rust.explorer"))
