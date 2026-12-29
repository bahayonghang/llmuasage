"""Behavior tests for the public #98 measurement and comparison commands."""
import unittest


class FixtureTests(unittest.TestCase):
    def test_wide_seed_preserves_large_integer_and_three_cost_states(self):
        from fixtures import wide_rows
        rows = list(wide_rows())
        self.assertEqual(len(rows), 23040)
        self.assertEqual(len({r["project_hash"] for r in rows}), 1440)
        self.assertEqual(len({r["model"] for r in rows}), 1440)
        self.assertEqual(max(r["total_tokens"] for r in rows), 9007199254740993)
        self.assertEqual(sum(r["pricing_status"] != "unpriced" for r in rows), 11520)
        self.assertEqual(sum(r["cost_with_cache_usd"] for r in rows), 1080)
        self.assertIn(("snapshot", 0), {(r["pricing_status"], r["cost_with_cache_usd"]) for r in rows})
        self.assertTrue(any("长" in r["model"] and len(r["model"]) >= 96 for r in rows))


if __name__ == "__main__":
    unittest.main()
