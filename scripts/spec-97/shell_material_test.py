"""Exercise screen sampling and material comparison. No window or actual DC is opened."""
import unittest
from unittest.mock import Mock, call, patch

from PIL import Image

import shell_material as material


class MaterialPair(unittest.TestCase):
    def setUp(self):
        roles = (
            "brand", "minimize", "maximize", "close", "page", "rail-toggle", "group",
            "focus", "marker", "selected-icon", "selected-text", "destination",
            "sync-status", "sync-action",
        )
        common = dict(theme="dark", origin=(0, 0), client=(1280, 800), dpi=96,
                      foreground_unobstructed=True, advanced_effects=True, dwm_dark=1)
        areas = ("title", "header", "rail")
        self.auto = dict(common, backdrop="mica", dwm_backdrop=2, controls={r: {} for r in roles},
                         samples={area: [(40, 29, 26), (39, 29, 26)] for area in areas})
        self.solid = dict(common, backdrop="solid", solid_cleartype=True, dwm_backdrop=1,
                          controls={r: {} for r in roles},
                          samples={area: [(0x20, 0x20, 0x20)] for area in areas})

    def test_accepts_both_sync_status_and_sync_action(self):
        material.verify_pair(self.auto, self.solid)

    def test_expected_dwm_matrix_distinguishes_solid_backings_and_materials(self):
        self.assertEqual(material.expected_dwm_backdrops("mica"), (2,))
        self.assertEqual(material.expected_dwm_backdrops("mica_alt"), (4,))
        self.assertEqual(material.expected_dwm_backdrops("acrylic"), (3,))
        self.assertEqual(material.expected_dwm_backdrops("solid", solid_cleartype=False), (2,))
        self.assertEqual(material.expected_dwm_backdrops("solid", solid_cleartype=True), (0, 1))
        self.assertEqual(material.expected_dwm_backdrops("acrylic", reduce_transparency=True), (0, 1))
        self.assertEqual(material.expected_dwm_backdrops("mica_alt", oled=True), (0, 1))
        self.assertEqual(material.expected_dwm_backdrops("acrylic", win11_supported=False), (0, 1))
        self.assertEqual(material.expected_dwm_backdrops("acrylic", high_contrast=True), (0, 1))

    def test_rejects_missing_extra_or_substituted_controls_in_either_capture(self):
        for capture in (self.auto, self.solid):
            controls = capture["controls"]
            for remove, add in [("sync-action", None), (None, "other"), ("focus", "other")]:
                with self.subTest(backdrop=capture["backdrop"], remove=remove, add=add):
                    with patch.dict(controls):
                        if remove:
                            del controls[remove]
                        if add:
                            controls[add] = {}
                        with self.assertRaises(RuntimeError):
                            material.verify_pair(self.auto, self.solid)


class CompositedClient(unittest.TestCase):
    def setUp(self):
        self.win = Mock(hwnd=987, dpi=120, interactive=True)
        self.win.input_state.return_value = (True, True)
        self.win.owned.return_value = self.win.unobscured.return_value = True
        self.win.size.return_value = self.win.pixels.return_value = (1600, 1000)
        gui = self.gui = Mock()
        gui.WindowFromPoint.return_value = self.win.hwnd
        gui.GetDC.return_value = 71
        gui.CreateCompatibleDC.return_value = 72
        gui.CreateCompatibleBitmap.return_value = 73
        gui.ClientToScreen.return_value = (-1670, 20)
        user = Mock()
        user.GetDpiForWindow.return_value = self.win.dpi
        self.read = Mock(side_effect=self.readback)
        for name, value in [
            ("require_input_desktop", Mock()), ("gui", gui), ("USER", user), ("GET_BITS", self.read)
        ]:
            guard = patch.object(material, name, value)
            guard.start()
            self.addCleanup(guard.stop)

    def readback(self, _bitmap, size, data):
        # The original client DC returned only black on the foreground GPUI
        # swap chain. Only a read of the composed display gets fixture pixels.
        if self.gui.GetDC.call_args == call(0):
            data[100 * 1600 * 4] = 127
        return size

    def test_samples_only_three_interior_strips_with_corners_excluded(self):
        image = material.pixels(self.win)
        self.assertIsNotNone(image.getbbox(), "Black frame from an uncomposited client DC")
        self.assertEqual(image.getpixel((0, 100)), (0, 0, 127))
        self.gui.PatBlt.assert_called_once_with(72, 0, 0, 1600, 1000, material.wc.BLACKNESS)
        self.assertEqual(self.gui.BitBlt.call_args_list, [
            call(72, 13, 0, 1574, 13, 71, -1657, 20, material.wc.SRCCOPY),
            call(72, 0, 13, 1600, 974, 71, -1670, 33, material.wc.SRCCOPY),
            call(72, 13, 987, 1574, 13, 71, -1657, 1007, material.wc.SRCCOPY),
        ])
        self.gui.ReleaseDC.assert_called_once_with(0, 71)

    def test_refuses_to_read_a_hidden_foreign_or_unfocused_window(self):
        for probe, failed in [("owned", False), ("unobscured", False), ("input_state", (True, False))]:
            with self.subTest(probe=probe):
                self.gui.GetDC.reset_mock()
                method = getattr(self.win, probe)
                original = method.return_value
                method.return_value = failed
                with self.assertRaises(RuntimeError):
                    material.pixels(self.win)
                self.gui.GetDC.assert_not_called()
                method.return_value = original

    def test_rejects_a_different_window_at_a_client_point_before_sampling(self):
        self.gui.WindowFromPoint.return_value = 35
        with self.assertRaises(RuntimeError):
            material.pixels(self.win)
        self.gui.GetDC.assert_not_called()

    def test_unexpected_overlay_over_sheet_margin_never_reaches_the_output_folder(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        sample = Image.new("RGB", (1600, 1000), "white")
        sample.paste((90, 90, 90), (1360, 900, 1600, 1000))
        with TemporaryDirectory() as temp, patch.object(material, "effects", return_value=True), \
                patch.object(material, "pixels", return_value=sample), \
                patch.object(material, "attribute", return_value=0):
            with self.assertRaisesRegex(RuntimeError, "flush"):
                material.capture(self.win, "light", "solid", Path(temp))
            self.assertEqual(list(Path(temp).iterdir()), [])

    def test_moving_before_the_next_strip_aborts_without_readback(self):
        self.gui.BitBlt.side_effect = lambda *_: setattr(self.gui.ClientToScreen, "return_value", (1, 1))
        with self.assertRaises(RuntimeError):
            material.pixels(self.win)
        self.assertEqual(self.gui.BitBlt.call_count, 1)
        self.read.assert_not_called()
        self.gui.DeleteObject.assert_called_once_with(73)
        self.gui.ReleaseDC.assert_called_once_with(0, 71)

    def test_refuses_the_locked_desktop_before_acquiring_a_dc(self):
        material.require_input_desktop.side_effect = RuntimeError("locked")
        with self.assertRaisesRegex(RuntimeError, "locked"):
            material.pixels(self.win)
        self.gui.GetDC.assert_not_called()

    def test_discards_an_entirely_black_capture(self):
        self.read.side_effect = lambda _bitmap, size, _data: size
        with self.assertRaises(RuntimeError):
            material.pixels(self.win)


if __name__ == "__main__":
    unittest.main()
