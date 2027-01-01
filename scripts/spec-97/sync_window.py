"""Exercise the shared ordinary-sync policy on an isolated Windows desktop."""
import argparse
from contextlib import closing
from datetime import UTC, datetime, timedelta
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import sleep

if len(sys.argv) == 6 and sys.argv[1] == "--hotkey":
    _dll = os.add_dll_directory(os.environ.pop("SYNC_TEST_DLLS"))

import win32api
import win32con as wc
import win32gui as gui

from source_window import counts, opened
from shell_window import require, save, digest, until, private_desktop, assert_private, check_exe, USER, fixture


def change(win, key, value):
    node, _ = win.locate(key)
    win.check()
    x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"])))
    w, h = win.size()
    require(win.owned() and node["enabled"] and not node["offscreen"] and
            node["role"] == "ControlType.Edit" and 0 <= x < w and 0 <= y < h,
            "Field outside the owned client")
    for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                       (wc.WM_LBUTTONUP, 0)]:
        gui.PostMessage(win.hwnd, msg, state, win32api.MAKELONG(x, y))
    sleep(.18)
    win.focus("edit " + key, key)
    win.ctrl("A")
    if value:
        win.enter(str(value))
    else:
        win.key(wc.VK_BACK)


def exercise_hotkey(cli, count, desktop):
    import win32console as console

    assert_private(desktop)
    db = Path(os.environ["LLMUSAGE_HOME"]) / "llmusage.db"
    own = {os.getpid()}
    require(set(console.GetConsoleProcessList()) == own, "Expected a new, owned console")
    inp = console.GetStdHandle(console.STD_INPUT_HANDLE)
    proc = subprocess.Popen([cli, "dash"], cwd=db.parent)
    try:
        def key(letter):
            require(proc.poll() is None and set(console.GetConsoleProcessList()) == own | {proc.pid},
                    "Foreign console or process")
            events = []
            for down in (True, False):
                evt = console.PyINPUT_RECORDType(console.KEY_EVENT)
                evt.KeyDown = down
                evt.RepeatCount = 1
                evt.Char = letter
                evt.VirtualKeyCode = ord(letter.upper())
                evt.VirtualScanCode = win32api.MapVirtualKey(evt.VirtualKeyCode, 0)
                events.append(evt)
            inp.WriteConsoleInput(events)

        until("TUI raw mode", lambda: not (inp.GetConsoleMode() & console.ENABLE_LINE_INPUT))
        sleep(.4)
        def active_filter():
            # Only read the private, owned console's active alternate screen.
            import ctypes
            import re
            from ctypes import wintypes
            require(proc.poll() is None and set(console.GetConsoleProcessList()) == own | {proc.pid},
                    "Foreign console or process")
            api = ctypes.WinDLL("kernel32", use_last_error=True)
            api.CreateFileW.restype = wintypes.HANDLE
            handle = wintypes.HANDLE(api.CreateFileW("CONOUT$", 0x80000000, 3, None, 3, 0, None))
            try:
                buf = ctypes.create_unicode_buffer(32768)
                n = wintypes.DWORD()
                require(api.ReadConsoleOutputCharacterW(handle, buf, 32767, 0, ctypes.byref(n)),
                        "Private console read failed")
                match = re.search(r"(?:Source filter|来源筛选|Source|来源)\s*[:：]?\s*(codex|claude)\b",
                                  buf[:n.value], re.I)
                return match and match.group(1).lower()
            finally:
                api.CloseHandle(handle)

        key("s")
        sleep(.3)
        key("\r")
        source = until("TUI report source", active_filter)
        with open(sys.argv[5], "a", encoding="utf8") as log:
            print("source=" + source, file=log)
        key("x")
        until("TUI sync", lambda: counts(db)[0][0] == int(count))
        key("q")
        require(proc.wait(timeout=8) == 0, "TUI did not exit")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=5)


def click_filtered_dashboard(origin, env, receipt):
    import shutil

    node = shutil.which("node")
    require(node and os.environ.get("SPEC97_NODE_MODULES"), "Missing Node.js or isolated Playwright")
    child = dict(env, NODE_PATH=os.environ["SPEC97_NODE_MODULES"])
    web = subprocess.run([node, Path(__file__).resolve().with_name("sync_web.cjs"), origin], env=child,
                         cwd=env["HOME"], stdin=subprocess.DEVNULL, capture_output=True, timeout=55,
                         creationflags=subprocess.CREATE_NO_WINDOW)
    require(web.returncode == 0, web.stderr.decode("utf8", "replace")[:512])
    receipt["web"] = json.loads(web.stdout)
    return receipt["web"]["job_id"]


def local_web(cli, env, receipt):
    from http.client import HTTPConnection
    import re
    import threading
    from queue import Queue

    with subprocess.Popen([cli, "serve", "--port", "0", "--no-open"], env=env, cwd=env["HOME"],
                          stdout=subprocess.PIPE, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          creationflags=subprocess.CREATE_NO_WINDOW) as server:
        try:
            ready = Queue()
            def scan():
                for line in server.stdout:
                    port = re.search(rb"http://127\.0\.0\.1:(\d+)", line)
                    if port:
                        ready.put(int(port[1]))
                        break

            threading.Thread(target=scan, daemon=True).start()
            port = ready.get(timeout=12)
            require(0 < port < 65536, "Missing loopback listener")

            def request(path):
                require(server.poll() is None, "Loopback listener stopped")
                http = HTTPConnection("127.0.0.1", port, timeout=5)
                try:
                    http.request("GET", path)
                    res = http.getresponse()
                    require(res.status == 200, "Dashboard request failed")
                    return json.loads(res.read())
                finally:
                    http.close()

            job = click_filtered_dashboard(f"http://127.0.0.1:{port}", env, receipt)

            def finished():
                state = request("/api/jobs/" + job)
                return state if state.get("finished_at") else None

            result = until("Local dashboard job did not finish", finished)
            require(result["status"] == "completed", "Local dashboard job failed")
        finally:
            if server.poll() is None:
                server.terminate()


def run(args, env, receipt, prefs):
    env["LLMUSAGE_PRICING_REFRESH"] = "off"
    save(prefs, dict(locale="en", theme="light", filter={"timezone": "America/New_York"}))
    policy = prefs.with_name("sync-policy.json")
    db = prefs.with_name("llmusage.db")
    folder = prefs.parent / "opaque-logs"
    folder.mkdir()
    sources = dict(enabled=["pi"], paths=dict(pi=dict(folders=[str(folder)])))
    save(policy, dict(version=1, sources=sources))
    base, untouched = counts(db)

    def read():
        return json.loads(policy.read_bytes())

    def verify(stage, rows):
        totals, others = counts(db)
        require(totals == (base[0]+rows, base[1]+15*rows) and others == untouched,
                "Wrong imported rows or changed non-target source at " + stage)
        receipt.setdefault("writes", []).append(dict(stage=stage, rows=rows))

    def seed(name, day, directory=folder):
        stamp = datetime.now(UTC) - timedelta(days=day)
        msg = dict(type="message", timestamp=stamp.isoformat(),
                   message=dict(role="assistant", model="gpt-5", usage=dict(input=10, output=5)))
        (directory / f"{name}.jsonl").write_text(json.dumps(msg) + "\n", encoding="utf-8")

    seed("within", 3)
    seed("outside", 11)
    with opened(args, env, receipt, "light") as win:
        win.ctrl(",")
        win.find("parallelism", "sync-defaults", "Sync window and concurrency")
        win.see("shared settings", "Recent days", "Concurrency", contains=["1–3650", "1–32"])
        before = digest(policy)
        for days, workers in [("0", "2"), ("3651", "2"), ("7", "33"), ("7", "x")]:
            change(win, "sync-days", days)
            change(win, "sync-workers", workers)
            win.choose_id("sync-save")
            win.see("refuse invalid defaults", contains=["Enter whole numbers"])
            require(digest(policy) == before, "Invalid input wrote policy")
        for days, workers in [(3650, 32), (1, 1), (None, None)]:
            change(win, "sync-days", days)
            change(win, "sync-workers", workers)
            win.choose_id("sync-save")
            win.see("saved boundary", "Saved for the next sync.")
            sync = read().get("sync", {})
            require((sync.get("recent_days"), sync.get("parallelism")) == (days, workers),
                    "Wrong boundary values")
        change(win, "sync-days", "8")
        save(policy, {**read(), "sync": {"recent_days": 10}})
        win.choose_id("sync-save")
        win.see("edit conflict", "Not saved. Settings changed in another client. Reload and retry.")
        require(read()["sync"]["recent_days"] == 10, "Concurrent edit was lost")
        win.choose_id("sync-reload")
        win.see("external reload", "Shared by clients in this runtime directory.")
        win.layout(720)
        change(win, "sync-days", "7")
        change(win, "sync-workers", "2")
        win.choose_id("sync-save")
        win.see("saved", "Saved for the next sync.")
        win.shot("sync-defaults", 720, "light")
        expected = dict(recent_days=7, parallelism=2)
        require(read()["sync"] == expected and read()["sources"]["enabled"] == ["pi"]
                and read()["sources"]["paths"]["pi"]["folders"] == [str(folder)],
                "Shared save changed fields")
        win.layout(1280)
        win.key(wc.VK_ESCAPE)
        win.see("collapse", "Back", absent=["Reload"])
        win.key(wc.VK_ESCAPE)
        win.see("leave search", "Back", absent=["Search results"])
        win.click("Back")
        win.see("back to reports", "Today", "Refresh")
        verify("save", 0)
        for period in ("All", "Last 24 h", "Custom"):
            if period == "Custom":
                win.click("Filters")
            win.click(period)
            if period == "Custom":
                for field, value in (("From", "2026-01-01"), ("Through", "2026-01-02"),
                                     ("Source", "codex"), ("Model", "no-report-hits"),
                                     ("Project", "other-project"), ("Host", "local")):
                    win.see("dimension " + field, field + " · Any")
                    win.click(field + " · Any")
                    win.see("edit " + field, "Use value")
                    win.enter(value)
                    win.click("Use value")
                win.click("Apply")
                win.see("custom range", contains=["2026-01-01", "no-report-hits"])
            win.see(period + " report", "Sync")
            win.click("Sync")
            win.see(period + " independent", "Start sync",
                    contains=["Last 7 days", "Concurrency 2", "pi (path 1)",
                              "No online price updates.", "Report filters no longer limit sync."])
            win.click("Back")
            verify(period, 0)
        win.click("Today")
        win.click("Refresh")
        win.see("refresh", "Sync")
        verify("refresh", 0)
        win.click("Sync")
        win.focus("review", "sync-back", "Start sync", "Review sync")
        win.see("today is independent", contains=["Last 7 days", "Concurrency 2", "pi (path 1)"])
        win.shot("sync-preview", 1280, "light")
        win.key(wc.VK_TAB)
        win.focus("confirm by keyboard", "sync-confirm", "Start sync")
        win.shot("focused-start", 1280, "light", "Start sync")
        win.layout(720)
        win.shot("narrow-preview", 720, "light", "Pricing", "No online price updates.")
        win.layout(1280)
        win.key(wc.VK_ESCAPE)
        win.focus("restore", "toolbar-sync", "Sync")
        verify("dismiss", 0)
        win.click("Sync")
        win.see("before change", "Start sync")
        old = read()
        save(policy, {**old, "sources": {**old["sources"], "enabled":[]}})
        win.click("Start sync")
        win.see("revoked", "No targets", contains=["Scope or permissions changed"],
                absent=["Start sync"])
        win.shot("no-targets", 1280, "light")
        win.see("no target scope", "All local sources disabled", "None")
        verify("revoked", 0)
        save(policy, old)
        win.click("Back")
        win.click("Retry sync")
        win.see("confirm", "Start sync")
        win.key(wc.VK_TAB)
        win.key(wc.VK_RETURN)
        win.see("completed", "Sync again", timeout=20)
        verify("desktop", 1)
        with closing(sqlite3.connect(db)) as conn:
            def claim():
                now = datetime.now(UTC)
                conn.execute("INSERT INTO worker_lock(lock_name, owner_id, lease_expires_at,"
                             "updated_at, holder_pid, holder_kind, acquired_at, generation)"
                             " VALUES('sync-worker', 'probe', ?, ?, ?, 'cli', ?, 1)",
                             ((now + timedelta(minutes=2)).isoformat(), now.isoformat(), os.getpid(),
                              now.isoformat()))
                conn.commit()

            def release():
                cursor = conn.execute("DELETE FROM worker_lock WHERE owner_id='probe' AND holder_pid=?",
                                      (os.getpid(),))
                require(cursor.rowcount == 1, "External lease was lost")
                conn.commit()

            claim()
            win.click("Sync again")
            win.see("confirm while locked", "Start sync")
            win.click("Start sync")
            win.see("blocked", "Cancel", contains=["Sync waiting"])
            win.click("Usage records")
            win.see("still blocked", "Cancel", contains=["Sync waiting"])
            win.shot("waiting", 1280, "light")
            win.tab_to("applied-scope", "reading-sheet")

            def position():
                nodes = win.focus("committed filters", "applied-scope")
                return next(node["x"] for node in nodes if "other-project" in node["name"])

            win.key(wc.VK_HOME)
            left = position()
            win.key(wc.VK_END)
            right = position()
            win.shot("filter-end", 1280, "light")
            win.key(wc.VK_HOME)
            require(position() == left and right <= left, "Scope did not return to start")
            win.click("Cancel")
            win.see("cancelled", "Resume", contains=["Sync cancelled"])
            verify("cancel", 1)
            seed("pinned", 3)
            win.click("Resume")
            win.see("confirm timeout", "Start sync")
            win.click("Start sync")
            win.see("held past deadline", "Cancel", contains=["Sync waiting"])
            sleep(27)
            win.see("lock timeout", "Retry sync", contains=["Sync error"], timeout=12)
            win.shot("timeout", 1280, "light")
            verify("lock timeout", 1)
            win.click("Retry sync")
            win.see("confirm retry", "Start sync")
            win.click("Start sync")
            win.see("new job waiting", "Cancel", contains=["Sync waiting"])
            save(policy, {**old, "sync": dict(recent_days=1, parallelism=1)})
            release()
            win.see("pinned complete", "Sync again", timeout=25)
            verify("policy edited while waiting", 2)

            # A previously missing input appears after admission. The worker
            # must stop and show a new review before reading the new records.
            late = folder.with_name("late-logs")
            roots = dict(pi=dict(folders=[str(folder), str(late)]))
            save(policy, {**old, "sources": {**old["sources"], "paths": roots}})
            claim()
            win.click("Sync again")
            win.see("missing input", "Start sync", contains=["pi (paths 2)"])
            win.click("Start sync")
            win.see("waiting before input change", "Cancel", contains=["Sync waiting"])
            late.mkdir()
            seed("late", 3, late)
            release()
            win.see("input changed after admission", "Start sync",
                    contains=["Scope or permissions changed", "Committed records were kept.",
                              "pi (paths 2)"], timeout=20)
            win.focus("changed review", "sync-back", "Start sync", "Review sync")
            win.shot("input-changed", 1280, "light")
            verify("new input requires consent", 2)
            win.key(wc.VK_ESCAPE)
            win.focus("return to retry", "toolbar-sync", "Retry sync")
        save(policy, {**old, "sources": {**old["sources"], "enabled": ["pi", "codex"]}})
        win.click("Retry sync")
        win.see("confirm legacy", "Start sync", contains=["codex (path 1)", "pi (path 1)"])
        win.click("Start sync")
        win.see("legacy skipped", "Retry sync", contains=["Partial success"])
        win.shot("partial", 1280, "light")
        verify("legacy", 2)
        save(policy, old)
        for index, period in enumerate(("All", "Last 24 h", "Custom"), 1):
            if period == "Custom":
                win.click("Filters")
            win.click(period)
            if period == "Custom":
                for field, value in (("From", "2026-01-01"), ("Through", "2026-01-02")):
                    win.click(field + " · Any")
                    win.see("date " + field, "Use value")
                    win.enter(value)
                    win.click("Use value")
                win.click("Apply")
                win.see("custom restored", contains=["2026-01-01", "no-report-hits"])
            action = "Retry sync" if index == 1 else "Sync again"
            win.see("filtered report " + period, action)
            seed(f"scope-{index}", 3)
            win.click(action)
            win.see("confirm from " + period, "Start sync",
                    contains=["Last 7 days", "Concurrency 2", "pi (path 1)"])
            win.click("Start sync")
            win.see("completed from " + period, "Sync again")
            verify("execute " + period, 2 + index)

    pinned = digest(policy)

    def cli(stage, extra, rows):
        result = subprocess.run([args.cli, "sync", "--json-events", *extra], env=env, cwd=env["HOME"],
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        require(result.returncode == 0, stage + " failed")
        events = [json.loads(line) for line in result.stdout.splitlines()]
        names = [e["source"] for e in events if e["event"] == "source_finished"]
        require(names == ["pi"] and events[-1]["summary"]["sources"] == 1,
                "CLI source or event mismatch")
        verify(stage, rows)
        require(digest(policy) == pinned, "CLI override changed shared policy")

    seed("day-override", 4)
    cli("CLI 2 days", ["--recent-days", "2"], 5)
    cli("CLI workers only", ["--parallelism", "1"], 6)
    seed("restore", 5)
    cli("CLI defaults", [], 7)
    seed("dashboard", 2)
    local_web(args.cli, env, receipt)
    verify("local web", 8)
    seed("terminal", 6)
    info = subprocess.STARTUPINFO()
    info.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    info.wShowWindow = wc.SW_HIDE
    info.lpDesktop = args.desktop
    packages = Path(win32api.__file__).parent.parent
    terminal = dict(env, PYTHONPATH=";".join(str(packages / x) for x in ["", "win32", "win32/lib"]),
                    SYNC_TEST_DLLS=str(packages / "pywin32_system32"))
    with (args.out / "terminal.log").open("xb") as log:
        status = subprocess.run([sys.executable, "-B", "-X", "utf8", __file__, "--hotkey",
                                 args.cli, str(base[0]+9), args.desktop, str(log.name)], startupinfo=info,
                                creationflags=subprocess.CREATE_NEW_CONSOLE, env=terminal, timeout=38)
        require(status.returncode == 0, f"TUI child exit {status.returncode}")
    receipt["tui_filter"] = (args.out / "terminal.log").read_text(encoding="utf8").strip()
    verify("TUI hotkey", 9)
    require(digest(policy) == pinned, "Local dashboard or TUI changed shared policy")
    cli("rebuild ignores days", ["--source", "pi", "--rebuild"], 10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        status = private_desktop()
        if status and (args.out / "receipt.json").exists():
            print(json.loads((args.out / "receipt.json").read_bytes()).get("error"))
        return status
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop",
                   paths="preconfigured",
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), cli_sha256=digest(args.cli))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                run(args, env, receipt, db.parent / "desktop.json")
            finally:
                gui.DestroyWindow(anchor)
        images = receipt["images"]
        require(images and len({img["file"] for img in images}) == len(images)
                and all(img["sha256"] == digest(args.out / img["file"]) for img in images),
                "Missing or overwritten screenshot")
        receipt["passed"] = True
    except Exception as error:
        message = error.strerror if isinstance(error, OSError) and error.strerror else str(error)
        receipt["error"] = f"{type(error).__name__}: {message}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    if len(sys.argv) == 6 and sys.argv[1] == "--hotkey":
        assert_private(sys.argv[4])
        try:
            exercise_hotkey(*sys.argv[2:5])
        except Exception:
            import traceback
            with open(sys.argv[5], "a", encoding="utf8") as log:
                traceback.print_exc(file=log)
            sys.exit(1)
    else:
        sys.exit(main())
