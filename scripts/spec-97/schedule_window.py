"""#113 Release replay. Never switch desktops, change clocks or send global input.

Use --exe llmusage-native.exe --cli llmusage.exe --db <#98 edge>/llmusage.db
--ssh <#111 candidate-b>/ssh.exe --out <new directory>. By default three
independent private desktops share one real 15-minute wait. --two-rounds also
cancels the next run in the successful process. --settings-only never waits
for a tick. UIA and PrintWindow are not foreground performance evidence.
"""
import argparse
from contextlib import ExitStack, closing
from datetime import datetime
import json
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import monotonic, time
from uuid import uuid4

import psutil
import pywintypes
import win32api
import win32con as wc
import win32event
import win32file
import win32gui as gui
import win32job
import win32process
from winerror import ERROR_SHARING_VIOLATION

from ssh_window import click_control, opened
from ssh_cli import calls, invoke, prepare
from shell_window import (USER, assert_private, check_exe, digest, fixture, private_desktop,
                          require, save, until)


SSH_SHA256 = "8a6816f4c80973e02de6f53247ebf040605cbb6fc06c7b6a3f997ea174dc7162"
REGISTRATION = ["llmusage --version", "llmusage remote handshake"]
PULL = "llmusage sync --emit-shards"
INTERVAL = 15 * 60


def register(env, db):
    save(db.parent / "desktop.json", dict(locale="en", theme="light", auto_refresh_ms=0,
                                          filter={"timezone": "UTC"}))
    policy = db.parent / "sync-policy.json"
    save(policy, dict(version=1, sources=dict(enabled=[]), sync=dict(recent_days=7, parallelism=2),
                      ssh=dict(hosts={})))
    invoke(env, "remote", "add", "schedulelab", "schedulelab.invalid")
    grant = json.loads(policy.read_bytes())["ssh"]["hosts"]["schedulelab"]
    require(grant["enabled"] and grant["identity"] and calls(env) == REGISTRATION,
            "Expected a registered, enabled host and one handshake")
    stream = Path(env["SSH_FIXTURE"]) / "shards"
    header, trailer = map(json.loads, stream.read_text().splitlines())
    stamp = "2026-05-06T00:00:00Z"
    tokens = dict(input_tokens=100, cache_read_tokens=20, cache_creation_tokens=0,
                  output_tokens=50, reasoning_output_tokens=0, total_tokens=150)
    event = dict(source="codex", model="gpt-5", event_key="codex:schedule:1", tokens=tokens,
                 event_at=stamp, hour_start=stamp)
    shard = dict(kind="shard", shard=dict(source="codex", events=[event]))
    trailer["sources"] = [dict(source="codex", files_processed=1, changed_files=1, bytes_scanned=1,
                               events_seen=1, events_replayed=0, events_inserted=1, parse_ms=0,
                               write_ms=0, lock_wait_ms=0)]
    stream.write_text("".join(json.dumps(row) + "\n" for row in (header, shard, trailer)))
    return digest(policy)


def verify_import(db, receipt, stage, count):
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        rows, tokens = con.execute("select count(*), coalesce(sum(total_tokens), 0) "
                                   "from usage_event where host_id='schedulelab'").fetchone()
    receipt.setdefault("imports", []).append(dict(stage=stage, rows=rows, tokens=tokens))
    require((rows, tokens) == (count, 150 * count), "Unexpected remote records at " + stage)


def panel(win):
    win.ctrl(",")
    win.focus("enter settings", "settings-back")
    win.find("schedule_minutes", "scheduled-sync", "Scheduled sync")


def leave(win, action):
    win.key(wc.VK_ESCAPE)
    win.focus("return to search", "edit-value")
    win.key(wc.VK_ESCAPE)
    win.see("exit search", "Back", absent=["Search results"])
    win.click("Back")
    win.see("return to report", action)


def permissions(win, ssh, pricing):
    # Check the actual TogglePattern, not the settings file or the label.
    win.check()
    script = win.query.split("# A refresh")[0] + """
foreach ($id in 'schedule-ssh','schedule-pricing') {
    $key = [System.Windows.Automation.AutomationElement]::AutomationIdProperty
    $condition = [System.Windows.Automation.PropertyCondition]::new($key, $id)
    $button = $element.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    $toggle = $button.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    [int]$toggle.Current.ToggleState
}
"""
    result = subprocess.run([win.ps, "-NoProfile", "-NonInteractive", "-Command", script],
                            env=win.env, cwd=win.env["USERPROFILE"], capture_output=True,
                            creationflags=subprocess.CREATE_NO_WINDOW, check=True, timeout=8)
    states = [int(line) for line in result.stdout.decode("utf-8-sig").splitlines()]
    win.receipt.setdefault("toggle_states", []).append(states)
    require(states == [int(ssh), int(pricing)], "Incorrect restored network permissions")


def saved(win, key, minutes, ssh=False, pricing=False):
    prefs = Path(win.env["LLMUSAGE_HOME"]) / "desktop.json"
    share = wc.FILE_SHARE_READ | wc.FILE_SHARE_WRITE | wc.FILE_SHARE_DELETE

    def persisted():
        # ReplaceFileW 需要删除权限；观察者不能阻止替换。只在原期限内等待共享冲突解除。
        try:
            handle = win32file.CreateFile(str(prefs), wc.GENERIC_READ, share, None,
                                          wc.OPEN_EXISTING, 0, None)
        except pywintypes.error as error:
            if error.winerror != ERROR_SHARING_VIOLATION:
                raise
            field = "preference_sharing_violations"
            win.receipt[field] = win.receipt.get(field, 0) + 1
            return False
        with closing(handle):
            _, data = win32file.ReadFile(handle, win32file.GetFileSize(handle))
        doc = json.loads(data)
        return (doc.get("schedule_minutes", 0) == minutes and doc.get("schedule_ssh", False) is ssh
                and doc.get("schedule_pricing", False) is pricing and doc["auto_refresh_ms"] == 0)

    until("Schedule not persisted: " + key, persisted)
    win.focus("saved " + key, key)
    win.receipt.setdefault("preferences", []).append(dict(control=key, minutes=minutes,
                                                         ssh=ssh, pricing=pricing))


def clock(label):
    stamp = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}", label)
    require(stamp, "Missing local schedule timestamp: " + label)
    return datetime.strptime(stamp[0], "%Y-%m-%d %H:%M:%S").timestamp()


def schedule_info(win, result, minutes=15, timeout=10):
    nodes = win.see("schedule: " + result, contains=["Next run: ", "Last run: ", result],
                    timeout=timeout)
    labels = {n["id"]: n["name"] for n in nodes if not n["offscreen"]}
    last, upcoming = labels["schedule-last"], labels["schedule-next"]
    require(last.endswith(result), "Wrong schedule result: " + last)
    win.receipt.setdefault("schedule", []).append(dict(next=upcoming, last=last, observed=time()))
    if not minutes:
        require(upcoming == "Next run: Off", "Disabled schedule has a deadline")
        return
    deadline = clock(upcoming)
    require(abs(deadline - time() - minutes * 60) < 45, "Unexpected next interval: " + upcoming)
    if result != "Never":
        require(0 <= time() - clock(last) < 45, "Stale last run: " + last)
    return deadline


def configure(args, env, receipt):
    with opened(args, env, receipt, "light") as win:
        panel(win)
        schedule_info(win, "Never", 0)
        win.key(wc.VK_TAB)
        win.focus("off by default", "scheduled-sync-0", "Off")
        win.key(wc.VK_TAB)
        win.focus("keyboard enable", "scheduled-sync-1", "15 min")
        win.key(wc.VK_RETURN)
        saved(win, "scheduled-sync-1", 15)
        if args.worker == "complete":
            permissions(win, False, False)
            for index, minutes in [(2, 30), (3, 60), (1, 15)]:
                key = f"scheduled-sync-{index}"
                click_control(win, key)
                saved(win, key, minutes)
                schedule_info(win, "Never", minutes)
            click_control(win, "schedule-pricing")
            saved(win, "schedule-pricing", 15, pricing=True)
            click_control(win, "schedule-ssh")
            saved(win, "schedule-ssh", 15, True, True)
            permissions(win, True, True)
            win.shot("both-permissions", 1280, "light")
            if args.settings_only:
                prefs = Path(env["LLMUSAGE_HOME"]) / "desktop.json"
                revoked = json.loads(prefs.read_bytes())
                revoked["schedule_ssh"] = False
                save(prefs, revoked)
                version = digest(prefs)
                click_control(win, "scheduled-sync-2")
                win.see("stale permissions", "Read again", contains=["Schedule changed elsewhere."])
                win.shot("conflict", 1280, "light")
                require(digest(prefs) == version, "Interval edit restored a revoked grant")
                win.focus("recover schedule conflict", "recover-preferences", "Read again")
                win.key(wc.VK_RETURN)
                win.see("permissions reread", "Allow SSH", absent=["Read again"])
                win.focus("return from schedule recovery", "settings-back", "Back")
                permissions(win, False, True)
                click_control(win, "scheduled-sync-2")
                saved(win, "scheduled-sync-2", 30, pricing=True)
                schedule_info(win, "Never", 30)
            click_control(win, "scheduled-sync-0")
            saved(win, "scheduled-sync-0", 0)
            schedule_info(win, "Never", 0)
            click_control(win, "scheduled-sync-1")
            saved(win, "scheduled-sync-1", 15)
        click_control(win, "schedule-ssh")
        saved(win, "schedule-ssh", 15, ssh=True)
        schedule_info(win, "Never")
        win.shot("saved", 1280, "light")
    require(receipt["ssh_children"]["light"] == 0, "Save started a sync")


def wait_until(win, instant):
    # Sleep on the owned process, not on a stream of UIA snapshots or repaints.
    win.check()
    delay = instant - time()
    require(0 < delay <= INTERVAL + 1, "Missed private replay window")
    with closing(win32api.OpenProcess(wc.SYNCHRONIZE, False, win.app.pid)) as process:
        status = win32event.WaitForSingleObject(process, int(delay * 1000))
        require(status == win32event.WAIT_TIMEOUT, "Desktop exited before deadline")
    win.check()


def blocked_child(win, root):
    pid = int((root / "children-light").read_text().splitlines()[-1])
    child = psutil.Process(pid)
    require(child.ppid() == win.app.pid and Path(child.exe()).samefile(root / "ssh.exe"),
            "Wrong blocked transport")
    win.receipt.setdefault("blocked_children", []).append(pid)
    return child


def round_trip(win, db, deadline, case, previous=0):
    env = win.env
    root = Path(env["SSH_FIXTURE"])
    busy = case == "busy"
    (root / "mode").write_text("ok" if case == "complete" else "slow")
    wait_until(win, deadline - (16 if busy else 2))
    require(calls(env) == REGISTRATION + [PULL] * previous, "Premature or duplicate pull")
    verify_import(db, win.receipt, "before " + case, previous)
    if busy:
        win.click("Sync")
        win.see("manual scope", "Start sync", contains=["schedulelab", "No online price updates."])
        win.click("Start sync")
    until("No controlled SSH pull", lambda: len(calls(env)) > len(REGISTRATION) + previous, 20)
    pull = (root / "calls").stat().st_mtime
    win.receipt.setdefault("ticks", []).append(dict(case=case, due=deadline, pull=pull,
                                                   offset_seconds=round(pull - deadline, 3)))
    require(-18 <= pull - deadline < -1 if busy else -1 <= pull - deadline <= 18,
            "Transport opened outside its interval")
    if case == "complete":
        win.see("scheduled completion", "Sync complete", "Sync again", timeout=20)
        win.click("Status")
        win.see("scheduled progress", "Current task", "Sync again",
                contains=["Hosts completed 1/1", "Remote reported 1", "Local added 0"])
        win.shot("complete", 1280, "light")
        panel(win)
        next_run = schedule_info(win, "Sync complete")
    else:
        child = blocked_child(win, root)
        win.see("blocked " + case, "Cancel")
        win.click("Usage records")
        win.see("browse during " + case, "Cancel", "Events")
        win.shot(case + "-running", 1280, "light")
        if busy:
            panel(win)
            wait_until(win, deadline - 1)
            next_run = schedule_info(win, "Skipped: sync busy", timeout=15)
            win.shot("skipped", 1280, "light")
            leave(win, "Cancel")
            require(child.is_running(), "Scheduled tick replaced the manual task")
            win.shot("close-busy", 1280, "light", "Cancel")
        else:
            started = monotonic()
            win.click("Cancel")
            win.see("cancelled", "Resume", contains=["Sync cancelled"], timeout=6)
            until("Transport survived cancellation", lambda: not child.is_running(), 3)
            win.receipt["cancel_seconds"] = round(monotonic() - started, 3)
            panel(win)
            next_run = schedule_info(win, "Sync cancelled")
    require(INTERVAL - 1 <= next_run - deadline < INTERVAL + 30, "Next interval was not rearmed")
    if not busy:
        win.focus("result focus", "scheduled-sync")
        win.shot(case + "-result", 1280, "light")
    verify_import(db, win.receipt, case, 1 if case == "complete" else previous)
    return next_run


def exercise(args, env, db, receipt):
    policy = register(env, db)
    configure(args, env, receipt)
    started = time()
    with opened(args, env, receipt, "light") as win:
        panel(win)
        deadline = schedule_info(win, "Never")
        require(deadline >= started + INTERVAL - 1, "Restart reused an earlier deadline")
        permissions(win, True, False)
        win.layout(720)
        win.shot("reopened", 720, "light", "Allow SSH", "Allow online price updates")
        win.layout(1280)
        require(calls(env) == REGISTRATION, "Startup triggered SSH")
        if args.settings_only:
            click_control(win, "schedule-reset")
            saved(win, "schedule-reset", 0)
            schedule_info(win, "Never", 0)
        else:
            leave(win, "Sync")
            save(args.out / "armed.json", dict(due=deadline, started=started, pid=win.app.pid))
            next_run = round_trip(win, db, deadline, args.worker)
            if args.two_rounds and args.worker == "complete":
                leave(win, "Sync again")
                round_trip(win, db, next_run, "cancel", previous=1)
    if args.settings_only:
        with opened(args, env, receipt, "light") as win:
            panel(win)
            schedule_info(win, "Never", 0)
            ids = win.shot("disabled", 1280, "light")
            require(not any(ids[k]["enabled"] for k in ("schedule-ssh", "schedule-pricing")),
                    "Disabled schedule left permissions available")
            permissions(win, False, False)
            leave(win, "Sync")
    expected = 0 if args.settings_only else 1 + int(args.two_rounds and args.worker == "complete")
    commands = calls(env)
    receipt["commands"] = commands
    require(commands[:2] == REGISTRATION and len(commands) == 2 + expected and
            all(cmd.startswith(PULL) for cmd in commands[2:]) and
            receipt["ssh_children"]["light"] == expected, "Extra or missing SSH child")
    require(digest(db.parent / "sync-policy.json") == policy, "Schedule changed shared policy")
    verify_import(db, receipt, "after close", int(args.worker == "complete" and not args.settings_only))
    if not args.settings_only:
        # Only after opened() has verified the whole Job is empty, prove the
        # worker permit is usable and a cancelled import is recoverable.
        (Path(env["SSH_FIXTURE"]) / "mode").write_text("ok")
        invoke(env, "remote", "sync", "--host", "schedulelab")
        require(len(calls(env)) == len(commands) + 1, "Recovery did not issue exactly one pull")
        verify_import(db, receipt, "CLI recovery", 1)


def worker(args):
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out = args.out / args.worker
    args.out.mkdir()
    receipt = dict(passed=False, lane="private-desktop", scenario=args.worker, launches=[], steps=[],
                   images=[], windows=sys.getwindowsversion().build, exe_sha256=digest(args.exe),
                   cli_sha256=digest(args.cli), ssh_sha256=digest(args.ssh))
    try:
        require(receipt["ssh_sha256"] == SSH_SHA256, "Use only the sealed #111 SSH substitute")
        with TemporaryDirectory(dir=args.out) as work:
            root = Path(work)
            env, db = fixture(args.db, root)
            receipt["input_sha256"] = digest(db)
            bin_dir = root / "bin"
            prepare(bin_dir, args.cli, args.ssh, env)
            args.exe = Path(shutil.copy(args.exe, bin_dir))
            for key, binary in (("ssh", "ssh.exe"), ("cli", "llmusage.exe"), ("exe", args.exe.name)):
                require(digest(bin_dir / binary) == receipt[key + "_sha256"], "Binary copy changed")
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                exercise(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        require(receipt["images"] and all(digest(args.out / img["file"]) == img["sha256"]
                                          for img in receipt["images"]), "Screenshot mismatch")
        require("schedulelab.invalid" not in json.dumps(receipt), "Unmasked SSH target")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


def replay(args):
    cases = ["complete"] if args.settings_only else ["complete", "cancel", "busy"]
    timeout = 180 if args.settings_only else 1980 if args.two_rounds else 1080
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, lane="private-desktop", timeout_seconds=timeout, scenarios={},
                   exe_sha256=digest(args.exe), steps=[], images=[], launches=[])
    try:
        # Contain the private-desktop launchers, UIA observers and CLI as well
        # as the per-window Jobs. No launcher may outlive this replay.
        with ExitStack() as stack:
            name = rf"Local\llmusage-113-{uuid4().hex}"
            job = stack.enter_context(closing(win32job.CreateJobObject(None, name)))
            key = win32job.JobObjectExtendedLimitInformation
            limits = win32job.QueryInformationJobObject(job, key)
            limits["BasicLimitInformation"]["LimitFlags"] |= win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            win32job.SetInformationJobObject(job, key, limits)
            handles = {}
            for case in cases:
                cmd = subprocess.list2cmdline([sys.executable, "-B", *sys.argv, "--worker", case])
                process, thread, _, _ = win32process.CreateProcess(
                    sys.executable, cmd, None, None, False, wc.CREATE_SUSPENDED | wc.CREATE_NO_WINDOW,
                    None, None, win32process.STARTUPINFO())
                handles[case] = stack.enter_context(closing(process))
                with closing(thread):
                    try:
                        win32job.AssignProcessToJobObject(job, process)
                    except Exception:
                        win32api.TerminateProcess(process, 1)
                        raise
                    win32process.ResumeThread(thread)
            status = win32event.WaitForMultipleObjects(list(handles.values()), True, timeout * 1000)
            require(status == win32event.WAIT_OBJECT_0, "Private replay deadline exceeded")
            for case, process in handles.items():
                path = args.out / case / "receipt.json"
                result = json.loads(path.read_bytes())
                exit_code = win32process.GetExitCodeProcess(process)
                success = (exit_code == 0 and result["passed"] and
                           result["exe_sha256"] == receipt["exe_sha256"])
                receipt["scenarios"][case] = dict(passed=success, exit_code=exit_code,
                                                  receipt_sha256=digest(path))
                receipt["launches"].extend(result["launches"])
                for image in result["images"]:
                    receipt["images"].append(dict(image, file=case + "/" + image["file"],
                                                  step_count=len(receipt["steps"]) + image["step_count"]))
                receipt["steps"].extend(dict(scenario=case, step=s["step"]) for s in result["steps"])
            require(all(r["passed"] for r in receipt["scenarios"].values()), "Failed private scenario")
            info = win32job.JobObjectBasicAccountingInformation
            until("Resident replay process", lambda: not win32job.QueryInformationJobObject(job, info)["ActiveProcesses"])
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "db", "ssh", "out"):
        parser.add_argument("--" + key, required=True, type=lambda p: Path(p).resolve())
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--settings-only", action="store_true")
    mode.add_argument("--two-rounds", action="store_true")
    parser.add_argument("--worker", choices=("complete", "cancel", "busy"), help=argparse.SUPPRESS)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.worker:
        return replay(args)
    return worker(args) if args.desktop else private_desktop()


if __name__ == "__main__":
    sys.exit(main())
