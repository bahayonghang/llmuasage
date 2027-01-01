"""Exercise contrast and opacity rules on drawn images. No window is opened."""
import unittest

from PIL import Image, ImageDraw

import records_window  # First, because shell_material puts spec-77 and its module of this name ahead.
import acceptance_pixels as px


def sheet(color, size=(200, 100)):
    image = Image.new("RGB", size, color)
    return image, ImageDraw.Draw(image)


class Text(unittest.TestCase):
    box = 10, 10, 110, 40

    def test_full_strokes_use_the_design_ink(self):
        image, draw = sheet("#fafafa")
        draw.rectangle((20, 20, 60, 23), fill="#52616b")
        draw.rectangle((20, 24, 60, 24), fill="#a0a8ad")  # Glyph edges
        found = px.text(image, self.box, "light")
        self.assertEqual((found["role"], found["background"]), ("secondary", (250, 250, 250)))
        self.assertAlmostEqual(found["ratio"], px.ratio(px.rgb("52616b"), (250, 250, 250)), 2)
        self.assertGreater(found["ratio"], 4.5)

    def test_faint_text_fails_and_noise_counts_against_it(self):
        image, draw = sheet("#242424")
        draw.rectangle((20, 20, 60, 23), fill="#606060")
        self.assertLess(px.text(image, self.box, "dark")["ratio"], 4.5)
        plain, draw = sheet("#242424")
        draw.rectangle((20, 20, 60, 23), fill="#a3afbd")
        noisy = plain.copy()
        ImageDraw.Draw(noisy).rectangle((70, 10, 109, 39), fill="#2b2b2b")
        self.assertLess(px.text(noisy, self.box, "dark")["ratio"], px.text(plain, self.box, "dark")["ratio"])

    def test_an_empty_box_has_no_result(self):
        self.assertIsNone(px.text(sheet("#fff")[0], (10, 10, 10, 20), "light"))
        self.assertEqual(px.text(sheet("#fff")[0], self.box, "light")["ratio"], 1)


class Shapes(unittest.TestCase):
    def test_each_chart_colour_is_compared_with_the_selected_period_too(self):
        image, draw = sheet("#242424")
        draw.rectangle((40, 0, 59, 99), fill="#303030")
        for left in (10, 45):
            for top, color in ((20, "#7cd18f"), (40, "#82c0ff"), (60, "#71859a")):
                draw.rectangle((left, top, left + 9, top + 19), fill=color)
        found = px.fills(image, (0, 0, 200, 100), "dark")
        self.assertIn((48, 48, 48), found["cache"]["surfaces"])
        self.assertAlmostEqual(found["cache"]["ratio"], px.ratio(px.rgb("71859a"), (48, 48, 48)), 2)
        self.assertTrue(all(mark["ratio"] >= 3 for mark in found.values()))

    def test_a_missing_part_is_not_reported_as_readable(self):
        self.assertEqual({m["ratio"] for m in px.fills(sheet("#242424")[0], (0, 0, 200, 100), "dark").values()}, {0})
        self.assertEqual(px.fills(sheet("#242424")[0], (0, 200, 200, 300), "dark"), {})

    def test_outline_reports_its_weakest_edge(self):
        image, draw = sheet("#ffffff")
        draw.rectangle((20, 20, 150, 60), outline="#6c7a86")
        box = 20, 20, 151, 61
        self.assertAlmostEqual(px.outline(image, box)["ratio"], px.ratio(px.rgb("6c7a86"), (255,) * 3), 2)
        draw.line((20, 60, 150, 60), fill="#e0e0e0")
        found = px.outline(image, box)
        self.assertEqual(found["edge"], "bottom")
        self.assertLess(found["ratio"], 3)

    def test_one_edge_may_touch_a_selection_marker_but_two_may_not(self):
        image, draw = sheet("#ffffff")
        draw.rectangle((20, 20, 150, 60), outline="#6c7a86")
        draw.rectangle((21, 21, 26, 59), fill="#6c7a86")
        box = 20, 20, 151, 61
        self.assertLess(px.outline(image, box)["ratio"], 3)
        self.assertGreater(px.outline(image, box, spare=1)["ratio"], 3)
        draw.line((20, 60, 150, 60), fill="#e0e0e0")
        self.assertLess(px.outline(image, box, spare=1)["ratio"], 3)

    def test_outline_needs_contrast_on_both_sides(self):
        image, draw = sheet("#ffffff")
        draw.rectangle((20, 20, 150, 60), fill="#6c7a86")  # A filled box has no separate edge
        self.assertLess(px.outline(image, (20, 20, 151, 61))["ratio"], 1.1)
        self.assertIsNone(px.outline(image, (20, 20, 30, 30)))

    def test_inner_edge_finds_a_switch_in_its_row(self):
        image, draw = sheet("#fafafa")
        self.assertIsNone(px.inner_edge(image, (0, 0, 200, 100), "light"))
        draw.rounded_rectangle((120, 30, 160, 50), 10, outline="#6c7a86")
        self.assertGreater(px.inner_edge(image, (0, 0, 200, 100), "light")["ratio"], 3)


class Opacity(unittest.TestCase):
    panel = 40, 20, 160, 90

    def pair(self):
        images = []
        for back in ("#402a26", "#202020"):
            image, draw = sheet(back)
            draw.rectangle((40, 20, 159, 89), fill="#242424")
            draw.rectangle((60, 40, 100, 44), fill="#e7edf3")
            images.append(image)
        return images

    def test_an_opaque_panel_over_two_backgrounds(self):
        one, two = self.pair()
        result = px.opacity(one, two, self.panel)
        self.assertEqual((result["fill"], result["changed"]), ((36,) * 3, 0))
        self.assertTrue(px.opaque(result))
        strip = px.shows_material(one, two, (0, 0, 200, 15))
        self.assertEqual(strip["shared"], 0)

    def test_one_shade_shining_through_is_rejected(self):
        one, two = self.pair()
        ImageDraw.Draw(one).rectangle((110, 60, 140, 80), fill="#252424")
        result = px.opacity(one, two, self.panel)
        self.assertEqual(result["fill_changed"], 31 * 21)
        self.assertFalse(px.opaque(result))
        self.assertTrue(px.opaque(px.opacity(one, two, self.panel, mask=[(110, 60, 141, 81)])))

    def test_different_content_is_not_an_opaque_panel(self):
        one, two = self.pair()
        ImageDraw.Draw(two).rectangle((41, 21, 158, 70), fill="#e7edf3")
        self.assertFalse(px.opaque(px.opacity(one, two, self.panel)))


if __name__ == "__main__":
    unittest.main()
