"""Replay SSH settings with a real GPUI window on a non-input desktop."""
import argparse
from hashlib import sha256
from time import monotonic, perf_counter, sleep
import win32api
from contextlib import closing, contextmanager
import json
import msvcrt
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory

import win32con as wc
import win32gui as gui

import win32event
import win32job
from uuid import uuid4
import win32process

from PIL import Image
from reading_window import ReadingWindow, clipped
from reading_contrast import BLUE, INK, local_sample
from shell_window import (USER, assert_private, check_exe, digest, fixture, private_desktop,
                          require, save, until)
from ssh_cli import calls, invoke, prepare


@contextmanager
def opened(args, env, receipt, theme):
    """Same isolated Job as #77. Only the local fake SSH may appear beside GPUI."""
    children = Path(env["SSH_FIXTURE"]) / ("children-" + theme)
    children.write_text("")
    with closing(win32job.CreateJobObject(None, rf"Local\llmusage-111-{uuid4().hex}")) as job:
        info = win32job.JobObjectExtendedLimitInformation
        limits = win32job.QueryInformationJobObject(job, info)
        limits["BasicLimitInformation"]["LimitFlags"] |= win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        win32job.SetInformationJobObject(job, info, limits)
        process, thread, pid, _ = win32process.CreateProcess(
            str(args.exe), subprocess.list2cmdline([str(args.exe)]), None, None, False,
            wc.CREATE_SUSPENDED | wc.CREATE_UNICODE_ENVIRONMENT,
            dict(env, SSH_DESKTOP_LOG=str(children)), env["USERPROFILE"], win32process.STARTUPINFO())
        with closing(process), closing(thread):
            try:
                win32job.AssignProcessToJobObject(job, process)
            except Exception:
                win32api.TerminateProcess(process, 1)
                raise
            try:
                win32process.ResumeThread(thread)
                win = ReadingWindow(pid, env, args.out, receipt)
                win.query = win.query.replace("::ListItem) {", """::ListItem -or
                    $c.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox) {""")
                with win.observer():
                    win.layout(1280)
                    receipt["dpi"] = win.dpi
                    win.see("initial overview", "3,028")
                    win.private_input(args.desktop, theme, "auto")
                    yield win
                    win.close()
                require(win32event.WaitForSingleObject(process, 8000) == win32event.WAIT_OBJECT_0,
                        "Desktop did not exit")
            finally:
                if win32event.WaitForSingleObject(process, 0) == win32event.WAIT_TIMEOUT:
                    win32job.TerminateJobObject(job, 1)
                    win32event.WaitForSingleObject(process, 8000)
            require(win32process.GetExitCodeProcess(process) == 0, "Abnormal exit")

        def count(key):
            info = win32job.JobObjectBasicAccountingInformation
            return win32job.QueryInformationJobObject(job, info)[key]

        until("Resident process", lambda: count("ActiveProcesses") == 0)
        expected = children.read_text().splitlines()
        require(all(line.isdigit() for line in expected), "Invalid child PID")
        total = count("TotalProcesses")
        require(total == 1 + len(expected), f"Unexpected child count {total - 1} vs {len(expected)}")
        require(digest(args.exe.parent / "ssh.exe") == receipt["ssh_sha256"], "SSH changed")
        receipt.setdefault("ssh_children", {})[theme] = len(expected)


def snapshot(db):
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro", uri=True)) as con:
        result = {}
        for name, query in [
            ("registrations", "select * from host order by host_id"),
            ("watermarks", "select host_id, import_watermark from host order by host_id"),
            ("events", "select * from usage_event order by event_key"),
            ("cursors", "select * from source_cursor order by rowid"),
        ]:
            values = con.execute(query).fetchall()
            result[name] = [len(values), sha256(repr(values).encode()).hexdigest()]
    policy = db.parent / "sync-policy.json"
    result["policy"] = digest(policy) if policy.exists() else "absent"
    return result


def click_control(win, key):
    node, _ = win.locate(key)
    win.check()
    x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"])))
    width, height = win.size()
    require(win.owned() and node["enabled"] and not node["offscreen"] and
            min(node["height"], node["width"]) * 96 / win.dpi >= 44 and
            0 <= x < width and 0 <= y < height, "Inactive or clipped control " + key)
    for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                       (wc.WM_LBUTTONUP, 0)]:
        gui.PostMessage(win.hwnd, msg, state, win32api.MAKELONG(x, y))
    sleep(.22)


def verify_panel(out, receipt, name, ink, accent, focus):
    step, = [step for step in receipt["steps"] if step["step"] == name]
    nodes = step["uia"]
    frame, = [frame for frame in receipt["images"] if frame["file"].startswith(name + "-")]
    pane, = [node for node in nodes if node["role"] == "ControlType.Pane"]
    with Image.open(out / frame["file"]) as raw:
        image = raw.convert("RGB")
    require(image.size == (pane["width"], pane["height"]), "UIA/client mismatch")
    control = {}
    ids = {node["id"]: node for node in nodes if node["id"]}
    for node in nodes:
        # Sources share this page, so hosts may start below the visible part.
        if not node["id"].startswith("ssh-") or clipped(node, ids):
            continue
        left = node["left"] - pane["left"]
        top = round(node["y"] - node["height"] / 2 - pane["y"] + image.height / 2)
        box = left, top, left + node["width"], top + node["height"]
        require(min(node["width"], node["height"]) * 96 / receipt["dpi"] >= 44
                and left >= 0 and top >= 0 and box[2] <= image.width and box[3] <= image.height,
                "Clipped or undersized control " + node["id"])
        control[node["id"]] = box
    result = {}
    if focus:
        require([n["id"] for n in nodes if n["focused"]] == [focus],
                f"Expected focus on {focus} in {name}")
    for key in ("ssh-reload", "ssh-0-toggle"):
        color = accent if key == "ssh-0-toggle" or key == focus else ink
        result[key] = local_sample(image, control[key], color, 4.5)
    if focus:
        result["focus"] = local_sample(image, control[focus], accent, 3.0, ring=True)
    frame["ssh_samples"] = result


@contextmanager
def exclusive_policy(home):
    with (home / "sync-policy.lock").open("a+b") as lock:
        lock.seek(0)
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        try:
            yield
        finally:
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)


@contextmanager
def slow_release(db, seconds=1.5):
    """Widen the interval between COMMIT and the worker's reply, in this disposable copy only.

    A trigger cannot wait for a signal: it runs inside the worker's transaction and does not
    see later commits. It counts instead, and the count is timed here first, so the delay
    stays about the same on any machine.
    """
    count = """SELECT sum(n) FROM (
        WITH RECURSIVE ticks(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM ticks WHERE n<%d)
        SELECT n FROM ticks
    )"""
    with closing(sqlite3.connect(db, isolation_level=None)) as con:
        sample = 1_000_000
        start = perf_counter()
        con.execute(count % sample).fetchone()
        ticks = round(sample * seconds / (perf_counter() - start))
        con.execute(f"CREATE TRIGGER slow_release BEFORE DELETE ON worker_lock BEGIN {count % ticks}; END")
        yield con
        con.execute("DROP TRIGGER slow_release")


def run(args, env, receipt, db):
    mode = Path(env["SSH_FIXTURE"]) / "mode"
    policy = db.parent / "sync-policy.json"
    save(policy, dict(version=1, sources=dict(enabled=[]), ssh=dict(hosts={})))
    receipt["initial"] = snapshot(db)
    receipt["probes"] = {}

    def no_writes(stage):
        after = snapshot(db)
        receipt["probes"][stage] = after
        require(receipt["initial"] == after, "Probe wrote data at " + stage)

    def disabled(win):
        node, _ = win.locate("ssh-save")
        require(not node["enabled"], "Stale handshake can be saved")

    def visible(win, note, expected, timeout=10):
        nodes = win.see(note, contains=[expected], timeout=timeout)
        for term in ("secret.invalid", "PRIVATE_STDERR", "/private/key"):
            require(term not in json.dumps(nodes), "Sensitive UIA data")

    prefs = db.parent / "desktop.json"
    save(prefs, dict(locale="en", theme="light", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "light") as win:
        win.ctrl(",")
        win.see("entry", "Data & Sync")
        win.ctrl("F")
        win.focus("search box", "edit-value")
        win.enter("Disabled")
        win.see("find Disabled", "SSH hosts", "Search results")
        # Both source settings and SSH expose Disabled. Choose the SSH result.
        win.choose_id("remote-hosts")
        win.focus("reveal SSH result", "remote-hosts")
        win.shot("ssh-list", 1280, "light", "Test connection", "Save host")
        require(not calls(env), "Navigation or search contacted SSH")
        win.key(wc.VK_TAB)
        win.focus("label keyboard", "ssh-label")
        win.enter("deskprobe")
        win.key(wc.VK_TAB)
        win.focus("target keyboard", "ssh-target")
        win.enter("secret.invalid")
        win.key(wc.VK_TAB)
        win.focus("test keyboard", "ssh-test")
        win.key(wc.VK_RETURN)
        visible(win, "first pass", "Test passed")
        no_writes("success")
        require(calls(env) == ["llmusage --version", "llmusage remote handshake"], "Extra commands")
        tested = win.shot("ssh-tested", 1280, "light")
        if args.reload_busy:
            with slow_release(db) as con:
                win.choose_id("ssh-save")
                until("Registration did not commit", lambda: con.execute(
                    "SELECT 1 FROM host WHERE host_id='deskprobe'").fetchone())
                with exclusive_policy(db.parent):
                    receipt["committed"] = snapshot(db)
                    visible(win, "refresh busy", "Saved. Reload the list")
                    win.shot("ssh-refresh", 1280, "light")
                    disabled(win)
                    require(not any(n["id"] == "ssh-0-toggle"
                                    or "Enabled for sync" in (n["name"] or "")
                                    for n in win.snapshot()), "Stale host list still visible")
            click_control(win, "ssh-reload")
            visible(win, "refresh recovered", "deskprobe · Enabled")
            win.shot("ssh-saved", 1280, "light", "deskprobe · Enabled")
            require("deskprobe" in invoke(env, "remote", "list"), "CLI missing host")
            require(snapshot(db) == receipt["committed"] and len(calls(env)) == 4,
                    "Reload repeated the write or opened SSH")
            return
        if args.expiry:
            require(tested["ssh-save"]["enabled"], "Fresh test did not enable Save host")
            started = monotonic()
            sleep(301)
            receipt["expiry_seconds"] = round(monotonic() - started, 2)
            # Capture the first idle UIA snapshot before any key, scroll or click can redraw it.
            expired = win.shot("ssh-expired", 1280, "light")
            nodes = receipt["steps"][-1]["uia"]
            require(any(n["role"] == "ControlType.StatusBar" and not n["offscreen"]
                        and n["name"] == "Test expired. Test the connection again before saving."
                        for n in nodes) and not any("Test passed" in n["name"] for n in nodes),
                    "Idle SSH status did not replace success with a request to retest")
            require(expired["ssh-test"]["enabled"] and not expired["ssh-save"]["enabled"],
                    "Idle SSH controls must allow retesting but not saving")
            win.key(wc.VK_TAB)
            disabled(win)
            no_writes("expired")
            require(len(calls(env)) == 2, "Expired result contacted SSH")
            win.choose_id("ssh-test")
            visible(win, "retest expired result", "Test passed")
        for cancel in (True, False):
            start = monotonic()
            before = len(calls(env))
            with exclusive_policy(db.parent):
                win.choose_id("ssh-save")
                until("Missing locked handshake", lambda: len(calls(env)) == before + 2)
                visible(win, "policy lock busy", "Checking again")
                if cancel:
                    win.choose_id("ssh-cancel")
                    visible(win, "cancel locked save", "Cancelled.")
                else:
                    visible(win, "policy lock timeout", "Sync or settings are busy", timeout=26)
                    win.shot("ssh-local-busy", 1280, "light",
                             "Sync or settings are busy. Reload and retry when ready.")
                    receipt["policy_timeout"] = round(monotonic() - start, 2)
            sleep(.4)
            no_writes("locked-cancel" if cancel else "locked-timeout")
            disabled(win)
            win.choose_id("ssh-test")
            visible(win, "retry locked save", "Test passed")
        click_control(win, "ssh-label")
        win.key(wc.VK_END)
        win.enter("2")
        disabled(win)
        win.key(wc.VK_BACK)
        disabled(win)
        win.choose_id("ssh-test")
        visible(win, "retest label", "Test passed")
        click_control(win, "ssh-target")
        win.key(wc.VK_END)
        win.enter("x")
        disabled(win)
        win.key(wc.VK_BACK)
        disabled(win)
        for how, expected in [("deny", "Connection failed"), ("mismatch", "Shard protocol mismatch")]:
            mode.write_text(how)
            win.choose_id("ssh-test")
            visible(win, how, expected)
            disabled(win)
            no_writes(how)
        win.shot("ssh-protocol", 1280, "light")
        mode.write_text("slow")
        win.choose_id("ssh-test")
        visible(win, "busy", "Testing connection")
        win.choose_id("ssh-cancel")
        visible(win, "cancelled", "Cancelled.")
        win.focus("cancel focus", "ssh-test")
        no_writes("cancel")
        win.choose_id("ssh-test")
        visible(win, "pending edit", "Testing connection")
        click_control(win, "ssh-target")
        win.key(wc.VK_END)
        win.enter("x")
        win.key(wc.VK_BACK)
        visible(win, "edit cancelled pending operation", "Testing checks version")
        disabled(win)
        no_writes("edit-pending")
        started = monotonic()
        win.choose_id("ssh-test")
        visible(win, "timeout", "Connection timed out", timeout=28)
        receipt["timeout_seconds"] = round(monotonic() - started, 2)
        no_writes("timeout")
        mode.write_text("ok")
        win.choose_id("ssh-test")
        visible(win, "after timeout", "Test passed")
        mode.write_text("deny")
        win.choose_id("ssh-save")
        visible(win, "disconnect before save", "Connection failed")
        no_writes("save-denied")
        mode.write_text("ok")
        win.choose_id("ssh-test")
        visible(win, "retest after disconnect", "Test passed")
        mode.write_text("slow")
        win.choose_id("ssh-save")
        visible(win, "save busy", "Checking again")
        win.key(wc.VK_ESCAPE)
        visible(win, "save cancelled", "Cancelled.")
        no_writes("save-cancel")
        mode.write_text("ok")
        win.choose_id("ssh-test")
        visible(win, "retest after cancel", "Test passed")
        invoke(env, "remote", "add", "deskprobe", "racing.invalid")
        race = snapshot(db)
        before = calls(env)
        win.choose_id("ssh-save")
        visible(win, "name claimed by CLI", "This label is registered")
        require(calls(env) == before and snapshot(db) == race, "Overwrote concurrent registration")
        disabled(win)
        invoke(env, "remote", "remove", "deskprobe")
        win.choose_id("ssh-reload")
        visible(win, "after external removal", "Testing checks version")
        win.choose_id("ssh-test")
        visible(win, "retest after race", "Test passed")
        win.choose_id("ssh-save")
        visible(win, "saved", "Registered and enabled")
        win.locate("ssh-0-remove")
        win.shot("ssh-saved", 1280, "light", "deskprobe · Enabled")
        require("deskprobe" in invoke(env, "remote", "list"), "CLI missing host")
        before = calls(env)
        # Legacy v25 wrote even failed attempts to last_contacted_at.
        legacy_time = "2025-05-01T00:00:00Z"
        with closing(sqlite3.connect(db)) as con, con:
            con.execute("UPDATE host SET last_contacted_at=?, last_error=? WHERE host_id='deskprobe'",
                        (legacy_time, "PRIVATE_STDERR secret.invalid /private/key"))
        win.choose_id("ssh-reload")
        visible(win, "unknown legacy contact", "Import failed")
        require(legacy_time not in json.dumps(receipt) and
                legacy_time not in invoke(env, "remote", "list"), "Unverified legacy contact")
        locked = snapshot(db)
        with exclusive_policy(db.parent):
            click_control(win, "ssh-0-toggle")
            visible(win, "toggle blocked", "settings are busy")
            win.choose_id("ssh-0-remove")
            win.choose_id("ssh-confirm")
            visible(win, "removal blocked", "settings are busy")
        sleep(.4)
        require(snapshot(db) == locked, "Blocked edit applied later")
        click_control(win, "ssh-0-toggle")
        win.see("disabled", "deskprobe · Disabled")
        invoke(env, "remote", "sync")
        invoke(env, "sync", "--json-events")
        require(before == calls(env), "Disabled target contacted")
        old = policy.read_bytes()
        invoke(env, "remote", "sync", "--host", "deskprobe")
        require(len(calls(env)) == len(before) + 1 and old == policy.read_bytes(),
                "Override changed policy")
        win.key(wc.VK_SPACE)
        win.see("re-enabled", "deskprobe · Enabled")
        invoke(env, "remote", "sync")
        require(len(calls(env)) == len(before) + 2, "Re-enable ignored")
        win.choose_id("ssh-reload")
        visible(win, "last success", "Last successful contact")
        with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
            contact = con.execute("select last_contacted_at from host where host_id='deskprobe'").fetchone()
        require(contact and contact[0], "Missing successful timestamp")
        visible(win, "successful timestamp", contact[0])
        mode.write_text("deny")
        invoke(env, "remote", "sync", "--host", "deskprobe", success=False)
        mode.write_text("ok")
        win.choose_id("ssh-reload")
        visible(win, "later failure", "Import failed")
        visible(win, "last success retained", contact[0])
        win.choose_id("ssh-0-remove")
        visible(win, "impact", "Imported history will remain")
        win.key(wc.VK_ESCAPE)
        win.focus("cancel removal", "ssh-0-remove")

    before = calls(env)
    save(prefs, dict(locale="zh", theme="dark", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "dark") as win:
        win.ctrl(",")
        win.see("reopen", "数据与同步")
        win.ctrl("F")
        win.enter("已停用")
        win.see("find 已停用", "SSH 主机")
        win.choose_id("remote-hosts")
        win.see("restored by search", "deskprobe · 已启用")
        win.key(wc.VK_ESCAPE)
        win.focus("return to search", "edit-value")
        click_control(win, "data")
        win.locate("ssh-0-toggle")
        win.see("restored", "deskprobe · 已启用")
        win.layout(720)
        win.shot("ssh-narrow", 720, "dark", "测试连接")
        win.choose_id("ssh-0-remove")
        win.locate("ssh-confirm")
        visible(win, "impact zh", "历史仍会保留")
        win.shot("ssh-impact", 720, "dark", "确认移除")
        win.choose_id("ssh-confirm")
        visible(win, "removed", "已移除")
        require("deskprobe" not in invoke(env, "remote", "list"), "CLI kept registration")
        require(calls(env) == before, "Removal or browsing contacted SSH")
        require(snapshot(db)["events"] == receipt["initial"]["events"], "History changed")
        win.key(wc.VK_ESCAPE)
        win.see("leave settings in one step", "总览", absent=["数据与同步"])
    for private in ("secret.invalid", "racing.invalid", "PRIVATE_STDERR", "/private/key"):
        require(private not in json.dumps(receipt), "Target leaked into UIA")
    for log in (db.parent / "logs").glob("*"):
        if log.is_file():
            require(not any(t in log.read_bytes() for t in [b"secret.invalid", b"PRIVATE_STDERR"]),
                    "Target leaked into logs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "ssh", "db", "out"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    parser.add_argument("--reload-busy", action="store_true",
                        help="Only test a busy reload after a successful registration")
    parser.add_argument("--expiry", action="store_true",
                        help="Also wait through the five-minute test validity period")
    args = parser.parse_args()
    if not args.desktop:
        return private_desktop()
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, windows=sys.getwindowsversion().build,
                   lane="private-desktop", launches=[], steps=[], images=[],
                   exe_sha256=digest(args.exe), cli_sha256=digest(args.cli), ssh_sha256=digest(args.ssh))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            root = Path(work)
            env, db = fixture(args.db, root)
            receipt["input_sha256"] = digest(db)
            bin_dir = root / "bin"
            prepare(bin_dir, args.cli, args.ssh, env)
            args.exe = Path(shutil.copy(args.exe, bin_dir))
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                run(args, env, receipt, db)
                receipt["commands"] = calls(env)
            finally:
                gui.DestroyWindow(anchor)
        verify_panel(args.out, receipt, "ssh-saved", INK, BLUE,
                     "ssh-reload" if args.reload_busy else None)
        if not args.reload_busy:
            verify_panel(args.out, receipt, "ssh-impact", (231, 237, 243), (130, 192, 255), "ssh-keep")
        images = receipt["images"]
        require(images and len({img["file"] for img in images}) == len(images)
                and all(img["sha256"] == digest(args.out / img["file"]) for img in images),
                "Missing or overwritten screenshot")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
