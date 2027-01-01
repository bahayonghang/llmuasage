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

    def test_missing_tenth_drill_fails_duration_even_if_all_labels_match(self):
        import json
        import sqlite3
        from contextlib import closing
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from calibrate_frames import readback

        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            path = folder / "llmusage.db"
            with closing(sqlite3.connect(path)) as db, db:
                db.execute("""CREATE TABLE usage_event (
                    source, session_id, session_label, project_label, event_key, event_at,
                    total_tokens, pricing_status, cost_with_cache_usd, model)""")
                db.executemany(
                    """INSERT INTO usage_event VALUES
                    ('claude', ?, NULL, 'Project 1', ?, '2026-10-05T01:00:00Z', 320, 'unpriced', 0, 'M')""",
                    [(str(i), f"event-{i}") for i in range(10)],
                )
            ranking = [[f"claude:{i}", 0, 320] for i in range(10)]
            pages = [[f"event-{i}" for i in reversed(range(10))], []]
            expected = {"all": {}, "facts": {"pages": pages, "duration": ranking}}
            labels = [
                {"name": f"打开会话 {i + 1} · claude · Project 1 · 320 Token · 0 分钟 · 未计价 · 已计价 0/1"}
                for i in range(10)
            ]
            (folder / "sessions.duration.uia.json").write_text(json.dumps(labels), encoding="utf8")
            for i in range(9):
                node = {"name": f"2026-10-05T01:00:00Z · event-{i}"}
                (folder / f"sessions.member.{i + 1}.uia.json").write_text(json.dumps([node]), encoding="utf8")
            result = readback(folder, path, expected)["sessions.duration"]
            self.assertEqual(result["identity"]["status"], "limited")
            self.assertFalse(result["ok"])

    def test_trend_checks_selected_utc_bucket_and_both_rankings(self):
        import sqlite3
        from contextlib import closing

        from calibrate_frames import trend_ready

        start = "2026-11-01 00:00 +00:00"
        end = "2026-12-01 00:00 +00:00"
        labels = [
            "Token 趋势",
            "总量",
            "非缓存输入",
            "输出",
            "33 Token",
            "1 / 1",
            start,
            end,
            start,
            end,
            "Token · 33   非缓存输入 · 23   输出 · 10",
            "来源",
            "筛选来源 · codex",
            "codex",
            "33",
            "模型",
            "筛选模型 · alpha",
            "alpha",
            "33",
        ]
        with closing(sqlite3.connect(":memory:")) as db:
            db.execute(
                "CREATE TABLE usage_event(event_at, source, model, total_tokens, input_tokens, output_tokens)"
            )
            db.execute("INSERT INTO usage_event VALUES('2026-11-14T00:00:00Z', 'codex', 'alpha', 33, 23, 10)")
            self.assertTrue(trend_ready(labels, db))
            self.assertFalse(trend_ready(["Token 趋势", "来源", "模型"], db))
            for index in (4, 5, 9, 10, 14, 17, 18):
                incorrect = labels.copy()
                incorrect[index] = "wrong"
                with self.subTest(label=labels[index]):
                    self.assertFalse(trend_ready(incorrect, db))
            # Two days of records are hourly, with one band for the gap between them.
            db.execute("INSERT INTO usage_event VALUES('2026-11-15T06:30:00Z', 'codex', 'alpha', 50, 7, 0)")
            # A wide chart reads the selected hour between the two ends of its axis.
            hours = ["2026-11-14 00:00 +00:00", "1 / 3", "2026-11-14 00:00 +00:00",
                     "2026-11-14 01:00 +00:00", "2026-11-15 07:00 +00:00"]
            stacked = ["Token 趋势", "自下而上", "缓存及其他", "非缓存输入", "输出", "短横线：无记录",
                       "50 Token", *hours,
                       "Token · 33   缓存及其他 · 0   非缓存输入 · 23   输出 · 10", *labels[11:]]
            stacked[16] = stacked[20] = "83"
            self.assertTrue(trend_ready(stacked, db, current=True))
            self.assertFalse(trend_ready(stacked, db))
            self.assertFalse(trend_ready(stacked, db, current=True, narrow=True))
            narrow = stacked.copy()
            narrow[7:12] = [hours[0], hours[4], *hours[1:4]]
            self.assertTrue(trend_ready(narrow, db, current=True, narrow=True))
            self.assertFalse(trend_ready(narrow, db, current=True))
            # Parts above the recorded total raise the axis and are explained. The total stays.
            db.execute("UPDATE usage_event SET input_tokens=60 WHERE total_tokens=33")
            excess = stacked.copy()
            excess[6] = "70 Token"
            excess[12] = "Token · 33   缓存及其他 · 0   非缓存输入 · 60   输出 · 10   分量超出总量 · 37"
            self.assertFalse(trend_ready(excess, db, current=True))
            excess.insert(6, "1 个时段的输入与输出之和超出记录总量，柱高按两项之和绘制。")
            self.assertTrue(trend_ready(excess, db, current=True))
