"""The placement check must reject a popover that leaves the window or hides the caption."""
import unittest

from popover_window import check_placement

CLIENT = (100, 50, 1000, 1050)
TRIGGER = (700, 300, 900, 355)


class Placement(unittest.TestCase):
    def check(self, panel, trigger=TRIGGER):
        return check_placement(panel, trigger, CLIENT, 120)

    def test_reports_the_side_of_the_trigger(self):
        self.assertEqual(self.check((400, 360, 900, 800)), "below")
        self.assertEqual(self.check((400, 400, 900, 895), (700, 900, 900, 955)), "above")
        self.assertEqual(self.check((400, 120, 900, 1030)), "over")

    def test_rejects_every_edge(self):
        for panel in [(105, 360, 900, 800), (400, 100, 900, 290), (400, 360, 995, 800), (400, 360, 900, 1045)]:
            with self.assertRaisesRegex(RuntimeError, "leaves the window"):
                self.check(panel)


if __name__ == "__main__":
    unittest.main()
