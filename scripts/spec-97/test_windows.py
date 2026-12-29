import unittest


class WindowOracleTests(unittest.TestCase):
    def test_feedback_does_not_substitute_for_content_and_scale_matters(self):
        from scenarios import windows_for
        expected = {"all": {"events": 96, "sessions": 63, "tokens": 3028, "priced": 3, "cost": 0.375},
                    "facts": {"pages": [["A"], ["B"]], "models": 7, "projects": 5,
                              "needle": "gpt-5", "duration": ["A"], "costs": ["B"]}}
        data = windows_for("edge", expected)
        self.assertIn("feedback_ms", data["records.next"]["metrics"])
        self.assertIn("content_ms", data["records.next"]["metrics"])
        self.assertNotEqual(data["records.next"]["oracle"], data["records.prev"]["oracle"])
        expected["all"]["tokens"] = 3029
        self.assertNotEqual(data["cold.overview"]["oracle"],
                            windows_for("edge", expected)["cold.overview"]["oracle"])

class ReconstructionTests(unittest.TestCase):
    def test_reject_wrong_fixture_before_opening_runtime(self):
        from fixtures import verify
        from pathlib import Path
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as folder:
            directory = Path(folder)
            (directory / "manifest.json").write_text('{"revision":"wrong"}', encoding="utf8")
            with self.assertRaisesRegex(ValueError, "revision"):
                verify(directory)

class SyncTests(unittest.TestCase):
    def test_edge_can_sync_without_replacing_historical_claude(self):
        import json
        from fixtures import kimi_inputs
        from pathlib import Path
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as folder:
            root = Path(folder)
            kimi_inputs(root)
            files = list(root.rglob("wire.jsonl"))
            self.assertEqual(len(files), 64)
            rows = [json.loads(line) for line in files[0].read_bytes().splitlines()]
            self.assertEqual(len({r["time"] for r in rows}), 512)
            self.assertEqual(sum(r["usage"]["inputOther"] + r["usage"]["output"]
                                 for r in rows), 6656)
