"""Build an unsigned Windows x64 NSIS package. Install only on explicit request."""
import argparse
import ctypes
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

from workload import ROOT, digest, require

NATIVE = ROOT / 'desktop/native'
CLIENT = 'llmusage-desktop.exe'


def version():
    value = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf8'))['package']['version']
    require(re.fullmatch(r'\d+\.\d+\.\d+', value) and all(int(v) <= 65535 for v in value.split('.')),
            'Expected a stable Windows-compatible product version')
    native = tomllib.loads((NATIVE / 'Cargo.toml').read_text(encoding='utf8'))['package']
    require(native['version'] == value, 'Desktop version differs from Cargo.toml; run just version-sync')
    return value


def release():
    metadata = subprocess.check_output(['cargo', '+1.100.1', 'metadata', '--format-version', '1',
                                        '--locked', '--no-deps', '--manifest-path', NATIVE / 'Cargo.toml'])
    return Path(json.loads(metadata)['target_directory']) / 'release/llmusage-native.exe'


def version_resource(value):
    # VS_VERSIONINFO nodes: DWORD-aligned children; text lengths are UTF-16 units.
    def wide(s):
        return (s + '\0').encode('utf-16-le')

    def align(data):
        return data + b'\0' * (-len(data) % 4)

    def node(key, data=b'', children=(), text=True):
        length = len(data) // 2 if text else len(data)
        block = align(struct.pack('<HHH', 0, length, text) + wide(key)) + data
        for child in children:
            block = align(block) + child
        return struct.pack('<H', len(block)) + block[2:]

    a, b, c = map(int, value.split('.'))
    words = (a << 16 | b, c << 16)
    fixed = struct.pack('<13I', 0xFEEF04BD, 0x10000, *words, *words, 0x3F, 0, 0x40004, 1, 0, 0, 0)
    fields = {'CompanyName': 'bahayonghang', 'FileDescription': 'llmusage', 'FileVersion': value,
              'OriginalFilename': CLIENT, 'ProductName': 'llmusage', 'ProductVersion': value}
    strings = node('040904B0', children=[node(k, wide(v)) for k, v in fields.items()])
    translation = node('Translation', struct.pack('<HH', 1033, 1200), text=False)
    return node('VS_VERSION_INFO', fixed, [node('StringFileInfo', children=[strings]),
                node('VarFileInfo', children=[translation])], text=False)


def icon_images(data):
    """Return (width, image bytes) for each image in an .ico file; 0 in the file means 256."""
    count, = struct.unpack_from('<H', data, 4)
    images = []
    for pos in range(6, 6 + count * 16, 16):
        size, offset = struct.unpack_from('<II', data, pos + 8)
        images.append((data[pos] or 256, data[offset:offset + size]))
    return images


def icon_groups(path):
    """Read icon groups by ID from a PE file without running it."""
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    visit = ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)
    for name, result, arguments in [
        ('LoadLibraryExW', ctypes.c_void_p, (ctypes.c_wchar_p, ctypes.c_void_p, ctypes.c_uint)),
        ('FreeLibrary', ctypes.c_int, (ctypes.c_void_p,)),
        ('EnumResourceNamesW', ctypes.c_int, (ctypes.c_void_p, ctypes.c_void_p, visit, ctypes.c_void_p)),
        ('FindResourceW', ctypes.c_void_p, (ctypes.c_void_p,) * 3),
        ('LoadResource', ctypes.c_void_p, (ctypes.c_void_p,) * 2),
        ('LockResource', ctypes.c_void_p, (ctypes.c_void_p,)),
        ('SizeofResource', ctypes.c_uint, (ctypes.c_void_p,) * 2),
    ]:
        function = getattr(kernel, name)
        function.restype, function.argtypes = result, arguments

    # AS_DATAFILE | AS_IMAGE_RESOURCE maps the file without executing any of it.
    module = kernel.LoadLibraryExW(str(path), None, 0x22)
    if not module:
        raise ctypes.WinError(ctypes.get_last_error())

    def read(kind, name):
        found = kernel.FindResourceW(module, name, kind)
        require(found, f'missing icon resource {name}')
        data = kernel.LockResource(kernel.LoadResource(module, found))
        return ctypes.string_at(data, kernel.SizeofResource(module, found))

    try:
        names = []
        # No group at all is an error to Windows and an empty result here.
        kernel.EnumResourceNamesW(module, 14, visit(lambda _m, _k, name, _p: names.append(name) or 1), None)
        groups = {}
        for name in names:
            group = read(14, name)
            count, = struct.unpack_from('<H', group, 4)
            groups[name] = [(group[pos] or 256, read(3, struct.unpack_from('<H', group, pos + 12)[0]))
                            for pos in range(6, 6 + count * 14, 14)]
        return groups
    finally:
        kernel.FreeLibrary(module)


def check_icon(path, icon):
    """GPUI loads group 1 for the window. Another group would be a second source."""
    images = icon_images(icon)
    require(sorted(width for width, _ in images) == [16, 24, 32, 48, 64, 256], 'Unexpected source icon sizes')
    groups = icon_groups(path)
    require(list(groups) == [1], f'{path.name}: expected only icon group 1, got {list(groups)}')
    require(groups[1] == images, f'{path.name}: icon group 1 differs from packaging/icon.ico')


def stamp(path, value):
    # Modify only our private copy. Keep the embedded icon and GPUI manifest.
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.BeginUpdateResourceW.restype = ctypes.c_void_p
    handle = ctypes.c_void_p(kernel.BeginUpdateResourceW(str(path), False))
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())

    success = False
    try:
        data = version_resource(value)
        if not kernel.UpdateResourceW(handle, ctypes.c_void_p(16), ctypes.c_void_p(1), 1033, data, len(data)):
            raise ctypes.WinError(ctypes.get_last_error())
        success = True
    finally:
        if not kernel.EndUpdateResourceW(handle, not success):
            raise ctypes.WinError(ctypes.get_last_error())


def build(exe, compiler, out):
    require(exe.name == 'llmusage-native.exe', 'Expected llmusage-native.exe, not an installer')
    with exe.open('rb') as stream:
        stream.seek(0x3C)
        stream.seek(int.from_bytes(stream.read(4), 'little'))
        header = stream.read(24 + 152)
    require(header[:6] == b'PE\0\0\x64\x86' and header[24:26] == b'\x0b\x02'
            and header[92:94] == b'\x02\x00' and header[168:176] == bytes(8),
            'Expected an unsigned x64 GUI Release executable')
    value = version()
    tool = shutil.which(compiler)
    require(tool, 'Set MAKENSIS to the path of an existing Unicode NSIS compiler')
    compiler = Path(tool).resolve(strict=True)
    setup = out / f'llmusage_{value}_x64-native.exe'
    out.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=out) as tmp:
        stage = Path(tmp)
        app = stage / CLIENT
        shutil.copyfile(exe, app)
        original = digest(app)
        icon = NATIVE / 'packaging/icon.ico'
        shutil.copyfile(icon, stage / 'icon.ico')
        stamp(app, value)
        check_icon(app, icon.read_bytes())
        script = NATIVE / 'packaging/installer.nsi'
        nsis = subprocess.check_output([compiler, '/VERSION']).decode().strip()
        subprocess.run([compiler, '/NOCONFIG', '/NOCD', '/V2', '/WX', '/DVERSION=' + value,
                        '/DKIB=' + str((app.stat().st_size + 1023) // 1024), script],
                       cwd=stage, stdout=sys.stderr, check=True)
        (stage / setup.name).replace(setup)
        return {'version': value, 'nsis': nsis, 'source_sha256': original,
                'payload_sha256': digest(app), 'icon_sha256': digest(icon),
                'setup': setup.name, 'setup_sha256': digest(setup), 'size': setup.stat().st_size}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, help='prebuilt Release file (default: native Cargo output)')
    parser.add_argument('--install', action='store_true', help='run the resulting installer and wait for it')
    parser.add_argument('--out', type=Path, help='default: bundle/nsis alongside Release executable')
    parser.add_argument('--makensis', default=os.getenv('MAKENSIS', 'makensis'))
    args = parser.parse_args()
    source = (args.exe or release()).resolve(strict=True)
    out = (args.out or source.parent / 'bundle/nsis').resolve()
    result = build(source, args.makensis, out)
    print(json.dumps(result), flush=True)
    if args.install:
        setup = out / result['setup']
        require(digest(setup) == result['setup_sha256'], 'Installer changed after build')
        sys.exit(subprocess.run([setup]).returncode)
