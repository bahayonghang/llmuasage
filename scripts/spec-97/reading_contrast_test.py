"""Regression tests for control-local contrast on the #102 enlarged frames."""
import unittest

from PIL import Image

from reading_contrast import local_sample

BLUE = (31, 108, 176)
WASH = (235, 245, 255)
BOX = (20, 20, 100, 70)


def scene(backing=WASH):
    image = Image.new("RGB", (120, 90), WASH)
    image.paste(BLUE, (0, 0, 20, 20))  # Correct colors elsewhere in the window.
    image.paste("white", BOX)
    image.paste(backing, (39, 32, 71, 58))
    image.paste(BLUE, (52, 39, 58, 51))
    return image


class LocalContrast(unittest.TestCase):
    def test_actual_neighborhood_instead_of_dominant_card_color(self):
        result = local_sample(scene(), BOX, BLUE, 4.5)
        self.assertEqual(result["backing"], WASH)
        self.assertAlmostEqual(result["contrast"], 4.97033498046917)

    def test_correct_palette_elsewhere_cannot_certify_wrong_local_support(self):
        with self.assertRaisesRegex(RuntimeError, "contrast"):
            local_sample(scene((180, 180, 180)), BOX, BLUE, 4.5)

    def test_4_4998077_is_below_threshold_before_rounding(self):
        with self.assertRaisesRegex(RuntimeError, "contrast"):
            local_sample(scene((234, 231, 244)), BOX, BLUE, 4.5)

    def test_border_does_not_prove_label_ink(self):
        image = scene()
        image.paste(WASH, BOX)
        image.paste(BLUE, (20, 20, 100, 22))
        self.assertGreater(local_sample(image, BOX, BLUE, 3, ring=True)["contrast"], 3)
        with self.assertRaisesRegex(RuntimeError, "ink"):
            local_sample(image, BOX, BLUE, 4.5)

    def test_clipped_control_cannot_pass(self):
        with self.assertRaisesRegex(RuntimeError, "outside"):
            local_sample(scene(), (20, 20, 121, 70), BLUE, 4.5)


if __name__ == "__main__":
    unittest.main()
