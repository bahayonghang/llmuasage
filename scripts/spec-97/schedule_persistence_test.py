"""在隔离目录对真实 Windows 文件执行 saved()，不启动桌面或注入输入。"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from time import monotonic
from types import SimpleNamespace
import unittest

import pywintypes
import win32con as wc
import win32file
from winerror import ERROR_FILE_NOT_FOUND

import schedule_window as sw
from reading_window import saved_document


class Persistence(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "desktop.json"
        self.path.write_bytes(b'{"schedule_minutes":0,"auto_refresh_ms":0}')
        self.focus = []
        self.win = SimpleNamespace(env={"LLMUSAGE_HOME": folder.name}, receipt={},
                                   focus=lambda step, key: self.focus.append((step, key)))

    def hold(self, access=wc.GENERIC_READ, share=0):
        return closing(win32file.CreateFile(str(self.path), access, share, None,
                                            wc.OPEN_EXISTING, 0, None))

    def test_reader_permits_delete_access(self):
        # 替换方已取得 DELETE 时，普通 CRT 读句柄的共享方式不兼容。
        with self.hold(wc.DELETE, wc.FILE_SHARE_READ | wc.FILE_SHARE_WRITE | wc.FILE_SHARE_DELETE):
            sw.saved(self.win, "scheduled-sync-0", 0)
        self.assertEqual(self.focus, [("saved scheduled-sync-0", "scheduled-sync-0")])
        self.assertNotIn("preference_sharing_violations", self.win.receipt)

    def test_conflict_then_replacement(self):
        key = "scheduled-sync-1"
        replacement = self.path.with_suffix(".new")
        replacement.write_bytes(b'{"schedule_minutes":15,"auto_refresh_ms":0}')
        with ThreadPoolExecutor(max_workers=1) as pool:
            with self.hold():
                result = pool.submit(sw.saved, self.win, key, 15)
                # 观察到内核拒绝后才释放，不能靠估算线程启动耗时制造冲突。
                sw.until("No sharing conflict observed", lambda: result.done() or
                         self.win.receipt.get("preference_sharing_violations"), 2)
                if result.done():
                    result.result()
                    self.fail("Accepted preferences while exclusively held")
                self.assertFalse(self.focus)
                self.assertNotIn("preferences", self.win.receipt)
            replacement.replace(self.path)
            result.result(timeout=11)
        self.assertEqual(self.focus, [("saved " + key, key)])
        self.assertEqual(self.win.receipt["preferences"], [dict(control=key, minutes=15,
                                                            ssh=False, pricing=False)])

    def test_permanent_conflict_cannot_confirm_even_off(self):
        started = monotonic()
        with self.hold(), self.assertRaisesRegex(TimeoutError, "Schedule not persisted: scheduled-sync-0"):
            sw.saved(self.win, "scheduled-sync-0", 0)
        self.assertGreaterEqual(monotonic() - started, 10)
        self.assertGreater(self.win.receipt["preference_sharing_violations"], 0)
        self.assertNotIn("preferences", self.win.receipt)
        self.assertFalse(self.focus)

    def test_reading_requires_an_actual_saved_value(self):
        self.path.unlink()
        self.assertNotIn("text_size", saved_document(self.path))
        self.path.write_bytes(b'{"text_size":14}')
        with self.hold():
            self.assertNotIn("text_size", saved_document(self.path))
        with self.hold(wc.DELETE, wc.FILE_SHARE_READ | wc.FILE_SHARE_WRITE | wc.FILE_SHARE_DELETE):
            self.assertEqual(saved_document(self.path)["text_size"], 14)
        self.path.write_bytes(b'{')
        with self.assertRaises(json.JSONDecodeError):
            saved_document(self.path)

    def test_bad_json_and_missing_file_are_not_contention(self):
        self.path.write_bytes(b'{')
        with self.assertRaises(json.JSONDecodeError):
            sw.saved(self.win, "scheduled-sync-0", 0)
        self.path.unlink()
        with self.assertRaises(pywintypes.error) as caught:
            sw.saved(self.win, "scheduled-sync-0", 0)
        self.assertEqual(caught.exception.winerror, ERROR_FILE_NOT_FOUND)
        self.assertFalse(self.focus)
        self.assertEqual(self.win.receipt, {})


if __name__ == "__main__":
    print("schedule_window:", sw.__file__, flush=True)
    unittest.main(verbosity=2)
