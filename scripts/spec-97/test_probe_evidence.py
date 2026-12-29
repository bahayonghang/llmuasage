"""Exercise explicit measurement builds independently of foreground runs."""

import json
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from test_compare import samples, seal
from test_stress_browse import ARCHIVE, FROZEN
from window_evidence import Evidence

BASE = ARCHIVE / "probes/b06"


@unittest.skipUnless((BASE / "release.json").exists(), "requires sealed b06 archive")
class ProbeBuildTests(unittest.TestCase):
    def test_terminal_path_only_recognizes_the_measured_baseline(self):
        # An existing destination must stop execution before launching any process.
        with TemporaryDirectory() as tmp:
            for exe, reason in [
                (BASE / "llmusage-native.exe", "FileExistsError"),
                (ARCHIVE / "baseline/llmusage-native.exe", "terminal-only diagnosis"),
            ]:
                result = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        Path(__file__).with_name("frames.py"),
                        "--out",
                        tmp,
                        "--profile",
                        "stress",
                        "--scenario",
                        "sync",
                        "--fixtures",
                        tmp,
                        "--foreground",
                        "--measure",
                        "--baseline-terminal",
                        "--exe",
                        exe,
                        "--presentmon",
                        tmp,
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(reason, result.stderr)

    def test_cli_rejects_incomplete_measurement_pairs_before_samples(self):
        from compare import FROZEN as protocol

        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = root / "result.json"
            rows = root / "attempts.jsonl"
            rows.touch()
            for flags, reason in [
                (["--candidate-probe", BASE], "requires --base-probe"),
                (["--base-probe", BASE], "candidate probe arguments"),
                (["--base-probe", BASE, "--baseline-only"], "missing samples"),
            ]:
                with self.subTest(reason=reason):
                    proc = subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            Path(__file__).with_name("compare.py"),
                            protocol,
                            output,
                            "--scope",
                            "windows",
                            "--stress-diagnosis",
                            ARCHIVE,
                            "--windows",
                            rows,
                            *flags,
                        ],
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertIn(reason, proc.stderr)
                    self.assertFalse(output.exists())

    def test_archived_baseline_locks_original_and_measurement_builds_separately(self):
        from compare import verify_probes

        result = verify_probes(ARCHIVE, False, BASE)
        self.assertEqual(result["base"]["idle"], FROZEN["release"]["desktop"])
        self.assertEqual(
            result["base"]["measured"],
            "60bce8bc11d2b89f3ed7a5ee0e9c89aef8953c0173326e60f79c4d13e6a1d9f8",
        )
        self.assertNotIn("candidate", result)

    def test_matching_hash_does_not_turn_a_probe_into_the_original(self):
        from compare import verify_binary
        from fixtures import digest

        for file, measured in [
            (BASE / "llmusage-native.exe", False),
            (ARCHIVE / "baseline/llmusage-native.exe", True),
            (BASE / "release.json", False),
        ]:
            with self.subTest(file=file), self.assertRaises(ValueError):
                verify_binary(file, digest(file), measured)

    def test_changed_sources_or_probe_points_disagree_with_the_real_overlay(self):
        from compare import verify_sources

        for field, value in [
            ("points", ["query.options.sources"] * 9),
            ("count", 11),
            ("original_sha256", "c" * 64),
            ("probed_sha256", "d" * 64),
        ]:
            records = json.loads((BASE / "inputs.json").read_bytes())
            records["api"]["desktop/native/src/model.rs"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                verify_sources(BASE, records)

    def test_earlier_probe_is_not_interchangeable_with_this_archive(self):
        from compare import verify_probes

        earlier = ARCHIVE / "probes/b05"
        if not (earlier / "release.json").exists():
            self.skipTest("requires earlier measurement archive")
        with self.assertRaisesRegex(ValueError, "wrong evidence digest"):
            verify_probes(ARCHIVE, False, earlier)

    def test_paired_requires_a_distinct_sealed_candidate(self):
        from compare import verify_probes

        with self.assertRaisesRegex(ValueError, "candidate"):
            verify_probes(ARCHIVE, True, BASE)
        with self.assertRaisesRegex(ValueError, "candidate"):
            verify_probes(
                ARCHIVE,
                True,
                BASE,
                candidate_probe=BASE,
                candidate_revision=FROZEN["revision"],
                candidate_release=ARCHIVE / "baseline/llmusage-native.exe",
                candidate_sha256=FROZEN["release"]["desktop"],
                candidate_probe_seal="a" * 64,
            )


class BuildSelectionTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.builds = {
            "driver": "d" * 64,
            "base": {"idle": "b" * 64, "measured": "1" * 64},
            "candidate": {"idle": "c" * 64, "measured": "2" * 64},
        }

    def replay(self, side, scenario, exe, instrumented, driver="d" * 64, strict=False):
        rows, cases, _ = samples()
        row = next(r for r in rows if r["side"] == side and r["scenario"] == scenario)
        if scenario != "idle":
            row["present_source"] = "presentmon_displayed"
        seal(
            self.root,
            row,
            change_receipt=lambda r: r.update(
                exe_sha256=exe, instrumented=instrumented, driver_sha256=driver
            ),
            change_raw=lambda r: r.update(exe_sha256=exe),
        )
        evidence = Evidence(self.root, "b" * 64, None if strict else self.builds)
        evidence.check(row, cases[(row["profile"], scenario)])

    def test_comparison_entry_does_not_trust_caller_supplied_build_ids(self):
        from compare import compare
        from test_stress_browse import CASES, HOTSPOT

        with self.assertRaisesRegex(ValueError, "probe archive"):
            compare(
                [],
                CASES,
                HOTSPOT,
                paired=False,
                evidence_root=self.root,
                stress_diagnosis=ARCHIVE,
                baseline_exe=FROZEN["release"]["desktop"],
                probes=self.builds,
            )

    def test_idle_needs_unmodified_builds_and_both_sides_need_the_same_driver(self):
        for side in ("base", "candidate"):
            original = self.builds[side]["idle"]
            with self.assertRaisesRegex(ValueError, "snapshot"):
                self.replay(side, "idle", original, False)
            for exe, enabled, driver in [
                (original, True, "d" * 64),
                (self.builds[side]["measured"], False, "d" * 64),
                (original, False, "e" * 64),
            ]:
                with (
                    self.subTest(side=side, enabled=enabled, exe=exe),
                    self.assertRaisesRegex(ValueError, "measurement mode|replay driver|replay build"),
                ):
                    self.replay(side, "idle", exe, enabled, driver)

    def test_resealed_row_does_not_replace_the_actual_display(self):
        from fixtures import digest
        from frame_probe.timing import PM

        rows, cases, _ = samples()
        row = next(r for r in rows if r["scenario"] == "records.next")
        row["present_source"] = "presentmon_displayed"
        row["metrics"]["feedback_ms"] = 6
        key = row["profile"], row["scenario"]
        folder = (self.root / row["evidence"]).parent
        trace = folder / "sandbox/user/.llmusage/spec97.tsv"
        trace.parent.mkdir(parents=True)
        cases[key]["reference"] = ["synthetic"]
        # 10 MHz QPC. Request 5 finishes before the first draw displaying the result.
        trace.write_text(
            """qpc 10000000 1 0
1999999000 7 0 0 process.main point 0 0 0 0
2000000000 7 4 0 input.mouse.up point 0 0 0 0
2000000100 7 4 0 request.dispatch begin 0 0 0 0
2000000110 7 5 0 request.records point 0 0 0 0
2000000110 7 4 0 request.dispatch end 0 0 0 0
2000010000 8 5 0 query.records.logs begin 0 0 0 0
2000020000 8 5 0 query.records.logs end 0 0 0 0
2000030000 7 5 0 request.applied point 0 0 0 0
2000040000 7 0 1 layout.begin point 0 0 0 0
2000040100 7 0 1 surface.render point 2 0 0 0
2000040200 7 0 1 records.row.render point 0 9 5107893566226572152 1
2000041000 7 0 1 paint.begin point 0 0 0 0
2000050000 7 0 1 paint.end point 0 0 0 0
2000050100 7 0 1 renderer.draw point 0 0 0 0
2000050200 7 0 1 dxgi.submit point 0 0 0 0
2000050400 7 0 1 dxgi.return point 0 0 0 0
2000050500 7 0 1 dxgi.id point 1 0 0 0
2000080000 7 0 1 process.exit point 0 0 0 0
complete 18""".replace(" ", "\t"),
            "utf8",
        )
        meta = {
            "pid": 1,
            "recorder_sha256": PM,
            "pm_exit": 0,
            "prelaunch_ns": 100,
            "resumed_ns": 300,
            "clock": {"start_qpc_ns": 200, "samples": [[5, 200], [6, 201], [7, 202]]},
        }
        (folder / "pm.json").write_text(json.dumps(meta), "utf8")
        (folder / "pm.log").touch()
        exe = self.builds["base"]["measured"]
        for delay in ("0.97", "1.97"):
            (folder / "pm.csv").write_text(
                "ProcessID,Runtime,SwapChainAddress,QPCTime,msInPresentAPI,Dropped,msUntilDisplayed\n"
                f"1,DXGI,0xBEEF,2000050300,0.001,0,{delay}\n",
                "utf8",
            )
            files = {file.name: digest(file) for file in folder.glob("pm.*")}
            seal(
                self.root,
                row,
                change_receipt=lambda r: r.update(
                    exe_sha256=exe,
                    instrumented=True,
                    trace_sha256=digest(trace),
                    visibility={"begin_ns": 100, "end_ns": 200008000000, "checks": 6},
                    foreground_check={"unobscured": True},
                ),
                change_raw=lambda r, hashes=files: r.update(
                    exe_sha256=exe, capture_sha256=hashes, result=["synthetic"]
                ),
            )
            evidence = Evidence(self.root, "b" * 64, self.builds)
            if delay == "0.97":
                # Presentation can be correct while all UIA archives are missing.
                from frame_probe.timing import verify_sample

                raw = json.loads((self.root / row["evidence"]).read_bytes())
                verify_sample(folder, raw, json.loads((folder / "receipt.json").read_bytes()))
                with self.assertRaisesRegex(ValueError, "snapshot"):
                    evidence.check(row, cases[key])
            else:
                with self.assertRaisesRegex(ValueError, "display endpoints"):
                    evidence.check(row, cases[key])

    def test_timed_samples_need_the_matching_probe_and_the_actual_trace(self):
        for side in ("base", "candidate"):
            measured = self.builds[side]["measured"]
            with self.assertRaisesRegex(ValueError, "missing evidence"):
                self.replay(side, "records.next", measured, True)
            for exe, enabled, strict in [
                (self.builds[side]["idle"], False, False),
                (self.builds[side]["idle"], True, False),
                (measured, False, False),
                (measured, True, True),
                ("c" * 64, True, False),
            ]:
                with (
                    self.subTest(side=side, enabled=enabled, exe=exe),
                    self.assertRaises(ValueError),
                ):
                    self.replay(side, "records.next", exe, enabled, strict=strict)
