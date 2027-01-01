"""Find the packaged icon in drawn taskbar buttons. No screen is read."""
from contextlib import redirect_stderr
import io
import sys
import unittest
from unittest.mock import patch

from PIL import Image, ImageDraw

import taskbar_capture as taskbar


def button(dpi, back="#202020", icon=True, at=None, logical=24, width=44):
    image = Image.new("RGB", (round(width * dpi / 96), round(48 * dpi / 96)), back)
    size = round(logical * dpi / 96)
    at = at or ((image.width - size) // 2, (image.height - size) // 2)
    if icon:
        drawn = taskbar.source_icon(size)
        image.paste(drawn, at, drawn)
    return image, at


class Match(unittest.TestCase):
    def test_the_icon_is_found_at_each_scale_and_on_both_backgrounds(self):
        for dpi in (96, 120, 144):
            for back in ("#202020", "#f3f3f3"):
                with self.subTest(dpi=dpi, back=back):
                    image, at = button(dpi, back)
                    found = taskbar.match(image, dpi)
                    self.assertEqual((found["at"], found["size"]), (list(at), round(24 * dpi / 96)))
                    self.assertLess(found["difference"], 5)

    def test_another_or_missing_icon_is_over_the_limit(self):
        empty, at = button(120, icon=False)
        self.assertGreater(taskbar.match(empty, 120)["difference"], taskbar.LIMIT)
        ImageDraw.Draw(empty).ellipse((at[0], at[1], at[0] + 29, at[1] + 29), fill="#e04f2f")
        self.assertGreater(taskbar.match(empty, 120)["difference"], taskbar.LIMIT)

    def test_a_wide_labelled_button_is_searched_at_its_left(self):
        image, _ = button(120, at=(12, 15), width=160)
        strip = taskbar.icon_strip(image, 120)
        self.assertEqual(strip.width, 65)
        self.assertEqual(taskbar.match(strip, 120)["at"], [12, 15 - (image.height - strip.height) // 2])

    def test_too_small_a_picture_has_no_match(self):
        self.assertIsNone(taskbar.match(Image.new("RGB", (10, 10)), 96))


class Consent(unittest.TestCase):
    def test_foreground_must_be_requested(self):
        with patch.object(sys, "argv", ["taskbar_capture.py", "--exe", "a", "--db", "b", "--out", "c"]), \
                patch.object(taskbar, "find") as find, redirect_stderr(io.StringIO()) as error:
            with self.assertRaises(SystemExit):
                taskbar.main()
        find.assert_not_called()
        self.assertIn("--foreground", error.getvalue())


if __name__ == "__main__":
    unittest.main()
