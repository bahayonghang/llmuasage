import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from frame_probe.join import Timeline


class Presented(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.trace = ["qpc 10000000 42 0", "1 7 0 0 process.main point 0 0 0 0"]
        self.pm = [
            "ProcessID,Runtime,SwapChainAddress,QPCTime,msInPresentAPI,Dropped,msUntilDisplayed"
        ]
        for tick, identity, frame in [(100, 1, 4), (300, 2, 5), (500, 3, 5)]:
            if tick != 500:
                for i, name in enumerate(("layout.begin", "paint.begin", "paint.end")):
                    self.trace.append(f"{tick + i} 7 0 {frame} {name} point 0 0 0 0")
            for i, name in enumerate(
                ("renderer.draw", "dxgi.submit", "dxgi.return", "dxgi.id")
            ):
                value = identity if name == "dxgi.id" else 0
                self.trace.append(
                    f"{tick + 10 * i + 10} 7 0 {frame} {name} point {value} 0 0 0"
                )
        self.pm += [
            "42,DXGI,0xBEEF,321,0.0008,1,0",
            "42,DXGI,0xBEEF,521,0.0008,0,0.012",
        ]
        self.trace.append("900 7 0 5 process.exit point 0 0 0 0")

    def parse(self, lost=0):
        count = len(self.trace) - 1
        self.trace[0] = f"qpc 10000000 42 {lost}"
        raw = "\n".join([*self.trace, f"complete {count}"]).replace(" ", "\t")
        return Timeline(raw, "\n".join(self.pm), pid=42)

    def test_only_first_display_of_matching_content_counts(self):
        timeline = self.parse()
        hit = timeline.first(29000)
        self.assertEqual((hit.frame, hit.present, hit.shown), (5, 3, 64100))
        self.assertEqual((hit.layout, hit.paint), (30000, 30200))
        # An absent earlier frame of the same content is not a proven drop.
        with self.assertRaises(ValueError):
            timeline.first(100)

    def test_unmatched_undisplayed_earlier_content_is_not_a_sample(self):
        self.pm.pop(1)
        with self.assertRaises(ValueError):
            self.parse().first(29000)

    def test_drop_is_not_display_even_when_followed_by_activity(self):
        self.pm[-1] = self.pm[-1].replace("0,0.012", "1,0")
        with self.assertRaises(ValueError):
            self.parse().first(29000)

    def test_reject_wrong_pid_swap_chain_time_and_duplicate_present(self):
        for old, new in [
            ("42,", "43,"),
            ("BEEF", "CAFE"),
            ("521", "318"),
            ("521", "321"),
            ("0.0008", "0.008"),
            ("0.012", "0.000"),
        ]:
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                saved = self.pm[-1]
                self.pm[-1] = saved.replace(old, new)
                try:
                    self.parse()
                finally:
                    self.pm[-1] = saved

    def test_reject_lost_and_truncated(self):
        with self.assertRaises(ValueError):
            self.parse(lost=1)
        self.trace.pop()
        with self.assertRaises(ValueError):
            self.parse()
