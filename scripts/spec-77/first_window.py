"""Exercise the unpackaged #81 Release window on an unlocked Windows desktop.

Requires 64-bit Python 3.11+, pywin32, Pillow, psutil >= 6, Windows PowerShell
5.1 and enough work area for the initial 1280 x 800 window at the current DPI.
Use the sealed #79 edge input, a trusted llmusage-native.exe and a NEW output
folder. Do not use the mouse/keyboard during the run. No global input or screen
capture: keys are queued only for the owned HWND and images come only
from PrintWindow. This is not installation, Mica or performance evidence.
"""

import argparse
import ctypes
import json
import os
import sqlite3
import struct
import subprocess
import sys
import threading
import time
from contextlib import closing, contextmanager
from ctypes import wintypes
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

import psutil
import win32api
import win32con as wc
import win32event
import win32gui as gui
import win32job
import win32process
from PIL import Image, ImageStat

REPORTS = Path(__file__).resolve().parents[2] / 'docs' / 'reports'
USER = ctypes.WinDLL('user32', use_last_error=True)
USER.PrintWindow.argtypes = (ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint)
GET_BITS = ctypes.windll.gdi32.GetBitmapBits
GET_BITS.argtypes = (ctypes.c_void_p, ctypes.c_long, ctypes.c_void_p)
USER.GetDpiForWindow.argtypes = (ctypes.c_void_p,)
USER.SetForegroundWindow.argtypes = (ctypes.c_void_p,)
USER.SetThreadDpiAwarenessContext.restype = ctypes.c_void_p
USER.SetThreadDpiAwarenessContext.argtypes = (ctypes.c_void_p,)
DWM = ctypes.WinDLL('dwmapi')
DWM.DwmGetWindowAttribute.argtypes = (ctypes.c_void_p, ctypes.c_uint, ctypes.c_void_p, ctypes.c_uint)


class GuiThreadInfo(ctypes.Structure):
    _fields_ = [('size', wintypes.DWORD), ('flags', wintypes.DWORD),
                ('active', wintypes.HWND), ('focus', wintypes.HWND),
                ('capture', wintypes.HWND), ('menu', wintypes.HWND),
                ('move', wintypes.HWND), ('caret', wintypes.HWND), ('rect', wintypes.RECT)]


def attribute(hwnd, key):
    result = ctypes.c_uint()
    if DWM.DwmGetWindowAttribute(hwnd, key, ctypes.byref(result), ctypes.sizeof(result)) == 0:
        return result.value
    return None


def contrast(image, mode, *, series=True):
    # Check solid foreground pixels, not edge antialiasing or CSS declarations.
    palette = ('18212b e7edf3 a3afbd 233242 82c0ff 233527 7cd18f' if mode == 'dark' else
               'ffffff 24303a 5c6b76 ebf5ff 1f6cb0 ebf8ec 317a45')
    sheet, ink, muted, blue_wash, blue, green_wash, green = [
        tuple(bytes.fromhex(c)) for c in palette.split()]
    pixels = {color for _, color in image.getcolors(image.width * image.height)}

    def light(color):
        def channel(x):
            x /= 255
            return x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4

        return sum(channel(c) * weight for c, weight in zip(color, (.2126, .7152, .0722)))

    ratios = {}
    for label, fg, bg in [('text', ink, sheet), ('secondary', muted, sheet),
                          ('input', blue, blue_wash), ('output', green, green_wash)]:
        if not series and label in ('input', 'output') and not (fg in pixels and bg in pixels):
            continue
        require(fg in pixels and bg in pixels, f'{label} palette missing in {mode} capture')
        low, high = sorted([light(fg), light(bg)])
        ratio = (high + .05) / (low + .05)
        require(ratio >= 4.5, f'{label} lacks contrast')
        ratios[label] = round(ratio, 3)
    return ratios

# Query only the supplied window's subtree. The focused element of the desktop
# might belong to an unrelated application; never query it, even on failure.
UIA = r'''
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$element = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]__HWND__)
if ($element.Current.ProcessId -ne __PID__) { throw 'UIA owner changed' }
# A refresh can destroy an element between FindAll and reading Current.
# Request properties with each element and reject any foreign owner.
$cache = [System.Windows.Automation.CacheRequest]::new()
foreach ($property in 'ProcessId','Name','ControlType','BoundingRectangle','IsKeyboardFocusable',
                       'HasKeyboardFocus','IsEnabled','IsOffscreen') {
    $key = $property + 'Property'
    $cache.Add([System.Windows.Automation.AutomationElement]::$key)
}
$cache.Add([System.Windows.Automation.SelectionItemPattern]::IsSelectedProperty)
$cache.Push()
try {
    $nodes = $element.FindAll([System.Windows.Automation.TreeScope]::Subtree,
                              [System.Windows.Automation.Condition]::TrueCondition)
} finally {
    $cache.Pop()
}
$items = foreach ($node in $nodes) {
    $c = $node.Cached
    if ($c.ProcessId -ne __PID__) { throw 'Unexpected UIA process' }
    $selected = $null
    if ($c.ControlType -eq [System.Windows.Automation.ControlType]::TabItem -or
        $c.ControlType -eq [System.Windows.Automation.ControlType]::ListItem) {
        $selected = $node.GetCachedPropertyValue([System.Windows.Automation.SelectionItemPattern]::IsSelectedProperty)
    }
    [ordered]@{role=$c.ControlType.ProgrammaticName; name=$c.Name;
               focusable=$c.IsKeyboardFocusable; focused=$c.HasKeyboardFocus;
               selected=$selected; enabled=$c.IsEnabled; offscreen=$c.IsOffscreen}
}
ConvertTo-Json -InputObject @($items) -Compress
'''


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def until(description, observe, timeout=10):
    deadline = time.monotonic() + timeout
    while True:
        value = observe()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise TimeoutError(description)
        time.sleep(0.08)


def check_exe(exe):
    # No CREATE_NO_WINDOW for the app: a console-subsystem regression must fail.
    require(exe.name.lower() == 'llmusage-native.exe', 'Expected the native Release binary, not an installer')
    with exe.open('rb') as f:
        f.seek(0x3C)
        f.seek(struct.unpack('<I', f.read(4))[0])
        require(f.read(6) == b'PE\0\0\x64\x86', 'Expected a Windows x64 executable')
        f.seek(24 + 68 - 6, 1)  # PE signature + COFF header + OptionalHeader.Subsystem
        require(f.read(2) == b'\x02\x00', 'Not a Windows GUI executable')


def prepare(args, work, receipt):
    sys.dont_write_bytecode = True
    os.environ.update(LLMUSAGE_BENCH_FIXTURE=str(args.db), LLMUSAGE_BENCH_OUTPUT=str(work))
    sys.path.insert(0, str(REPORTS / 'spec-69' / 'baseline-receipt' / 'drivers'))
    import common

    seal = json.loads((REPORTS / 'spec-77' / '79-reopen.json').read_text(encoding='utf-8'))
    receipt.update(input_sha256=common.digest(args.db), exe_sha256=common.digest(args.exe))
    require(receipt['input_sha256'] == seal['input_sha256'], 'Not the sealed #79 synthetic edge DB')
    require(not any(Path(str(args.db) + s).exists() for s in ('-wal', '-journal')), 'Unsealed input')
    env = common.isolate('native')
    for key in ('CODEX_HOME', 'CLAUDE_CONFIG_DIR', 'OPENCODE_CONFIG_DIR'):
        folder = work / 'credentials' / key
        folder.mkdir(parents=True)
        env[key] = str(folder)
    db = Path(env['LLMUSAGE_HOME']) / 'llmusage.db'
    with closing(sqlite3.connect(args.db.as_uri() + '?mode=ro&immutable=1', uri=True)) as source, \
            closing(sqlite3.connect(db)) as copy:
        source.backup(copy)
    return env, db


def change_one_token(db, delta):
    # Only the disposable copy. Keep the raw and 30-minute views consistent;
    # the UI must actually reread the store, not just repaint cached totals.
    with closing(sqlite3.connect(db)) as conn, conn:
        for table, where in (
            ('usage_event', "event_key='codex:exact'"),
            ('usage_bucket_30m', "source='codex' AND hour_start='2026-11-01T05:00:00Z'"),
        ):
            result = conn.execute(f'UPDATE {table} SET input_tokens=input_tokens+?, '
                                  f'total_tokens=total_tokens+? WHERE {where}', (delta, delta))
            require(result.rowcount == 1, f'Unexpected edge fixture in {table}')


@contextmanager
def launch(exe, env, *, legacy_webview=False):
    # Start suspended to contain even a short-lived WebView/console subprocess.
    # Closing this run's private job reaps its processes if any assertion fails.
    with closing(win32job.CreateJobObject(None, rf'Local\llmusage-81-{uuid4().hex}')) as job:
        info = win32job.JobObjectExtendedLimitInformation
        limits = win32job.QueryInformationJobObject(job, info)
        limits['BasicLimitInformation']['LimitFlags'] |= win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        win32job.SetInformationJobObject(job, info, limits)
        process, thread, pid, _ = win32process.CreateProcess(
            str(exe), subprocess.list2cmdline([str(exe)]), None, None, False,
            wc.CREATE_SUSPENDED | wc.CREATE_UNICODE_ENVIRONMENT, env, env['USERPROFILE'],
            win32process.STARTUPINFO())
        with closing(process), closing(thread):
            try:
                win32job.AssignProcessToJobObject(job, process)
            except Exception:
                win32api.TerminateProcess(process, 1)
                raise
            try:
                win32process.ResumeThread(thread)
                yield pid
                require(win32event.WaitForSingleObject(process, 8000) == win32event.WAIT_OBJECT_0,
                        f'PID {pid} did not exit cleanly')
            finally:
                # KILL_ON_JOB_CLOSE is asynchronous. Wait for the contained process to
                # release SQLite before TemporaryDirectory removes the disposable home.
                if win32event.WaitForSingleObject(process, 0) == win32event.WAIT_TIMEOUT:
                    win32job.TerminateJobObject(job, 1)
                    win32event.WaitForSingleObject(process, 8000)
            code = win32process.GetExitCodeProcess(process)
            require(code == 0, f'PID {pid} exited with {code}')
            # The process handle can signal before job accounting reflects its exit.
            info = win32job.JobObjectBasicAccountingInformation
            until('Resident process', lambda: not win32job.QueryInformationJobObject(job, info)['ActiveProcesses'])
            total = win32job.QueryInformationJobObject(job, info)['TotalProcesses']
            if legacy_webview:
                require(total > 1, 'Missing legacy renderer')
            else:
                require(total == 1, 'Unexpected child process')


def windows(pid):
    matches = []

    def visit(hwnd, _):
        if win32process.GetWindowThreadProcessId(hwnd)[1] == pid and gui.IsWindowVisible(hwnd):
            # Windows hosts two input indicators in the process on a private
            # desktop. Neither is an app window, dialog or valid input target.
            if gui.GetClassName(hwnd) in ('UAC_InputIndicatorOverlayWnd', 'UAC Input Indicator') \
                    and not gui.GetWindowText(hwnd):
                return True
            matches.append(hwnd)
        return True

    gui.EnumWindows(visit, None)
    return matches


def work_area(dpi):
    # Read existing monitor settings only; never reconfigure the user's display.
    query = ctypes.WinDLL('shcore').GetDpiForMonitor
    query.argtypes = (ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)
    available = []
    for monitor, _, _ in win32api.EnumDisplayMonitors():
        x, y = ctypes.c_uint(), ctypes.c_uint()
        if query(int(monitor), 0, ctypes.byref(x), ctypes.byref(y)) == 0:
            available.append(x.value)
            if x.value == y.value == dpi:
                return win32api.GetMonitorInfo(monitor)['Work']
    raise RuntimeError(f'No display at {dpi} DPI; connected monitors: {available}')


@contextmanager
def foreground_launcher(cua_socket):
    # Give the launcher a normal foreground window, just like Explorer. Never
    # activate the tested HWND for it, including on restart and duplicate launch.
    ready = threading.Event()
    launchers = []

    def pump():
        for i in range(2):
            hwnd = gui.CreateWindowEx(0, 'STATIC', f'llmusage test launcher {i + 1}', wc.WS_OVERLAPPEDWINDOW,
                                      60 + 320 * i, 60, 315, 100, 0, 0, 0, None)
            gui.ShowWindow(hwnd, wc.SW_SHOWNOACTIVATE)
            launchers.append(hwnd)
        ready.set()
        gui.PumpMessages()

    thread = threading.Thread(target=pump, daemon=True)
    thread.start()
    require(ready.wait(5), 'Could not create foreground launcher')
    try:
        hwnd = launchers[0]
        require(win32process.GetWindowThreadProcessId(hwnd)[1] == os.getpid(), 'Launcher owner changed')
        if gui.GetForegroundWindow() != hwnd and not USER.SetForegroundWindow(hwnd) and cua_socket:
            target = json.dumps({'pid': os.getpid(), 'window_id': hwnd, 'session': 'llmusage-launch'})
            subprocess.run(['cua-driver', 'call', '--socket', cua_socket, 'bring_to_front', target],
                           check=True, stdout=subprocess.DEVNULL, timeout=10)
        until('Test launcher not foreground', lambda: gui.GetForegroundWindow() == hwnd)
        yield launchers
    finally:
        win32api.PostThreadMessage(thread.native_id, wc.WM_QUIT, 0, 0)
        thread.join(3)
        require(not thread.is_alive(), 'Launcher did not exit')


def startup_mutex(hwnd):
    # Use only the profile property on our disposable application's HWND.
    names = []

    def visit(window, key, value, _):
        if value == window and str(key).startswith('Local\\llmusage.gpui.'):
            names.append(key)
        return True

    gui.EnumPropsEx(hwnd, visit, None)
    name, = names
    return name


@contextmanager
def delayed_launch(exe, env, mutex_name, launchers):
    # The process opens its startup mutex after observing foreground. Wait for
    # its handle, not an arbitrary sleep, before switching our own two windows.
    def handle_count():
        # PUBLIC_OBJECT_BASIC_INFORMATION: Attributes, GrantedAccess, HandleCount, ...
        info = (wintypes.ULONG * 14)()
        status = ctypes.windll.ntdll.NtQueryObject(ctypes.c_void_p(int(lock)), 0, ctypes.byref(info),
                                                  ctypes.sizeof(info), None)
        require(status == 0, 'Could not inspect the isolated startup mutex')
        return info[2]

    original = gui.GetForegroundWindow()
    require(original in launchers, 'Launcher lost foreground before delayed invocation')
    other, = (hwnd for hwnd in launchers if hwnd != original)
    with closing(win32event.CreateMutex(None, True, mutex_name)) as lock:
        require(handle_count() == 1, 'Unexpected owner of the isolated startup mutex')
        with launch(exe, env) as pid:
            until('Launch did not reach the startup lock', lambda: handle_count() == 2)
            require(gui.GetForegroundWindow() == original and
                    win32process.GetWindowThreadProcessId(other)[1] == os.getpid() and
                    USER.SetForegroundWindow(other), 'Could not switch test windows')
            until('Test window switch failed', lambda: gui.GetForegroundWindow() == other)
            win32event.ReleaseMutex(lock)
            yield pid, other


class Window:
    def __init__(self, pid, env, out, receipt, *, interactive=True):
        self.interactive = interactive
        self.app = psutil.Process(pid)
        self.out, self.env, self.receipt = out, env, receipt

        def find():
            require(self.app.is_running(), 'Process quit before showing its window')
            return [h for h in windows(pid) if gui.GetWindowText(h) == 'llmusage']

        self.hwnd, = until('No llmusage window', find, timeout=20)
        self.thread, _ = win32process.GetWindowThreadProcessId(self.hwnd)
        self.ps = Path(env['SYSTEMROOT']) / 'System32/WindowsPowerShell/v1.0/powershell.exe'
        self.query = UIA.replace('__HWND__', str(self.hwnd)).replace('__PID__', str(pid))
        self.dpi = USER.GetDpiForWindow(self.hwnd)
        require(self.dpi, 'Could not read DPI')
        receipt['launches'].append({'pid': pid, 'hwnd': self.hwnd, 'dpi': self.dpi,
                                    'initial_client': self.size(), 'initial_outer': self.outer()})
        if interactive:
            until('Window not foreground after launch', self.active)

    def owned(self):
        return (self.app.is_running() and not gui.IsIconic(self.hwnd)
                and tuple(win32process.GetWindowThreadProcessId(self.hwnd)) == (self.thread, self.app.pid))

    def active(self):
        return self.owned() and gui.GetForegroundWindow() == self.hwnd

    def input_state(self):
        info = GuiThreadInfo()
        info.size = ctypes.sizeof(info)
        require(USER.GetGUIThreadInfo(self.thread, ctypes.byref(info)), 'Cannot inspect target input queue')
        return info.active == self.hwnd, info.focus == self.hwnd

    def expect_background(self, step, other):
        until(f'{step}: window not restored', self.owned)
        nodes = self.snapshot()
        active, focus = self.input_state()
        proof = {'step': step, 'launcher_kept': gui.GetForegroundWindow() == other,
                 'active': active, 'keyboard_focus': focus, 'uia': nodes}
        self.receipt['steps'].append(proof)
        require(proof['launcher_kept'] and not active and not focus and not any(n['focused'] for n in nodes),
                f'{step}: delayed launch stole focus')

    def check(self):
        require(self.active() if self.interactive else self.owned(), 'Target window lost focus or changed owner')
        require(windows(self.app.pid) == [self.hwnd], 'Unexpected visible window')
        require(gui.GetWindowText(self.hwnd) == 'llmusage', 'Unexpected window title')
        require(not any(s.status == psutil.CONN_LISTEN for s in self.app.net_connections('tcp')),
                'Unexpected TCP listener')
        require(not any('webview2' in Path(m.path).name.lower() for m in self.app.memory_maps()),
                'Unexpected WebView2 module')

    def snapshot(self):
        require(self.owned(), 'Lost target before UIA inspection')
        raw = subprocess.run([self.ps, '-NoProfile', '-NonInteractive', '-Command', self.query],
                             cwd=self.env['USERPROFILE'], env=self.env, capture_output=True,
                             creationflags=subprocess.CREATE_NO_WINDOW, timeout=8)
        require(not raw.returncode, f'UIA query failed: {raw.stderr.decode("utf-8", "replace")}')
        return json.loads(raw.stdout.decode('utf-8-sig'))

    def expect(self, step, target, *, english=False, light=False, total='3,028'):
        names = (['Overview', 'Refresh', '中文', 'Dark mode' if light else 'Light mode'] if english
                 else ['总览', '刷新', 'English', '深色模式' if light else '浅色模式'])
        expected = [total, '63', '96', '3 / 96', '$0.375 · ' + ('Partial' if english else '部分计价')]
        expected += ['All sources', 'All time'] if english else ['全部来源', '全部时间']
        proof = {'step': step}
        self.receipt['steps'].append(proof)

        def matches():
            nodes = self.snapshot()
            proof['uia'] = nodes
            if self.interactive:
                proof['foreground'] = self.active()
                require(proof['foreground'], f'{step}: foreground lost; no further keyboard input')
                proof['active'], proof['keyboard_focus'] = self.input_state()
            controls = [n for n in nodes if n['role'] in ('ControlType.TabItem', 'ControlType.Button')
                        and n['name'] in names]
            text = [n['name'] for n in nodes if not n['offscreen']]
            return ([n['name'] for n in controls] == names
                    and all(n['focusable'] and n['enabled'] and not n['offscreen'] for n in controls)
                    and controls[0]['role'] == 'ControlType.TabItem' and controls[0]['selected'] is True
                    and all(n['role'] == 'ControlType.Button' for n in controls[1:])
                    and (not self.interactive or (proof['active'] and proof['keyboard_focus'] and
                         [n['name'] for n in nodes if n['focused']] == [target]))
                    and any(name.startswith('Time zone · ' if english else '时区 · ') for name in text)
                    and all(value in text for value in expected))

        until(f'{step}: expected {names}, focus {target}, summary {expected}; see receipt', matches)
        self.check()

    @contextmanager
    def hold_modifier(self, modifier):
        if modifier is None:
            yield
            return
        require(self.active(), 'Not attaching to an inactive target')
        origin = win32api.GetCurrentThreadId()
        gui.PeekMessage(0, 0, 0, 0)  # AttachThreadInput requires a message queue.
        win32process.AttachThreadInput(origin, self.thread, True)
        try:
            require(gui.GetFocus() == self.hwnd, 'Unexpected keyboard focus HWND')
            state = (ctypes.c_ubyte * 256)()
            require(USER.GetKeyboardState(state), 'Cannot read input queue')
            pressed = type(state).from_buffer_copy(state)
            pressed[modifier] |= 0x80
            pressed[wc.VK_LSHIFT if modifier == wc.VK_SHIFT else wc.VK_LCONTROL] |= 0x80
            require(USER.SetKeyboardState(pressed), 'Cannot set input queue')
            try:
                yield
            finally:
                require(USER.SetKeyboardState(state), 'Cannot restore input queue')
        finally:
            win32process.AttachThreadInput(origin, self.thread, False)

    def press(self, vk, step, target, *, modifier=None, **options):
        # GPUI reads GetKeyState when dequeuing the key. WaitForInputIdle does
        # not acknowledge individual messages. Hold until UIA sees the effect.
        with self.hold_modifier(modifier):
            require(self.active() and all(self.input_state()), 'Target changed before keydown')
            bits = 1 | (win32api.MapVirtualKey(vk, 0) << 16)
            gui.PostMessage(self.hwnd, wc.WM_KEYDOWN, vk, bits)
            gui.PostMessage(self.hwnd, wc.WM_KEYUP, vk, bits | 0xC0000000)
            self.expect(step, target, **options)

    def size(self):
        return gui.GetClientRect(self.hwnd)[2:]

    def outer(self):
        left, top, right, bottom = gui.GetWindowRect(self.hwnd)
        return right - left, bottom - top

    def pixels(self, width):
        return round(width * self.dpi / 96), round(800 * self.dpi / 96)

    def move_to_display(self, display):
        if display is None:
            return
        dpi, (left, top, _, _) = display
        if self.dpi != dpi:
            self.check()
            gui.SetWindowPos(self.hwnd, 0, left + 24, top + 24, 0, 0,
                             wc.SWP_NOSIZE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
            until('Window did not adopt monitor DPI', lambda: self.owned() and
                  USER.GetDpiForWindow(self.hwnd) == dpi)
            self.dpi = USER.GetDpiForWindow(self.hwnd)
        self.receipt['launches'][-1]['verified_dpi'] = self.dpi

    def resize(self, width):
        self.check()
        w, h = self.pixels(width)
        cw, ch = self.size()
        ow, oh = self.outer()
        gui.SetWindowPos(self.hwnd, 0, 0, 0, w + ow - cw, h + oh - ch,
                         wc.SWP_NOMOVE | wc.SWP_NOZORDER | wc.SWP_NOACTIVATE)
        until(f'Client did not resize to {w} x {h}', lambda: self.size() == (w, h))

    def unobscured(self):
        if not self.active() or attribute(self.hwnd, 14) != 0:
            return False
        x, y = gui.ClientToScreen(self.hwnd, (0, 0))
        w, h = self.size()
        bounds = win32api.GetMonitorInfo(win32api.MonitorFromWindow(self.hwnd))['Monitor']
        if not (bounds[0] <= x and bounds[1] <= y and x + w <= bounds[2] and y + h <= bounds[3]):
            return False
        # Only compare geometry, never read another window's content or title.
        other = gui.GetWindow(self.hwnd, wc.GW_HWNDPREV)
        while other:
            if gui.IsWindowVisible(other) and not gui.IsIconic(other) and not attribute(other, 14):
                left, top, right, bottom = gui.GetWindowRect(other)
                if max(left, x) < min(right, x + w) and max(top, y) < min(bottom, y + h):
                    return False
            other = gui.GetWindow(other, wc.GW_HWNDPREV)
        return True

    def maximize_restore(self):
        self.check()
        before = self.size()
        gui.PostMessage(self.hwnd, wc.WM_SYSCOMMAND, wc.SC_MAXIMIZE, 0)
        until('Maximize failed', lambda: gui.GetWindowPlacement(self.hwnd)[1] == wc.SW_SHOWMAXIMIZED)
        self.check()
        gui.PostMessage(self.hwnd, wc.WM_SYSCOMMAND, wc.SC_RESTORE, 0)
        until('Restore failed', lambda: self.size() == before and
              gui.GetWindowPlacement(self.hwnd)[1] == wc.SW_SHOWNORMAL)
        self.receipt['maximize_restore'] = True

    def capture(self, width, mode, panel=None):
        self.check()
        w, h = self.pixels(width)
        require(self.size() == (w, h), f'Expected {w} x {h} client, got {self.size()}')
        clear = self.interactive and self.unobscured()
        backdrop = attribute(self.hwnd, 38)
        caption = attribute(self.hwnd, 20)
        dc = gui.GetWindowDC(self.hwnd)
        target = gui.CreateCompatibleDC(dc)
        bitmap = gui.CreateCompatibleBitmap(dc, w, h)
        previous = gui.SelectObject(target, bitmap)
        try:
            require(self.owned(), 'Window lost before capture')
            # PW_CLIENTONLY | PW_RENDERFULLCONTENT; no desktop BitBlt fallback.
            require(USER.PrintWindow(self.hwnd, target, 3), 'PrintWindow failed')
            pixels = ctypes.create_string_buffer(w * h * 4)
            require(GET_BITS(int(bitmap), len(pixels), pixels) == len(pixels), 'Expected 32-bit device pixels')
            image = Image.frombytes('RGB', (w, h), pixels, 'raw', 'BGRX')
        finally:
            gui.SelectObject(target, previous)
            gui.DeleteObject(bitmap)
            gui.DeleteDC(target)
            gui.ReleaseDC(self.hwnd, dc)
        levels = ImageStat.Stat(image.convert('L'))
        require(levels.stddev[0] > 5, 'Blank window capture')
        require((levels.mean[0] > 128) == (mode == 'light'), f'Expected rendered {mode} theme')
        prefix = f'{panel}-' if panel else ''
        name = f'{prefix}{mode}-{width}x800.png'
        image.save(self.out / name)
        self.receipt['images'].append({'file': name, 'client_px': [w, h], 'mean_luma': levels.mean[0],
                                       'contrast': contrast(image, mode, series=panel is None),
                                       'foreground_clear': clear and self.unobscured(),
                                       'dwm_backdrop': backdrop, 'dwm_dark_caption': caption})

    def minimize(self, launchers):
        self.check()
        gui.PostMessage(self.hwnd, wc.WM_SYSCOMMAND, wc.SC_MINIMIZE, 0)
        until('Window failed to minimize', lambda: gui.IsIconic(self.hwnd))
        until('Launcher not foreground after minimize', lambda: gui.GetForegroundWindow() in launchers)

    def wake(self, exe):
        with launch(exe, self.env) as duplicate:
            self.receipt.setdefault('duplicate_pids', []).append(duplicate)
        until('Second invocation did not restore and focus the original HWND', self.active)
        self.check()

    def close(self):
        self.check()
        gui.PostMessage(self.hwnd, wc.WM_CLOSE, 0, 0)


def structure(args, env, db, receipt):
    # This lane never requests foreground or sends keys. It is not a substitute
    # for exercise(), the installed-window matrix, or foreground DWM/frame checks.
    for locale, theme in [('zh', 'dark'), ('en', 'light')]:
        prefs = db.parent / 'desktop.json'
        if locale == 'en':
            prefs.write_text(json.dumps({'locale': locale, 'theme': theme}), encoding='utf-8')
        with launch(args.exe, env) as pid:
            app = Window(pid, env, args.out, receipt, interactive=False)
            app.move_to_display(args.display)
            for width in (1280, 720, 1600):
                app.resize(width)
                app.expect(f'{theme} {width}', None, english=locale == 'en', light=theme == 'light')
                app.capture(width, theme)
            app.close()

    prefs.write_bytes(b'{"theme":')
    db.unlink()
    cases = [
        ('empty', '还没有用量记录。同步后，选择“刷新”查看。'),
        ('newer', '此数据库需要更新版本的 llmusage。未写入数据。'),
        ('unreadable', '无法读取本地数据库。请检查文件和权限后刷新。'),
    ]
    for scenario, message in cases:
        if scenario == 'newer':
            with closing(sqlite3.connect(db)) as conn, conn:
                conn.execute("UPDATE meta SET value='999999' WHERE key='schema_version'")
        if scenario == 'unreadable':
            db.write_bytes(b'not SQLite')
        before = db.read_bytes() if db.exists() else None
        with launch(args.exe, env) as pid:
            app = Window(pid, env, args.out, receipt, interactive=False)
            app.move_to_display(args.display)
            proof = {'step': scenario}
            receipt['steps'].append(proof)

            def matches():
                proof['uia'] = app.snapshot()
                names = [n['name'] for n in proof['uia'] if not n['offscreen']]
                return message in names and any('原文件已保留' in n for n in names)

            until(scenario, matches)
            app.close()
        require(prefs.read_bytes() == b'{"theme":', 'Damaged preferences overwritten')
        if before is not None:
            require(db.read_bytes() == before, 'Unsupported database modified')


def exercise(args, env, db, receipt, launchers):
    with launch(args.exe, env) as pid:
        app = Window(pid, env, args.out, receipt)
        app.expect('First launch', '总览')
        mutex_name = startup_mutex(app.hwnd)
        require(app.pixels(1280) in (app.size(), app.outer()), 'Expected initial 1280 x 800 window')
        app.move_to_display(args.display)
        if app.size() != app.pixels(1280):
            app.resize(1280)
        if args.display:
            app.expect('Overview after display selection', '总览')
        app.capture(1280, 'dark')
        app.maximize_restore()
        app.expect('Restored caption bounds', '总览')
        app.press(wc.VK_TAB, 'Tab to records without changing pages', '用量记录')
        app.press(wc.VK_TAB, 'Shift+Tab to Overview', '总览', modifier=wc.VK_SHIFT)
        app.resize(720)
        app.expect('Narrow layout', '总览')
        app.capture(720, 'dark')
        for name in ('用量记录', '会话', '行为分析', '用量分析', '运行状态', '额度', '收起导航', '同步'):
            app.press(wc.VK_TAB, f'Tab to {name} at 720', name)
        app.press(wc.VK_TAB, 'Tab to Refresh at 720', '刷新')
        change_one_token(db, 1)
        app.press(ord('R'), 'Ctrl+R reads updated input', '刷新', modifier=wc.VK_CONTROL, total='3,029')
        change_one_token(db, -1)
        app.press(wc.VK_RETURN, 'Enter on Refresh reads restored input', '刷新')
        app.press(wc.VK_TAB, 'Tab to language', 'English')
        app.press(ord('L'), 'Ctrl+L', '中文', modifier=wc.VK_CONTROL, english=True)
        app.press(wc.VK_TAB, 'Tab to theme', 'Light mode', english=True)
        app.press(ord('T'), 'Ctrl+T', 'Dark mode', modifier=wc.VK_CONTROL, english=True, light=True)
        app.capture(720, 'light')
        app.press(wc.VK_SPACE, 'Space selects dark mode', 'Light mode', english=True)
        app.press(wc.VK_SPACE, 'Space selects light mode', 'Dark mode', english=True, light=True)
        app.minimize(launchers)
        app.wake(args.exe)
        app.expect('Restored by second invocation', 'Dark mode', english=True, light=True)
        app.minimize(launchers)
        for case in ('minimized', 'visible'):
            with delayed_launch(args.exe, env, mutex_name, launchers) as (_, other):
                pass
            app.expect_background(f'Delayed wake ({case})', other)
        app.wake(args.exe)
        app.expect('Reactivate without resetting focus', 'Dark mode', english=True, light=True)
        app.resize(1280)
        app.expect('Wide layout', 'Dark mode', english=True, light=True)
        app.capture(1280, 'light')
        app.close()
    until('Launcher not foreground after close', lambda: gui.GetForegroundWindow() in launchers)
    with delayed_launch(args.exe, env, mutex_name, launchers) as (pid, other):
        app = Window(pid, env, args.out, receipt, interactive=False)
        app.expect('Delayed startup rendered', None, english=True, light=True)
        app.expect_background('Delayed startup', other)
        app.close()
    with launch(args.exe, env) as pid:
        app = Window(pid, env, args.out, receipt)
        app.move_to_display(args.display)
        app.expect('Saved locale and theme after clean restart', 'Overview', english=True, light=True)
        app.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cua-socket', help='Optional Cua Driver pipe for the test launcher only')
    parser.add_argument('--structure-only', action='store_true', help='No foreground or input tests')
    parser.add_argument('--scale', type=int, choices=[100, 125, 150],
                        help='Require an attached monitor at this actual Windows display scale')
    for key in ('exe', 'db', 'out'):
        parser.add_argument('--' + key, type=lambda p: Path(p).resolve(), required=True)
    args = parser.parse_args()
    if args.out.is_relative_to(args.db.parent):
        parser.error('Choose a new output directory outside the sealed fixture directory')
    check_exe(args.exe)
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'windows': sys.getwindowsversion().build, 'python': sys.version,
               'lane': 'structure' if args.structure_only else 'foreground',
               'launches': [], 'steps': [], 'images': []}
    try:
        require(USER.SetThreadDpiAwarenessContext(-4), 'Per-monitor DPI awareness unavailable')
        args.display = None
        if args.scale:
            dpi = round(96 * args.scale / 100)
            receipt['requested_dpi'] = dpi
            args.display = dpi, work_area(dpi)
        with TemporaryDirectory(prefix='llmusage-81-') as root:
            env, db = prepare(args, Path(root), receipt)
            if args.structure_only:
                structure(args, env, db, receipt)
            else:
                with foreground_launcher(args.cua_socket) as launchers:
                    exercise(args, env, db, receipt, launchers)
        receipt['passed'] = True
    finally:
        (args.out / 'receipt.json').write_text(json.dumps(receipt, indent=2, ensure_ascii=False) + '\n',
                                               encoding='utf-8')


if __name__ == '__main__':
    main()
