"""Read the real old and new `dash` screens on throwaway copies of the sealed edge DB."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time

import pywintypes
import win32console as console
import win32file

from workload import ROOT, digest, isolate, require, save


def console_device(name):
    handle = win32file.CreateFile(name, 0xc0000000, 3, None, 3, 0, None)
    return console.PyConsoleScreenBufferType(handle.Detach())


def screen():
    # CONOUT$ addresses the active buffer, including Crossterm's alternate screen.
    buf = console_device('CONOUT$')
    try:
        size = buf.GetConsoleScreenBufferInfo()['Size']
        pos = console.PyCOORDType(0, 0)
        return buf.ReadConsoleOutputCharacter(min(size.X * size.Y, 30000), pos)
    finally:
        buf.Close()


def read_dashboard(cli, db, root):
    env = isolate(root)
    shutil.copyfile(db, Path(env['LLMUSAGE_HOME']) / 'llmusage.db')
    subprocess.run([cli, 'lang', 'en'], env=env, capture_output=True, check=True)
    startup = subprocess.STARTUPINFO()
    startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    proc = subprocess.Popen([cli, 'dash'], startupinfo=startup, env=env,
                            creationflags=subprocess.CREATE_NEW_CONSOLE)
    try:
        end = time.monotonic() + 15
        while True:
            try:
                console.AttachConsole(proc.pid)
                break
            except pywintypes.error as error:
                # CreateProcess can return before conhost allocates the new console.
                if error.winerror != 6 or proc.poll() is not None or time.monotonic() >= end:
                    raise
                time.sleep(.05)
        expected = ['$0.38', 'gpt-5', '33.3%', '66.7%']
        while proc.poll() is None:
            text = screen()
            if all(item in text for item in expected):
                break
            require(time.monotonic() < end, 'Missing overview values: ' + repr(text.strip()[:3500]))
            time.sleep(.1)
        require(proc.poll() is None, 'Unexpected early exit')
        key = console.PyINPUT_RECORDType(console.KEY_EVENT)
        key.KeyDown, key.RepeatCount, key.VirtualKeyCode, key.Char = True, 1, ord('Q'), 'q'
        keyboard = console_device('CONIN$')
        try:
            keyboard.WriteConsoleInput([key])
        finally:
            keyboard.Close()
        require(proc.wait(timeout=8) == 0, 'Dashboard failed to close')
        return {'cli_sha256': digest(cli), 'overview': expected, 'exit': proc.returncode}
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        console.FreeConsole()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('old', 'new', 'db', 'out'):
        parser.add_argument('--' + option, type=lambda p: Path(p).resolve(), required=True)
    args = parser.parse_args()
    seal = json.loads((ROOT / 'docs/reports/spec-77/79-reopen.json').read_bytes())
    require(digest(args.db) == seal['input_sha256'], 'Expected the sealed #79 edge database')
    require(not args.out.exists() and not args.out.is_relative_to(args.db.parent), 'Expected new output')
    try:
        console.FreeConsole()
    except pywintypes.error as error:
        if error.winerror != 6:  # No inherited console, including a headless host.
            raise
    with TemporaryDirectory(prefix='llmusage-terminal-') as tmp:
        results = [read_dashboard(cli, args.db, Path(tmp) / name)
                   for name, cli in [('old', args.old), ('new', args.new)]]
    save(args.out, {'input_sha256': seal['input_sha256'], 'results': results})
