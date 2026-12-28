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
