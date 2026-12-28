import unittest


def samples():
    cases = {
        ("stress", "rust.duration"): ["query_ms"],
        ("stress", "records.next"): ["feedback_ms", "content_ms", "layout_paint_ms", "present_ms"],
        ("main", "cold.overview"): ["content_ms"],
        ("stress", "idle"): ["idle_s", "extra_presents", "peak_bytes", "cpu_ms"],
    }
    contract = {key: {"oracle": "a" * 64, "metrics": metrics, "candidate_only": False}
                for key, metrics in cases.items()}
    rows = []
    for (profile, name), metrics in cases.items():
        for n in range(1, 21):
            for side in (("base", "candidate") if n % 2 else ("candidate", "base")):
                row = dict(profile=profile, scenario=name, round=n, side=side, ok=True,
                           device="device", clock="QPC", oracle="a" * 64, foreground=True,
                           unobscured=True, present_source="etw_displayed", lost=0,
                           evidence=f"captures/{n}.json")
                row["metrics"] = {key: n for key in metrics}
                if name == "rust.duration" and side == "candidate":
                    row["metrics"]["query_ms"] *= 0.8
                if name == "idle":
                    row.update(quiet=True, recorder_control=True,
                               stable=[{"second": sec, "private": {"1": x, "2": y}}
                                       for sec, (x, y) in enumerate(
                                           [(5, 5), (9, 1), (1, 9), (12, 1), (1, 2), (1, 2)], 5)])
                    row["metrics"] = dict(idle_s=60, extra_presents=1, peak_bytes=13, cpu_ms=1)
                rows.append(row)
    return rows, contract, ("stress", "rust.duration")


class ComparisonTests(unittest.TestCase):
    def test_accepts_all_pairs_with_exact_nearest_rank_and_tree_median(self):
        from compare import compare
        result = compare(*samples())
        self.assertEqual(result["stress"]["rust.duration"]["base"]["query_ms"], 19)
        self.assertEqual(result["stress"]["idle"]["candidate"]["private_bytes"], 10)

    def test_single_failing_metric_always_blocks_delivery(self):
        from compare import compare

        def regress(name, key, value):
            rows, contract, hotspot = samples()
            for row in rows:
                if row["side"] == "candidate" and row["scenario"] == name:
                    row["metrics"][key] = value
            with self.subTest(name=name, key=key), self.assertRaises(ValueError):
                compare(rows, contract, hotspot)

        regress("rust.duration", "query_ms", 17)  # Smaller improvement than 15%.
        regress("records.next", "content_ms", 25)
        regress("records.next", "feedback_ms", 101)
        regress("cold.overview", "content_ms", 25)
        regress("idle", "extra_presents", 2)
        rows, contract, hotspot = samples()
        for row in rows:
            if row["side"] == "candidate" and row["scenario"] == "idle":
                for point in row["stable"]:
                    point["private"]["1"] += 1
                row["metrics"]["peak_bytes"] += 1
        with self.assertRaises(ValueError):
            compare(rows, contract, hotspot)

    def test_failures_and_incomplete_or_unpaired_data_cannot_be_dropped(self):
        from compare import compare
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
            rows, contract, hotspot = samples()
            broken(rows)
            with self.subTest(change=broken.__code__.co_firstlineno), self.assertRaises(ValueError):
                compare(rows, contract, hotspot)

    def test_candidate_only_absolute_feedback_and_fail_closed_baseline(self):
        from compare import compare
        rows, contract, hotspot = samples()
        contract[("stress", "settings.open")] = {
            "metrics": ["feedback_ms", "content_ms"], "oracle": "a" * 64, "candidate_only": True}
        extra = [dict(row, scenario="settings.open", metrics={"feedback_ms": 99, "content_ms": 180})
                 for row in rows if row["scenario"] == "records.next" and row["side"] == "candidate"]
        comparison = compare(rows + extra, contract, hotspot)
        self.assertNotIn("base", comparison["stress"]["settings.open"])
        for row in extra:
            row["metrics"]["feedback_ms"] = 101
        with self.assertRaises(ValueError):
            compare(rows + extra, contract, hotspot)
        baseline = [row for row in rows if row["side"] == "base"]
        self.assertIn("stress", compare(baseline, contract, hotspot, paired=False))
        baseline.pop()
        with self.assertRaises(ValueError):
            compare(baseline, contract, hotspot, paired=False)

    def test_slowest_eligible_stress_read_wins_even_if_another_group_is_slower(self):
        from compare import slowest
        from scenarios import ELIGIBLE
        stress = {name: {"base": {"query_ms": n}} for n, name in enumerate(ELIGIBLE)}
        stress["rust.options"] = {"base": {"query_ms": 10000}}
        matrix = {"stress": stress, "edge": {"rust.models": {"base": {"query_ms": 50000}}}}
        self.assertEqual(slowest(matrix), ("stress", "rust.explorer"))
