"""Exercise the overlay at its public, isolated-checkout boundary."""

import unittest
from hashlib import sha256
from pathlib import Path
from shutil import copytree
from tempfile import TemporaryDirectory

from probe_app import apply


class AppProbeTest(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        source = Path(__file__).resolve().parents[3] / "desktop/native/src"
        self.src = copytree(source, self.root / "desktop/native/src")

    def test_rendered_page_and_each_row_have_frame_local_identity(self):
        apply(self.root)
        view = (self.src / "workbench/records/view.rs").read_text("utf8")
        loop = view.index("for (index, row) in page.rows.iter().enumerate() {")
        marker = view.index('"records.row.render"')
        self.assertTrue(loop < marker < view.index("widths.row(state, index, row", loop))
        self.assertIn("row.event_key.as_bytes()", view[loop:marker])
        for path, label in (("workbench.rs", "surface.render"),
                            ("workbench/filters.rs", "picker.render")):
            self.assertEqual((self.src / path).read_text("utf8").count(label), 1)

    def test_offline_quota_marker_is_scoped_to_the_empty_result(self):
        apply(self.root)
        text = (self.src / "workbench/quota.rs").read_text(encoding="utf-8")
        anchor = text.index("if report.outputs.is_empty() && report.diagnostics.is_empty() {")
        mark = text.index('gpui::spec97::mark("quota.offline.render")')
        self.assertTrue(anchor < mark < text.index("No credentials found.",anchor))

    def test_timing_stays_on_the_public_calls(self):
        apply(self.root)
        sessions = (self.src / "model/sessions.rs").read_text(encoding="utf-8")
        start = sessions.index('"query.sessions.duration"')
        call = sessions.index("db.ranked_sessions(")
        self.assertLess(start, call)
        self.assertEqual(sessions.count("db.ranked_sessions("), 1)
        self.assertIn("limit: 10,", sessions[call:])
        self.assertIn("TopSessionsSort::Duration", sessions[:call])
        worker = (self.src / "model/worker.rs").read_text(encoding="utf-8")
        self.assertNotIn('"query.', worker)

    def test_bootstrap_and_reads_are_separate_from_cache_reuse(self):
        manifest = apply(self.root)
        points = {event for file in manifest.values() for event in file["points"]}
        self.assertLessEqual(
            {
                "migration.bootstrap",
                "bootstrap.existing",
                "query.summary",
                "query.summary.history",
                "cache.summary.hit",
                "query.trend",
                "query.options.sources",
                "query.options.models",
                "query.options.hosts",
                "query.options.projects",
                "query.records.logs",
                "query.records.summary",
                "query.status.costs",
                "query.status.price",
                "query.activity",
                "query.explorer",
                "query.sync.preflight",
            },
            points,
        )
        model = (self.src / "model.rs").read_text(encoding="utf-8")
        self.assertIn("if _probe.is_none()", model)
        self.assertNotIn(
            "query.",
            model[
                model.index("if let Some(summary) = hit") : model.index("drop(cache);")
            ],
        )
        self.assertEqual(model.count("lock.fenced_store().bootstrap()"), 1)

    def test_missing_or_duplicate_anchors_reject_the_entire_overlay(self):
        page = self.src / "model/records.rs"
        data = page.read_bytes()
        for bad in (
            data.replace(b"dashboard.record_logs(", b"dashboard.another("),
            data + data,
        ):
            page.write_bytes(bad)
            with self.assertRaisesRegex(ValueError, "model/records.rs"):
                apply(self.root)
            self.assertFalse((self.src / ".spec97-originals").exists())
            self.assertNotIn(
                b"gpui::spec97", (self.src / "model/sessions.rs").read_bytes()
            )

    def test_each_reply_keeps_its_own_identity_until_the_state_is_updated(self):
        manifest = apply(self.root)
        for name in (
            "summary",
            "options",
            "trend",
            "sessions",
            "records",
            "status",
            "behavior",
            "usage",
        ):
            files = [
                path
                for path, entry in manifest.items()
                if "request." + name in entry["points"]
            ]
            self.assertEqual(len(files), 1)
            code = (self.root / files[0]).read_text(encoding="utf-8")
            start = code.index('"request.' + name + '"')
            sent = code.index("gpui::spec97::enter(spec97_id)", start)
            result = code.index(".await;", sent)
            returned = code.index("gpui::spec97::enter(spec97_id)", result)
            published = code.index("spec97_response.", returned)
            self.assertNotIn(".await", code[returned:published])
        worker = (self.src / "model/worker.rs").read_text(encoding="utf-8")
        self.assertLess(
            worker.index("gpui::spec97::current()"), worker.index("spawn(move ||")
        )
        self.assertLess(
            worker.index("gpui::spec97::enter("), worker.index("work(&active)")
        )
        flow = (self.src / "workbench.rs").read_text(encoding="utf-8")
        for outcome in ("received", "applied", "error", "discarded"):
            self.assertIn(f'"request.{outcome}"', flow)

    def test_only_message_categories_are_emitted_and_sync_is_not_a_query(self):
        manifest = apply(self.root)
        points = {event for file in manifest.values() for event in file["points"]}
        self.assertLessEqual(
            {
                "input.mouse.down",
                "input.mouse.up",
                "input.key.down",
                "input.key.up",
                "input.char",
                "sync.start",
                "sync.acquired",
                "sync.completed",
                "sync.terminal",
                "sync.failed",
            },
            points,
        )
        platform = (self.src / "platform.rs").read_text(encoding="utf-8")
        body = platform[
            platform.index("let _spec97_input") : platform.index("SAVE_CSV =>")
        ]
        self.assertNotIn("wparam", body)
        self.assertNotIn("lparam", body)
        self.assertIn("0x0201", body)
        self.assertNotIn("0x0200", body)
        status = (self.src / "workbench/status.rs").read_text(encoding="utf-8")
        self.assertLess(
            status.index('"sync.terminal"'), status.index("view.show_page(Load::Sync")
        )
        self.assertNotIn("query.", status)

    def test_repeat_checks_manifest_and_preserves_private_edits(self):
        main = self.src / "main.rs"
        unmodified = main.read_bytes()
        manifest = apply(self.root)
        self.assertEqual(manifest, apply(self.root))
        self.assertEqual(main.read_bytes(), unmodified)
        for name, item in manifest.items():
            self.assertTrue(name.startswith("desktop/native/src/"))
            backup = (
                self.src
                / ".spec97-originals"
                / name.removeprefix("desktop/native/src/")
            )
            self.assertEqual(
                sha256(backup.read_bytes()).hexdigest(), item["original_sha256"]
            )
            self.assertEqual(
                sha256((self.root / name).read_bytes()).hexdigest(),
                item["probed_sha256"],
            )
        page = self.src / "model.rs"
        edited = page.read_bytes() + b"// local edit"
        page.write_bytes(edited)
        with self.assertRaisesRegex(ValueError, "differs"):
            apply(self.root)
        self.assertEqual(page.read_bytes(), edited)

    def test_versioned_sources_cannot_be_patched(self):
        (self.root / ".git").write_bytes(b"worktree")
        with self.assertRaisesRegex(ValueError, "isolated archive"):
            apply(self.root)
        self.assertFalse((self.src / ".spec97-originals").exists())

    def test_reject_linked_sources(self):
        target = self.src / "platform.rs"
        (self.root / "linked").hardlink_to(target)
        with self.assertRaisesRegex(ValueError, "private source copy"):
            apply(self.root)
        self.assertFalse((self.src / ".spec97-originals").exists())


if __name__ == "__main__":
    unittest.main()
