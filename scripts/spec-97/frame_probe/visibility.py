"""Cover the first displayed result without waiting for UIA window discovery."""

import itertools
import threading
from contextlib import contextmanager
from time import perf_counter_ns as now
from time import sleep

# Only the first 1280x800 overview needs this overlap. A later observation
# never proves an earlier frame, regardless of when the application started.
_current = threading.local()


def coverage_start(launch, early, normal):
    if not early or early.get("handover") is not True or "lost_ns" in early:
        return normal
    if any(early.get(k) != launch[k] for k in ("pid", "hwnd", "dpi", "initial_client")):
        return normal
    times = early.get("checks_ns")
    if not times or not all(type(t) is int and t > 0 for t in times):
        return normal
    if not times[0] < normal <= times[-1]:
        return normal
    if any(not 0 < b - a <= 10_000_000 for a, b in itertools.pairwise(times)):
        return normal
    return times[0]


def handover():
    event = getattr(_current, "handover", None)
    if event:
        event.set()


def observe(pid, result, ready, stop):
    import psutil
    import win32gui as gui
    import win32process
    from first_window import USER, Window

    from frames import IdleGate, desktop_idle, visible

    class Foreground(Window):
        """Read only the owned HWND. Do not enumerate titles or initialize UIA."""

        def __init__(self, hwnd, thread):
            self.app = psutil.Process(pid)
            self.thread, self.hwnd = thread, hwnd
            self.dpi = USER.GetDpiForWindow(hwnd)

    try:
        gate = IdleGate(*desktop_idle(), reserved=True)
        while not ready.is_set() and not stop.is_set():
            sleep(0.002)
            hwnd = gui.GetForegroundWindow()
            if not hwnd or not gui.IsWindowVisible(hwnd):
                continue
            thread, owner = win32process.GetWindowThreadProcessId(hwnd)
            if owner != pid:
                continue
            win = Foreground(hwnd, thread)
            client = win.pixels(1280)
            if not win.dpi or win.size() != client:
                continue
            # Windows can expose the HWND before the application receives focus.
            # Wait for a full positive check before starting the interval.
            if not all(win.input_state()) or not win.unobscured():
                result["awaiting_focus_ns"] = now()
                continue
            result.update(
                pid=pid,
                hwnd=hwnd,
                dpi=win.dpi,
                initial_client=list(client),
                checks_ns=[],
            )
            while not stop.is_set():
                # Sample after the primary guard has started, too. No inferred gap.
                overlap = ready.is_set()
                visible(win, gate)
                if win.size() != client or not gui.IsWindowVisible(hwnd):
                    raise RuntimeError("lost initial client")
                result["checks_ns"].append(now())
                if overlap:
                    result["handover"] = True
                    return
                sleep(0.002)
    except (
        OSError,
        RuntimeError,
        psutil.Error,
    ) as exc:  # An incomplete observation provides no supplemental coverage.
        result["error"] = type(exc).__name__
        result["lost_ns"] = now()


@contextmanager
def initial_guard(pid, details, enabled):
    if not enabled:
        yield
        return
    result = details["initial_visibility"] = {}
    ready = _current.handover = threading.Event()
    stop = threading.Event()
    thread = threading.Thread(
        target=observe, args=(pid, result, ready, stop), daemon=True
    )
    thread.start()
    try:
        yield
    finally:
        stop.set()
        thread.join()
        del _current.handover
