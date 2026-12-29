"""An independent early guard may extend coverage only across a verified handover."""

import unittest
from copy import deepcopy

from frame_probe.visibility import coverage_start


class VisibilityBounds(unittest.TestCase):
    def setUp(self):
        self.launch = {"pid": 3, "hwnd": 6, "dpi": 120, "initial_client": [1600, 1000]}
        self.guard = {
            **self.launch,
            "checks_ns": [16_000_000, 18_000_000, 20_000_000, 22_000_000],
            "handover": True,
        }

    def test_no_retroactive_coverage_before_check_or_after_a_gap(self):
        normal = 21_000_000
        self.assertEqual(coverage_start(self.launch, None, normal), normal)
        self.assertEqual(coverage_start(self.launch, self.guard, normal), 16_000_000)
        for fault in [
            {"pid": 7},
            {"hwnd": 5},
            {"initial_client": [123, 123]},
            {"dpi": 100},
            {"handover": False},
            {"lost_ns": 19_000_000},
            {"checks_ns": []},
            {"checks_ns": [16_000_000, 18_000_000]},
            {"checks_ns": [10, 22_000_000]},
            {"checks_ns": [16_000_000, 12, 22_000_000]},
        ]:
            guard = deepcopy(self.guard)
            guard.update(fault)
            with self.subTest(fault=fault):
                self.assertEqual(coverage_start(self.launch, guard, normal), normal)
