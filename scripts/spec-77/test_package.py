"""Check icon validation on disposable copies of this interpreter. Nothing is built or installed."""
import ctypes
import shutil
import struct
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from package import NATIVE, check_icon, icon_groups, stamp

ICON = (NATIVE / 'packaging/icon.ico').read_bytes()


def embed(path, groups):
    """Replace every resource with these icon groups: {group ID: .ico bytes}."""
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.BeginUpdateResourceW.restype = ctypes.c_void_p
    handle = ctypes.c_void_p(kernel.BeginUpdateResourceW(str(path), True))

    def put(kind, name, data):
        if not kernel.UpdateResourceW(handle, ctypes.c_void_p(kind), ctypes.c_void_p(name), 1033, data, len(data)):
            raise ctypes.WinError(ctypes.get_last_error())

    image = 0
    for name, icon in groups.items():
        group = bytearray(icon[:6])
        for pos in range(6, 6 + struct.unpack_from('<H', icon, 4)[0] * 16, 16):
            image += 1
            size, offset = struct.unpack_from('<II', icon, pos + 8)
            put(3, image, icon[offset:offset + size])
            group += icon[pos:pos + 12] + struct.pack('<H', image)
        put(14, name, bytes(group))
    if not kernel.EndUpdateResourceW(handle, False):
        raise ctypes.WinError(ctypes.get_last_error())


class IconResource(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.exe = Path(temp.name) / 'llmusage-desktop.exe'
        shutil.copyfile(getattr(sys, '_base_executable', sys.executable), self.exe)

    def test_accepts_group_1_and_keeps_it_when_the_version_is_written(self):
        embed(self.exe, {1: ICON})
        check_icon(self.exe, ICON)
        stamp(self.exe, '2.2.0')
        check_icon(self.exe, ICON)
        self.assertIn('ProductVersion'.encode('utf-16-le'), self.exe.read_bytes())

    def test_rejects_an_executable_without_an_icon(self):
        embed(self.exe, {})
        self.assertEqual(icon_groups(self.exe), {})
        with self.assertRaisesRegex(ValueError, 'only icon group 1'):
            check_icon(self.exe, ICON)

    def test_rejects_the_former_group_32512(self):
        embed(self.exe, {32512: ICON})
        with self.assertRaisesRegex(ValueError, 'only icon group 1'):
            check_icon(self.exe, ICON)

    def test_rejects_a_second_group(self):
        embed(self.exe, {1: ICON, 32512: ICON})
        with self.assertRaisesRegex(ValueError, 'only icon group 1'):
            check_icon(self.exe, ICON)

    def test_rejects_images_from_another_source(self):
        size, offset = struct.unpack_from('<II', ICON, 6 + 8)
        changed = bytearray(ICON)
        changed[offset + size - 1] ^= 1
        embed(self.exe, {1: bytes(changed)})
        with self.assertRaisesRegex(ValueError, 'differs'):
            check_icon(self.exe, ICON)


if __name__ == '__main__':
    unittest.main()
