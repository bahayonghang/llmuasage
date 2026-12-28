"""Win32 ownership and a valid chain do not rule out a composited OS overlay."""

import unittest

from fixtures import REVISION
from test_stress_browse import FROZEN


class ComposedClientTest(unittest.TestCase):
    def test_obscured_and_wrong_sized_surfaces_are_refused(self):
        from frame_probe.composition import check_frame
        from PIL import Image

        self.assertEqual(REVISION, FROZEN["revision"])
        exe = FROZEN["release"]["desktop"]
        image = Image.new("RGB", (1600, 1000), (24, 33, 43))
        image.putpixel((90, 703), (19, 26, 34))
        check_frame(image, exe)
        image.putpixel((90, 703), (11, 14, 19))
        with self.assertRaisesRegex(ValueError, "obscured"):
            check_frame(image, exe)
        with self.assertRaisesRegex(ValueError, "size"):
            check_frame(Image.new("RGB", (1400, 900)), exe)
        for xy in ((645, 258), (717, 251), (800, 742), (1040, 250)):
            image.putpixel(xy, (32, 32, 32))
        with self.assertRaisesRegex(ValueError, "obscured"):
            check_frame(image, "candidate")

    def test_shell_prompt_blocks_sampling_even_without_foreground_ownership(self):
        from frames import shell_prompt

        class Windows:
            def FindWindowEx(self, parent, previous, kind, caption):
                assert not parent and kind == "Shell_SystemDialog" and caption is None
                return {0: 1, 1: 2, 2: 0}[previous]

            def IsWindowVisible(self, handle):
                return handle == 2

        windows = Windows()
        self.assertTrue(shell_prompt(windows))
        windows.IsWindowVisible = lambda _: False
        self.assertFalse(shell_prompt(windows))

    def test_idle_requires_unbroken_colour_checks(self):
        from frame_probe.composition import check_idle

        step = 10**9
        probes = [[i * step, 0x2B2118] for i in range(1, 62)]
        item = dict(start_qpc_ns=step, end_qpc_ns=61 * step, composition=probes)
        check_idle(item, (24, 33, 43))
        for bad in [probes[:5], probes[:7] + probes[12:],
                    probes[:-1] + [[61 * step, 0x18120D]]]:
            with self.assertRaises(ValueError):
                check_idle(dict(item, composition=bad), (24, 33, 43))
