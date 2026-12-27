"""Observe the real foreground client, not a DOM event, hidden HWND or a paint request."""
import ctypes
import json
import subprocess
from ctypes import wintypes
from datetime import UTC, datetime
from pathlib import Path
from time import perf_counter, sleep
from urllib.parse import urlencode

import probe
import psutil
from PIL import Image, ImageGrab
from workload import CLOCK, require, save

RANGES = ('7d', '30d', 'all')
NAV = ('records.first', 'overview', 'records.hot', 'sessions', 'duration', 'recent.2', 'return')


def matches(frame, reference, boxes):
    require(boxes and frame.size == reference.size, 'missing or mismatched calibrated region')
    for box in boxes:
        l, t, r, b = box
        require(0 <= l < r <= frame.width and 0 <= t < b <= frame.height, 'offscreen reference')
        if frame.crop(box).tobytes() != reference.crop(box).tobytes():
            return False
    return True


def foreground(pid):
    user = ctypes.windll.user32
    hwnd = user.GetForegroundWindow()
    owner = wintypes.DWORD()
    user.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
    if owner.value != pid or not user.IsWindowVisible(hwnd) or user.IsIconic(hwnd):
        return None
    rect = wintypes.RECT()
    origin = wintypes.POINT()
    require(user.GetClientRect(hwnd, ctypes.byref(rect)) and user.ClientToScreen(hwnd, ctypes.byref(origin)),
            'cannot read client area')
    return (hwnd, user.GetDpiForWindow(hwnd), origin.x, origin.y, rect.right, rect.bottom)


def capture(pid, target):
    require(foreground(pid) == target, 'foreground or geometry changed')
    _, _, x, y, w, h = target
    frame = ImageGrab.grab((x, y, x + w, y + h), include_layered_windows=True)
    at = perf_counter()
    require(foreground(pid) == target, 'lost foreground during capture')
    return frame, at


def point(pid, target, xy):
    user = ctypes.windll.user32
    _, _, x, y, w, h = target
    dx, dy = xy
    require(0 <= dx < w and 0 <= dy < h, 'input outside client')
    pt = wintypes.POINT(x + dx, y + dy)
    require(user.SetCursorPos(pt.x, pt.y), 'cannot place cursor')
    require(foreground(pid) == target and user.GetAncestor(user.WindowFromPoint(pt), 2) == target[0],
            'covered input target')


def wait_correct(process, target, reference, entry, start, output, key, frames):
    feedback = entry.get('feedback', [])
    content = entry['content']
    require(content and (feedback or key == 'cold'), 'need positive feedback and content markers')
    previous = start
    while probe.elapsed(start) < 15000:
        frame, at = capture(process.pid, target)
        delta = (at - start) * 1000
        if not feedback or matches(frame, reference, feedback):
            if feedback and key + '.feedback' not in output:
                output[key + '.feedback'] = delta
                frames[key + '.feedback'] = (frame, feedback, previous, at)
            if matches(frame, reference, content):
                output[key] = delta
                frames[key] = (frame, feedback + content, previous, at)
                return at
        previous = at
    raise TimeoutError(key)


def click(process, target, template, key, row, frames):
    entry, reference = template
    user = ctypes.windll.user32
    if 'scroll' in entry:
        x, y, notches = entry['scroll']
        point(process.pid, target, (x, y))
        user.mouse_event(0x800, 0, 0, notches * 120, 0)
        sleep(.5)
    point(process.pid, target, entry['click'])
    before, _ = capture(process.pid, target)
    require(not matches(before, reference, entry['feedback']), key + ' feedback already visible')
    require(not matches(before, reference, entry['content']), key + ' content already visible')
    point(process.pid, target, entry['click'])
    start = perf_counter()
    user.mouse_event(2, 0, 0, 0, 0)
    user.mouse_event(4, 0, 0, 0, 0)
    wait_correct(process, target, reference, entry, start, row['ms'], key, frames)


def memory(process, target, anchor, private_tree):
    samples = []
    for second in range(5, 11):
        sleep(max(0, anchor + second - perf_counter()))
        require(foreground(process.pid) == target, 'lost stable foreground')
        offset = perf_counter() - anchor
        require(second <= offset < second + .1, 'missed memory sample')
        samples.append({'second': second, 'offset': offset, 'private': private_tree(process)})
    return samples


def calibrate(process, layout, args, actions):
    """Capture supervised reference images, never reuse these as timed samples."""
    user = ctypes.windll.user32
    layout.mkdir(parents=True, exist_ok=False)
    plan = {'profile': args.profile, 'kind': args.kind, 'outer_size': args.outer_size}

    def mark(key):
        deadline = perf_counter() + 180
        while process.is_running() and perf_counter() < deadline:
            if foreground(process.pid) and user.GetAsyncKeyState(key) & 0x8000:
                while user.GetAsyncKeyState(key) & 0x8000:
                    sleep(.02)
                return
            sleep(.02)
        raise TimeoutError('calibration key')

    print('Verify the full overview, then press F9.', flush=True)
    mark(0x78)
    target = foreground(process.pid)
    _, dpi, x, y, w, h = target
    plan.update(client_px=[w, h], dpi=dpi)
    for key in ('cold', *actions):
        entry = plan[key] = {}
        if key != 'cold':
            print(key, 'F8 at control, click, F9 on independently verified result.', flush=True)
            mark(0x77)
            pt = wintypes.POINT()
            require(user.GetCursorPos(ctypes.byref(pt)), 'cursor unavailable')
            entry['click'] = [pt.x - x, pt.y - y]
            mark(0x78)
        frame, _ = capture(process.pid, target)
        frame.save(layout / (key + '.png'))
        save(layout / 'plan.json', plan)
    print('Mark feedback/content rectangles and scroll offsets in plan.json before replay.', flush=True)


def measure(args, work, row, env, cli, private_tree, peak):
    user = ctypes.windll.user32
    user.SetThreadDpiAwarenessContext(ctypes.c_void_p(-4))
    native = args.kind == 'native'
    side = row['side']
    layout = getattr(args, side + '_layout')
    actions = RANGES + NAV if native else RANGES
    if not args.calibrate:
        plan = json.loads((layout / 'plan.json').read_bytes())
        templates = {key: (plan[key], Image.open(layout / (key + '.png')).convert('RGB'))
                     for key in ('cold', *actions)}
        require(plan['profile'] == args.profile and plan['kind'] == args.kind, 'wrong optical calibration')
    require(datetime.now(UTC).date().isoformat() == CLOCK[:10] and datetime.now().astimezone().utcoffset().total_seconds() == 0,
            'fix the disposable guest clock and timezone first')
    if native:
        save(Path(env['LLMUSAGE_HOME']) / 'desktop.json', {'theme': 'dark', 'locale': 'en',
             'auto_refresh_ms': 0, 'window': 'all', 'range_preset': 'all', 'filter': {'timezone': 'UTC'}})
        command = [getattr(args, side + '_host')]
    frames = {}

    def drive():
        start = perf_counter()
        with subprocess.Popen(command, env=env, cwd=work, stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
            try:
                process = psutil.Process(proc.pid)
                if args.calibrate:
                    calibrate(process, layout, args, actions)
                    hwnd = foreground(proc.pid)[0]
                    require(user.PostMessageW(hwnd, 0x10, 0, 0), 'close failed')
                    proc.wait(timeout=10)
                    return
                with peak(process, row, args.profile == 'stress'):
                    while True:
                        target = foreground(proc.pid)
                        require(proc.poll() is None and probe.elapsed(start) < 15000, 'no foreground client')
                        if target and list(target[-2:]) == plan['client_px']:
                            break
                        sleep(.005)
                    hwnd, dpi, x, y, w, h = target
                    require(dpi == plan['dpi'] and x >= 0 and y >= 0 and x + w <= user.GetSystemMetrics(0)
                            and y + h <= user.GetSystemMetrics(1), 'wrong DPI or clipped client')
                    row.update(client_px=[w, h], dpi=dpi, visible_ms=probe.elapsed(start))
                    entry, reference = templates['cold']
                    anchor = wait_correct(process, target, reference, entry, start, row['ms'], 'cold', frames)
                    if native:
                        row['stable'] = memory(process, target, anchor, private_tree)
                    for key in actions:
                        click(process, target, templates[key], key, row, frames)
                    if native:
                        # The external writer and HTTP driver are not children of the measured desktop.
                        with probe.server(cli, work, env) as (_, conn):
                            def concurrent_click():
                                click(process, target, templates['7d'], 'during-sync', row, frames)
                            probe.sync(conn, 10 if args.profile == 'stress' else 1, row, concurrent_click)
                require(user.PostMessageW(hwnd, 0x10, 0, 0), 'close failed')
                proc.wait(timeout=10)
            finally:
                if proc.poll() is None:
                    proc.terminate()
                proc.wait(timeout=5)

    try:
        if native:
            drive()
        else:
            with probe.server(cli, work, env) as (_, conn):
                url = f'http://127.0.0.1:{conn.port}/?' + urlencode(probe.BASE)
                command = [args.browser, '--app=' + url, '--no-first-run', '--no-default-browser-check',
                           '--disable-background-networking', '--disable-sync', '--disable-background-mode',
                           '--user-data-dir=' + str(work / 'browser'),
                           '--window-size=' + (args.outer_size if args.calibrate else plan['outer_size'])]
                drive()
    finally:
        folder = args.output / f"{row['round']:03}-{side}"
        folder.mkdir()
        intervals = row['capture_intervals_ms'] = {}
        for name, (frame, boxes, before, after) in frames.items():
            intervals[name] = (after - before) * 1000
            for i, box in enumerate(boxes):
                frame.crop(box).save(folder / f'{name}-{i}.png')
