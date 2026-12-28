"""Exercise semantic readback separately from the window timing gate."""

import unittest


class ReadbackTests(unittest.TestCase):
    def test_selected_metric_with_a_loading_placeholder_is_not_usage_content(self):
        from calibrate_frames import usage_ready

        labels = ["指标 · 归因费用 · USD", "分组 · 来源", "正在读取用量…"]
        totals = {"events": 96, "priced": 3, "cost": 0.375}
        self.assertFalse(usage_ready(labels, totals))
        correct = ["总计 · 归因费用 · USD", "$0.375 · 部分计价", "记录 · 已计价 3 / 96"]
        self.assertTrue(usage_ready(labels[:2] + correct, totals))
        self.assertFalse(usage_ready(correct, dict(totals, priced=2)))
        self.assertFalse(usage_ready(correct, dict(totals, cost=0)))

    def test_repeating_the_top_rank_with_new_numbers_is_not_a_valid_wide_list(self):
        from calibrate_frames import sessions_ready

        observed = [
            f"打开会话 {i + 1} · omp · session-{i:04d}-中英文长名称 · 280 Token · 15 分钟 · $0.75 · 部分计价 · 已计价 8/16"
            for i in range(10)
        ]
        repeated = [observed[0].replace("打开会话 1", f"打开会话 {i + 1}") for i in range(10)]
        self.assertTrue(sessions_ready(["会话排行", *observed], observed))
        self.assertFalse(sessions_ready(repeated, observed))
        for mismatch in ("$0.75", "已计价 8/16", "中英文长名称"):
            bad = [observed[0].replace(mismatch, "?"), *observed[1:]]
            with self.subTest(mismatch=mismatch):
                self.assertFalse(sessions_ready(bad, observed))

    def test_member_keys_disambiguate_same_labels_and_reject_prefix_matches(self):
        from calibrate_frames import members_ready

        keys = ["claude:range-fixture:0:1:15", "claude:range-fixture:0:1:14"]
        events = [f"2026-10-05T01:{15 - i}:00Z · {k}" for i, k in enumerate(keys)]
        other = [event + "-1" for event in events]
        self.assertTrue(members_ready(["返回会话排行", *events], keys))
        self.assertFalse(members_ready(other, keys))
        self.assertFalse(members_ready(events[:1], keys))
        self.assertFalse(members_ready(events[::-1], keys))
        self.assertFalse(members_ready(other + events, keys))

    def test_identical_labels_require_member_evidence_for_each_identity(self):
        import json
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from calibrate_frames import session_identity

        labels = [f"打开会话 {i} · claude · Project 1" for i in (1, 2)]
        keys = [["event"], ["event-1"]]
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            proof = session_identity(folder, labels, keys)
            self.assertEqual(proof["status"], "limited")
            self.assertEqual(proof["unresolved_ties"], [[1, 2]])
            for i in (1, 2):
                node = {"name": "2026-10-05T01:15:00Z · " + keys[0][0]}
                path = folder / f"sessions.member.{i}.uia.json"
                path.write_text(json.dumps([node]), encoding="utf8")
            self.assertEqual(session_identity(folder, labels, keys)["status"], "failed")
            node["name"] += "-1"
            path.write_text(json.dumps([node]), encoding="utf8")
            proof = session_identity(folder, labels, keys)
            self.assertEqual(proof["status"], "verified")
            self.assertEqual(proof["member_ranks"], [1, 2])

    def test_rust_projection_checks_exact_ids_despite_matching_counts(self):
        from calibrate_frames import rust_identities

        expected = [["claude:base", 15, 320], ["claude:base-1", 15, 320]]
        rows = [
            {"session_id": key, "active_minutes": minutes, "total_tokens": tokens}
            for key, minutes, tokens in expected
        ]
        self.assertTrue(rust_identities(rows, expected))
        self.assertFalse(rust_identities([rows[0], rows[0]], expected))

    def test_range_switch_starts_from_a_proven_empty_result(self):
        from calibrate_frames import empty_range

        empty = ["7 天", "没有符合筛选条件的记录。"]
        self.assertTrue(empty_range(empty, "3,028"))
        for stale in (["7 天"], [*empty, "全部时间"], [*empty, "3,028"]):
            with self.subTest(stale=stale):
                self.assertFalse(empty_range(stale, "3,028"))
