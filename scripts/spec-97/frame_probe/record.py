"""Per-PID PresentMon recording, started immediately after the isolated process resumes."""

import ctypes
import itertools
import json
import subprocess
import threading
from contextlib import contextmanager
from hashlib import sha256
from time import perf_counter_ns as now
from uuid import uuid4

from fixtures import require
from frame_probe.visibility import handover, initial_guard


def times(pid):
    from ctypes import wintypes

    api = ctypes.WinDLL("kernel32", use_last_error=True)
    api.OpenProcess.restype = wintypes.HANDLE
    api.GetProcessTimes.argtypes = [wintypes.HANDLE] + [
        ctypes.POINTER(ctypes.c_ulonglong)
    ] * 4
    api.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = api.OpenProcess(4096, False, pid)
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        data = [ctypes.c_ulonglong() for a in range(4)]
        if not api.GetProcessTimes(handle, *[ctypes.byref(q) for q in data]):
            raise ctypes.WinError(ctypes.get_last_error())
        epochs = []
        ft = ctypes.c_ulonglong()
        wall = api.GetSystemTimePreciseAsFileTime
        for x in range(12):
            a = now()
            wall(ctypes.byref(ft))
            b = now()
            epochs.append([b - a, (a + b) // 2 - (ft.value - data[0].value) * 100])
        return {
            "start_qpc_ns": min(epochs)[1],
            "samples": epochs,
            "created_ft": data[0].value,
        }
    finally:
        api.CloseHandle(handle)


@contextmanager
def recording(launcher, args, env):
    if not args.presentmon:
        with launcher(args.exe, env) as pid:
            yield pid
        return
    timeout = {"overview": 9, "explore": 105, "sync": 130}[args.scenario]
    out = args.out
    monitor = None
    session_name = "llmusage97-" + uuid4().hex
    details = {
        "recorder_sha256": sha256(args.presentmon.read_bytes()).hexdigest(),
        "prelaunch_ns": now(),
    }
    try:
        with launcher(args.exe, env) as pid:
            details.update(pid=pid, resumed_ns=now())
            with (out / "pm.log").open("xb") as log:
                monitor = subprocess.Popen(
                    [
                        str(args.presentmon),
                        "--process_id",
                        str(pid),
                        "--session_name",
                        session_name,
                        "--no_console_stats",
                        "--no_track_input",
                        "--no_track_gpu",
                        "--qpc_time",
                        "--v1_metrics",
                        "--timed",
                        str(timeout),
                        "--terminate_after_timed",
                        "--terminate_on_proc_exit",
                        "--output_file",
                        str(out / "pm.csv"),
                    ],
                    stdin=subprocess.DEVNULL,
                    stdout=log,
                    stderr=log,
                    creationflags=subprocess.CREATE_NO_WINDOW,
                )
            details.update(pm_started_ns=now(), clock=times(pid))
            startup = args.profile != "fresh" and args.scenario in ("overview", "explore")
            with initial_guard(pid, details, startup):
                yield pid
    finally:
        if monitor is not None:
            # A short-lived PID may be reported as <unknown>, so automatic exit can fail.
            # Only ask our private trace to flush. Never target a shared or default session.
            try:
                details["pm_exit"] = monitor.wait(timeout=2)
            except subprocess.TimeoutExpired:
                with (out / "pm-stop.log").open("xb") as log:
                    details["stop_exit"] = subprocess.run(
                        [
                            str(args.presentmon),
                            "--session_name",
                            session_name,
                            "--terminate_existing_session",
                        ],
                        stdin=subprocess.DEVNULL,
                        stdout=log,
                        stderr=log,
                        timeout=10,
                        creationflags=subprocess.CREATE_NO_WINDOW,
                        check=False,
                    ).returncode
                details["pm_exit"] = monitor.wait(timeout=timeout + 10)
        (out / "pm.json").write_text(json.dumps(details, indent=2), "utf8")
    require(
        details.get("pm_exit") == 0 and (out / "pm.csv").stat().st_size,
        "no PresentMon events",
    )
    info = details["clock"]
    require(
        details["prelaunch_ns"] <= info["start_qpc_ns"] <= details["resumed_ns"],
        "process start outside launch",
    )
    estimates = [t for delay, t in info["samples"] if delay <= 20000]
    require(
        len(estimates) >= 3 and max(estimates) - min(estimates) < 20000,
        "unstable clock correlation",
    )


@contextmanager
def watch_visibility(check, receipt):
    """Guard the gaps during UIA, including waits. Never query application content here."""
    history = receipt["visibility"] = {}
    stop = threading.Event()
    first = now()
    stamps = [first]

    def watch():
        try:
            while not stop.wait(0.012):
                check()
                stamps.append(now())
        except Exception:  # noqa: BLE001 - reject any failed foreground inspection
            history["lost_ns"] = now()

    thread = threading.Thread(target=watch, daemon=True)
    check()
    thread.start()
    handover()
    try:
        yield
        check()
    finally:
        stop.set()
        thread.join()
        stamps.append(now())
        history.update(
            begin_ns=first,
            end_ns=stamps[-1],
            checks=len(stamps),
            longest_gap_ns=max(b - a for a, b in itertools.pairwise(stamps)),
        )
    require("lost_ns" not in history, "foreground interruption")
