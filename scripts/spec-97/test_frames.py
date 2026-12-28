"""Public replay boundaries. No system input, personal settings or screen access."""

import unittest

from frames import IdleGate, Marker, count_idle
from PIL import Image


class ForegroundTests(unittest.TestCase):
    def test_only_continuously_idle_input_desktop_can_capture(self):
        with self.assertRaises(RuntimeError):
            IdleGate(61_000, 2_000, True)
        with self.assertRaises(RuntimeError):
            IdleGate(62_000, 2_000, False)
        safe = IdleGate(62_000, 2_000, True)
        self.assertIsNone(safe.check(2_000, True, True))
        for args in [(2_001, True, True), (2_000, False, True), (2_000, True, False)]:
            with self.subTest(args=args), self.assertRaises(RuntimeError):
                safe.check(*args)

    def test_reserved_desktop_still_rejects_input_lock_or_occlusion(self):
        with self.assertRaises(RuntimeError):
            IdleGate(5000, 4000, False, reserved=True)
        with self.assertRaises(RuntimeError):
            IdleGate(5000, 6000, True, reserved=True)
        gate = IdleGate(5000, 4000, True, reserved=True)
        gate.check(4000, True, True)
        for changed in [(4001, True, True), (4000, False, True), (4000, True, False)]:
            with self.subTest(changed=changed), self.assertRaises(RuntimeError):
                gate.check(*changed)

    def test_requires_a_new_visible_content_marker_after_feedback(self):
        old = Image.new("RGB", (12, 4), "white")
        feedback = old.copy()
        feedback.putpixel((1, 1), (0, 0, 0))
        result = feedback.copy()
        result.putpixel((7, 1), (0, 0, 255))
        a, b = (0, 0, 4, 4), (6, 0, 10, 4)
        watch = Marker(old, result, a, b)
        self.assertFalse(watch.observe(10, old))
        self.assertFalse(watch.observe(25, feedback))
        self.assertTrue(watch.observe(90, result))
        self.assertEqual((watch.feedback, watch.content), (25, 90))
        for before, box in [(result, a), (feedback, a), (old, (-1, 0, 12, 4))]:
            with self.assertRaises(ValueError):
                Marker(before, result, box, b)

    def test_idle_needs_intact_same_window_trace_and_both_positive_controls(self):
        def frame(tick):
            return {
                "start_qpc": tick,
                "end_qpc": tick + 1,
                "tid": 5,
                "chain": 1,
                "flags": 0,
                "sync_interval": 0,
                "hresult": 0,
            }

        data = {
            "trace_intact": True,
            "pid": 42,
            "chain_count": 1,
            "qpc_hz": 10,
            "start_qpc": 0,
            "end_qpc": 700,
            "target_ended": False,
            "frames": [frame(10), frame(20), frame(621), frame(630)],
        }
        count = lambda trace: count_idle(trace, 42, 5, 2_000_000_000, 62_000_000_000)
        self.assertEqual(count(data), 1)
        for bad in [
            {"trace_intact": False},
            {"pid": 55},
            {"chain_count": 2},
            {"frames": data["frames"][:2]},
            {"frames": [frame(621)]},
            {"frames": [*data["frames"], dict(frame(300), tid=6)]},
        ]:
            with self.assertRaises(ValueError):
                count({**data, **bad})


if __name__ == "__main__":
    unittest.main()
