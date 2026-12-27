"""Check the unsigned Windows desktop package without installing it. Requires 7-Zip."""
import argparse
import hashlib
import json
import os
import struct
import subprocess
import sys
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

from workload import ROOT, digest, require


def archive(*args):
    return subprocess.check_output(['7z', *args])


def section_hash(image, name):
    with subprocess.Popen(['7z', 'x', '-so', '-tPE', image, name], stdout=subprocess.PIPE) as proc:
        result = hashlib.file_digest(proc.stdout, 'sha256').digest()
        require(proc.wait() == 0 and result != hashlib.sha256().digest(), 'missing ' + name)
        return result


def inspect(setup, source, expected):
    listing = archive('l', '-slt', '-ba', setup).decode('utf8')
    names = sorted(line[7:] for line in listing.splitlines() if line.startswith('Path = '))
    require(sorted(Path(n).name for n in names) == ['System.dll', 'llmusage-desktop.exe', 'uninstall.exe']
            and r'$PLUGINSDIR\System.dll' in names, names)
    require(b'Type = Nsis' in archive('t', setup), 'not NSIS')
    with TemporaryDirectory(dir=setup.parent) as temp:
        archive('e', '-y', '-r', '-o' + temp, setup, 'llmusage-desktop.exe')
        app = Path(temp) / 'llmusage-desktop.exe'
        require(digest(app) == expected['payload_sha256'], 'unexpected installed executable')
        for image in (app, setup):
            info = archive('l', '-tPE', image)
            require(b'Subsystem = Windows GUI' in info and b'index=4 ' not in info,
                    'expected unsigned GUI executable')
            require(b'ProductName: llmusage' in info and
                    ('ProductVersion: ' + expected['version']).encode() in info, 'product metadata')
            require(b'ICON' in info, 'missing icon')
            require(b'CompanyName: bahayonghang' in info, 'unexpected publisher')
            if image == setup:
                require(b'FileDescription: llmusage native x64' in info.splitlines(), 'incorrect installer description')
        require(b'CPU = x64' in archive('l', '-tPE', app), 'expected x64 client')
        for section in ('.text', '.rdata', r'.rsrc\MANIFEST\1'):
            require(section_hash(source, section) == section_hash(app, section), section)
        icon = (ROOT / 'desktop/native/packaging/icon.ico').read_bytes()
        require(hashlib.sha256(icon).hexdigest() == '5bc676ffc271317b14fcc092964753cdde70645b52b2125a57ebdb6ea4df5738',
                'Icon differs from the original product')
        count, = struct.unpack_from('<H', icon, 4)
        require(count > 0, 'empty product icon')
        for i in range(count):
            size, offset = struct.unpack_from('<II', icon, 6 + i * 16 + 8)
            actual = archive('x', '-so', '-tPE', app, rf'.rsrc\ICON\{i + 1}')
            require(actual == icon[offset:offset + size], 'installed icon differs from old product')
    return names


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--makensis', default=os.getenv('MAKENSIS', 'makensis'))
    parser.add_argument('--out', type=Path, required=True, help='new output directory')
    args = parser.parse_args()
    original = digest(args.exe)
    args.out.mkdir(parents=True, exist_ok=False)
    build = [sys.executable, '-B', Path(__file__).with_name('package.py'), '--exe', args.exe,
             '--makensis', args.makensis, '--out', args.out]
    result = json.loads(subprocess.check_output(build))
    setup, = args.out.iterdir()
    version = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf8'))['package']['version']
    require(setup.name == f'llmusage_{version}_x64-native.exe', 'unexpected package name')
    require(result['version'] == version and result['setup_sha256'] == digest(setup), 'installer identity')
    require(digest(args.exe) == result['source_sha256'] == original, 'source was modified')
    result['archive'] = inspect(setup, args.exe, result)
    print(json.dumps(result, indent=2))
