"""Replay the directly displayed Settings forms with fake SSH and synthetic credentials.

The offline case keeps every outbound path observable: a loopback proxy counts
network attempts, batch oplocks report any open of a credential file, and the
SSH stand-in logs its calls. The same detectors must fire once the user acts.
"""
import argparse
from contextlib import closing, contextmanager
import ctypes
from ctypes import wintypes
from hashlib import sha256
import json
from pathlib import Path
import shutil
import socket
import sqlite3
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from time import sleep

from PIL import Image, ImageChops
import psutil
import win32con as wc
import win32gui as gui

from reading_window import visible
from shell_window import (USER, assert_private, check_exe, digest, fixture, private_desktop,
                          require, save, until)
from ssh_cli import calls, invoke, prepare
from ssh_window import click_control, exclusive_policy, opened as launched, slow_release

FORMS = ("source-", "ssh-", "sync-", "schedule")
ACTIONS = ("ControlType.Button", "ControlType.Edit", "ControlType.RadioButton", "ControlType.CheckBox")
# Former category name in Chinese and English, its setting, and the category that now holds it.
FORMER = [
    ("常规", "General", None, "general"),
    ("外观与排版", "Appearance & Typography", None, "appearance"),
    ("数据来源", "Data sources", "local-sources", "data"),
    ("SSH", "SSH", "remote-hosts", "data"),
    ("同步", "Sync", "sync-defaults", "data"),
    ("定时同步", "Schedule", "scheduled-sync", "data"),
    ("额度", "Quota", "quota-providers", "general"),
]


class Proxy:
    """Every HTTP client in the isolated profile is configured to dial this socket."""
    def __init__(self, env):
        self.hits = 0
        self.socket = socket.create_server(("127.0.0.1", 0))
        for key in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"):
            env[key] = "http://127.0.0.1:%d" % self.socket.getsockname()[1]
        Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                peer, _ = self.socket.accept()
            except OSError:
                return
            self.hits += 1
            peer.close()


class Overlapped(ctypes.Structure):
    _fields_ = [("internal", ctypes.c_size_t), ("high", ctypes.c_size_t),
                ("offset", ctypes.c_uint64), ("event", wintypes.HANDLE)]


class Guard:
    """Hold a batch oplock. NTFS breaks it before another process can open the file."""
    def __init__(self, path):
        self.path, self.opened = path, False
        self.api = api = ctypes.WinDLL("kernel32", use_last_error=True)
        api.CreateFileW.restype = api.CreateEventW.restype = wintypes.HANDLE
        api.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
                                    wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        api.CreateEventW.argtypes = [ctypes.c_void_p, wintypes.BOOL, wintypes.BOOL, wintypes.LPCWSTR]
        api.DeviceIoControl.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD,
                                        ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
        api.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        api.CloseHandle.argtypes = [wintypes.HANDLE]
        self.file = api.CreateFileW(str(path), 0x80000000, 7, None, 3, 0x40000000, None)
        require(self.file != wintypes.HANDLE(-1).value, "Cannot guard the synthetic credential")
        self.wait = Overlapped(event=api.CreateEventW(None, True, False, None))
        granted = api.DeviceIoControl(self.file, 0x00090008, None, 0, None, 0, None, ctypes.byref(self.wait))
        require(not granted and ctypes.get_last_error() == 997, "Batch oplock was refused")
        Thread(target=self.watch, daemon=True).start()

    def watch(self):
        self.api.WaitForSingleObject(self.wait.event, 0xFFFFFFFF)
        self.opened = True
        self.api.CloseHandle(self.file)  # Acknowledge, so the reader can continue.


def credentials(env):
    home = Path(env["USERPROFILE"])
    files = {
        home / ".claude/.credentials.json": {"claudeAiOauth": {"accessToken": "synthetic-claude"}},
        Path(env["CODEX_HOME"]) / "auth.json": {"tokens": {"access_token": "synthetic-codex"}},
        home / ".grok/auth.json": {"synthetic": {"key": "synthetic-grok"}},
    }
    for file, value in files.items():
        file.parent.mkdir(parents=True, exist_ok=True)
        save(file, value)
    return [Guard(file) for file in files]


def logical(db):
    """Every row of every table, the shared policy and the preferences."""
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        tables = [name for name, in con.execute("select name from sqlite_master where type='table' order by name")]
        rows = {name: sha256(repr(con.execute(f'select * from "{name}"').fetchall()).encode()).hexdigest()
                for name in tables}
    for name in ("sync-policy.json", "cache/subscription-usage.json"):
        file = db.parent / name
        rows[name] = digest(file) if file.exists() else "absent"
    return rows


@contextmanager
def opened(args, env, receipt, theme="light"):
    with launched(args, env, receipt, theme) as win:
        win.query = win.query.replace("::CheckBox) {", """::CheckBox -or
                    $c.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton) {""")
        # The observer was started with the query without radio buttons.
        with win.observer():
            yield win


def alt_left(win):
    with win.hold(wc.VK_MENU, wc.VK_LMENU):
        win.key(wc.VK_LEFT)


def focused(nodes):
    return [n["id"] or n["name"] for n in nodes if n["focused"]]


def tab_until(win, target):
    """Only the keyboard moves. The focused control must be scrolled into view."""
    for _ in range(90):
        win.key(wc.VK_TAB)
        nodes = win.snapshot()
        if focused(nodes) == [target]:
            shown(win, target)
            return
    raise RuntimeError("Could not tab to " + target)


def shown(win, target):
    def inside():
        try:
            visible(win.snapshot(), target, "settings-list")
            return True
        except RuntimeError:
            return False
    until(f"{target} stayed outside the visible page", inside, timeout=2)


def settings(win, category=None):
    win.ctrl(",")
    win.focus("enter settings", "settings-back")
    if category:
        click_control(win, category)
        win.focus("open " + category, category)


def offline(args, env, receipt, db):
    proxy = Proxy(env)
    env.pop("LLMUSAGE_PRICING_REFRESH", None)
    save(db.parent / "desktop.json", dict(locale="zh", theme="light"))
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["codex", "claude"])))
    invoke(env, "remote", "add", "offlinelab", "offlinelab.invalid")
    log = Path(env["SSH_FIXTURE"]) / "calls"
    log.write_text("")
    guards = credentials(env)
    with opened(args, env, receipt) as win:
        sleep(1)
        require(not proxy.hits and not any(g.opened for g in guards), "Detector fired before Settings opened")
        before = logical(db)
        settings(win)
        for category in ("data", "appearance", "general", "data", "general", "data"):
            click_control(win, category)
            win.focus("visit " + category, category)
            sleep(.3)
        win.see("forms shown", "测试连接", "保存", contains=["本地同步来源 · ", "SSH 主机 · ", "同步范围与并发 · ", "自动同步 · "])
        win.shot("data-page", 1280, "light")
        for name, _, target, _ in FORMER:
            if target:
                win.ctrl("F")
                win.enter(name)
                win.key(wc.VK_RETURN)
                win.focus("offline jump " + name, target)
                win.key(wc.VK_ESCAPE)
                win.key(wc.VK_ESCAPE)
        sleep(2)
        children = (Path(env["SSH_FIXTURE"]) / "children-light").read_text()
        remote = [c for c in win.app.net_connections("inet") if c.raddr]
        observed = dict(proxy=proxy.hits, credentials=[g.path.name for g in guards if g.opened],
                        ssh=calls(env), children=children, connections=len(remote))
        receipt["offline"] = observed
        require(not any(observed.values()), "Settings left the local configuration: " + str(observed))
        require(logical(db) == before, "Opening Settings changed stored data")

        # The same detectors must notice a deliberate test and a deliberate quota query.
        click_control(win, "data")
        win.choose_id("ssh-label")
        win.enter("probe")
        win.choose_id("ssh-target")
        win.enter("probe.invalid")
        win.choose_id("ssh-test")
        win.see("deliberate test", contains=["测试通过"])
        require(calls(env) == ["llmusage --version", "llmusage remote handshake"], "Missing deliberate SSH call")
        win.key(wc.VK_ESCAPE)
        win.see("report again", "额度")
        win.click("额度")
        until("The quota page did not trip the detectors",
              lambda: proxy.hits and all(g.opened for g in guards[:2]), timeout=20)
        receipt["offline_control"] = dict(proxy=proxy.hits, credentials=[g.opened for g in guards])
    proxy.socket.close()


def results(nodes):
    start = next(i for i, n in enumerate(nodes) if n["id"] == "settings-list")
    return [n["id"] for n in nodes[start:] if n["role"] == "ControlType.Button"]


def aliases(args, env, receipt, db):
    for index, (language, theme) in enumerate([("zh", "light"), ("en", "dark")]):
        en = language == "en"
        save(db.parent / "desktop.json", dict(locale=language, theme=theme))
        with opened(args, env, receipt, theme) as win:
            settings(win)
            for names in FORMER:
                query, target, category = names[index], *names[2:]
                other = names[1 - index]
                win.ctrl("F")
                win.enter(other)  # Both languages work, whatever language is shown.
                both = results(win.see("find " + other))
                win.ctrl("F")
                win.ctrl("A")
                win.enter(query)
                nodes = win.see("find " + query, "Search results" if en else "搜索结果")
                found = results(nodes)
                receipt.setdefault("aliases", []).append([other, both, query, found])
                require(found and found[0] == (target or found[0]) and found == both, f"{query} found {found} and {both}")
                win.key(wc.VK_RETURN)
                nodes = win.focus("land on " + query, found[0])
                require([n["id"] for n in nodes if n["selected"] and n["id"] in ("general", "appearance", "data")]
                        == [category], "Wrong category for " + query)
                frame = f"land-{language}-{found[0]}"
                until("Landing was not finished", lambda: not any("…" in (n["name"] or "") for n in win.snapshot()
                                                                  if n["role"] == "ControlType.StatusBar"))
                win.capture(1280, theme, frame)
                lit = receipt["images"][-1]["file"]
                shown(win, found[0])
                sleep(2)
                win.capture(1280, theme, frame)
                plain = receipt["images"][-1]["file"]
                with Image.open(args.out / lit) as a, Image.open(args.out / plain) as b:
                    changed = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > 12 else 0)
                    strength = changed.histogram()[255]
                receipt["images"][-1]["highlight_px"] = strength
                require(strength > 300, f"{query} was not highlighted briefly: {strength} px")
                win.key(wc.VK_ESCAPE)
                win.key(wc.VK_ESCAPE)


def tabbed(win):
    """Press Tab once and wait for the focus to move."""
    before = focused(win.snapshot())
    win.key(wc.VK_TAB)
    until("Tab did not move the focus", lambda: focused(win.snapshot()) not in ([], before), timeout=2)
    return focused(win.snapshot())[0]


def ranking(args, env, receipt, db):
    """Tab and the document follow the order in which the results are shown.

    The same rows also belong to the categories, so visit those before and after."""
    def general(win):
        click_control(win, "general")
        win.focus("general", "general")
        stops = [tabbed(win)]
        while not stops[-1].startswith("caption-"):
            stops.append(tabbed(win))
        return stops

    for language, heading, queries in [("zh", "搜索结果", ("同步", "codex", "授权")),
                                       ("en", "Search results", ("Sync", "claude", "Enabled"))]:
        save(db.parent / "desktop.json", dict(locale=language, theme="light"))
        with opened(args, env, receipt) as win:
            settings(win)
            for category in ("data", "appearance"):
                click_control(win, category)
                win.focus("visit " + category, category)
            stops = general(win)
            require(stops[2:5] == ["language", "language-0", "language-1"] and "statistics-refresh" in stops
                    and "quota-providers" not in stops, f"General visits {stops}")
            for query in queries:
                win.ctrl("F")
                win.ctrl("A")
                win.enter(query)
                nodes = win.see("rank " + query, heading)
                tree = results(nodes)
                seen = sorted((n for n in nodes if n["id"] in tree), key=lambda n: n["y"])
                seen = [n["id"] for n in seen]
                require(len(seen) > 1, f"{query} needs several results")
                walked = [tabbed(win)]
                while walked[0] not in seen:
                    walked = [tabbed(win)]
                walked += [tabbed(win) for _ in seen[1:]]
                require(walked == seen, f"{query} shows {seen}, Tab visits {walked}")
                shown(win, walked[-1])
                with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                    back = walked[-1:] + [tabbed(win) for _ in seen[1:]]
                receipt.setdefault("ranking", []).append(
                    dict(query=query, shown=seen, tree=tree, tab=walked, back=back))
                require(seen == tree == back[::-1], f"{query} shows {seen}, not {tree} or {back}")
            require(general(win) == stops, "Searching changed the order of General")


def prepare_many(env, db):
    """20 registered hosts and several extra folders, all through the CLI or the policy file."""
    home = Path(env["USERPROFILE"])
    folders = {key: [home / "Documents" / f"{key}-{n}" for n in range(3)] for key in ("pi", "cindy")}
    for folder in sum(folders.values(), []):
        folder.mkdir()
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["pi", "cindy"], paths={
        key: dict(folders=[str(f) for f in value]) for key, value in folders.items()})))
    for n in range(20):
        invoke(env, "remote", "add", f"host{n:02}", f"host{n:02}.invalid")
    (Path(env["SSH_FIXTURE"]) / "calls").write_text("")


def actions(nodes):
    """Document order. Disabled SSH buttons keep their Tab stop and their reason."""
    return [n["id"] for n in nodes if n["role"] in ACTIONS and n["focusable"] and n["id"].startswith(FORMS)]


def order(args, env, receipt, db):
    prepare_many(env, db)
    for theme, width, text, scale in [("light", 1280, 14, 100), ("dark", 720, 20, 150)]:
        save(db.parent / "desktop.json", dict(locale="zh", theme=theme, text_size=text, ui_scale=scale,
                                              schedule_minutes=15))
        with opened(args, env, receipt, theme) as win:
            win.layout(width)
            settings(win, "data")
            win.see("all forms", contains=["host19", "host00"])
            win.capture(width, theme, "many")
            expected = actions(win.snapshot())
            kinds = [next(f for f in FORMS if key.startswith(f)) for key in expected]
            runs = [kind for index, kind in enumerate(kinds) if not index or kinds[index - 1] != kind]
            require(runs == list(FORMS), f"Forms interleave: {runs}")
            require(sum("-remove-" in k and k.startswith("source-") for k in expected) == 6
                    and sum(k.startswith("ssh-") and k.endswith(("-toggle", "-remove")) for k in expected) == 40,
                    "Missing hosts or folders")
            walked = []
            for key in expected:
                win.key(wc.VK_TAB)
                walked += focused(win.snapshot()) or [None]
                require(walked[-1] == key, f"Tab went to {walked[-1]} instead of {key}")
                shown(win, key)
            receipt.setdefault("tab_order", []).append(dict(width=width, text=text, scale=scale, stops=walked))
            win.capture(width, theme, "many-end")
            win.key(wc.VK_TAB)
            require(focused(win.snapshot())[0] not in expected, "Tab did not leave after the last form")
            for key in reversed(expected[-10:]):
                with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                    win.key(wc.VK_TAB)
                require(focused(win.snapshot()) == [key], "Shift+Tab is not the reverse order")
            require(not calls(env), "Walking the forms contacted SSH")


def keyboard(args, env, receipt, db):
    """Complete every form without a pointer in the narrowest and largest layout."""
    policy, prefs = db.parent / "sync-policy.json", db.parent / "desktop.json"
    save(policy, dict(version=1, sources=dict(enabled=["codex"])))
    save(prefs, dict(locale="en", theme="light", text_size=20, ui_scale=150))

    def stored(file, check):
        def passed():
            try:
                return check(json.loads(file.read_bytes()))
            except (OSError, ValueError, KeyError):
                return False
        until("Keyboard change was not saved", passed)

    with opened(args, env, receipt) as win:
        win.layout(720)
        win.ctrl(",")
        win.focus("enter by keyboard", "settings-back")
        win.capture(720, "light", "large-general")
        tab_until(win, "quota-provider-kimi")
        win.key(wc.VK_SPACE)
        stored(policy, lambda p: p["quota"]["providers"]["kimi"] is False)
        win.capture(720, "light", "large-quota")
        tab_until(win, "quota-ttl-600")
        win.key(wc.VK_RETURN)
        stored(policy, lambda p: p["quota"]["ttl_seconds"] == 600)
        for _ in range(60):
            with win.hold(wc.VK_SHIFT, wc.VK_LSHIFT):
                win.key(wc.VK_TAB)
            if focused(win.snapshot()) == ["data"]:
                break
        win.key(wc.VK_RETURN)
        win.focus("category by keyboard", "data")
        tab_until(win, "source-claude-toggle")
        win.key(wc.VK_SPACE)
        stored(policy, lambda p: sorted(p["sources"]["enabled"]) == ["claude", "codex"])
        win.capture(720, "light", "large-sources")
        tab_until(win, "ssh-label")
        win.enter("keylab")
        win.key(wc.VK_TAB)
        win.enter("keylab.invalid")
        tab_until(win, "ssh-test")
        win.key(wc.VK_RETURN)
        win.see("tested by keyboard", contains=["Test passed"])
        win.capture(720, "light", "large-ssh")
        tab_until(win, "ssh-save")
        win.key(wc.VK_RETURN)
        win.see("registered by keyboard", contains=["Registered and enabled"])
        require("keylab" in invoke(env, "remote", "list"), "Host was not registered")
        tab_until(win, "sync-days")
        win.enter("5")
        win.key(wc.VK_TAB)
        win.enter("3")
        tab_until(win, "sync-save")
        win.key(wc.VK_RETURN)
        stored(policy, lambda p: p["sync"] == dict(recent_days=5, parallelism=3))
        win.capture(720, "light", "large-sync")
        tab_until(win, "scheduled-sync-1")
        win.key(wc.VK_RETURN)
        stored(prefs, lambda p: p["schedule_minutes"] == 15)
        tab_until(win, "schedule-ssh")
        win.capture(720, "light", "large-schedule")
        tab_until(win, "schedule-reset")
        win.key(wc.VK_RETURN)
        stored(prefs, lambda p: not p.get("schedule_minutes"))


def busy_page(win, policy, days, interval):
    """Use every other form in the same category, then search inside it."""
    win.choose_id("source-claude-toggle")
    win.choose_id("sync-days")
    win.ctrl("A")
    win.enter(str(days))
    win.choose_id("sync-save")
    until("Sync defaults were not saved",
          lambda: json.loads(policy.read_bytes()).get("sync", {}).get("recent_days") == days)
    win.choose_id(f"scheduled-sync-{interval}")
    click_control(win, "data")
    win.ctrl("F")
    win.enter("SSH")
    win.see("search while SSH is open", "Search results")
    win.key(wc.VK_RETURN)
    win.focus("jump in the same category", "remote-hosts")


def register(args, env, receipt, db):
    """A passed test still registers its host after the other forms were saved in between."""
    policy, prefs = db.parent / "sync-policy.json", db.parent / "desktop.json"
    save(policy, dict(version=1, sources=dict(enabled=["codex"])))
    save(prefs, dict(locale="en", theme="light"))
    with opened(args, env, receipt) as win:
        settings(win, "data")
        for field, value in (("ssh-label", "latelab"), ("ssh-target", "latelab.invalid")):
            win.choose_id(field)
            win.enter(value)
        win.choose_id("ssh-test")
        win.see("passed", contains=["Test passed"])
        tested = calls(env)
        busy_page(win, policy, 4, 1)
        require(calls(env) == tested, "Another form contacted SSH")
        nodes = win.see("draft kept", contains=["Test passed"])
        values = {n["id"]: n["value"] for n in nodes if n["id"] in ("ssh-label", "ssh-target")}
        # UI Automation only gets the length of the target.
        require(values == {"ssh-label": "latelab", "ssh-target": "*" * len("latelab.invalid")}, f"Lost the draft: {values}")
        win.choose_id("ssh-save")
        win.see("registered", contains=["Registered and enabled"])
        win.shot("registered-late", 1280, "light")
    require("latelab" in invoke(env, "remote", "list"), "Host was not registered")
    document = json.loads(policy.read_bytes())
    require(sorted(document["sources"]["enabled"]) == ["claude", "codex"] and document["sync"]["recent_days"] == 4
            and json.loads(prefs.read_bytes())["schedule_minutes"] == 15, "Registration undid another form")


def ssh(args, env, receipt, db):
    root = Path(env["SSH_FIXTURE"])
    policy = db.parent / "sync-policy.json"
    save(policy, dict(version=1, sources=dict(enabled=["codex"])))
    save(db.parent / "desktop.json", dict(locale="en", theme="light"))

    def child():
        pid = int((root / "children-light").read_text().splitlines()[-1])
        process = psutil.Process(pid)
        require(process.ppid() == win.app.pid and Path(process.exe()).samefile(root / "ssh.exe"), "Wrong child")
        return process

    def start(button, note):
        count = len((root / "children-light").read_text().splitlines())
        (root / "mode").write_text("slow")
        win.choose_id(button)
        win.see("pending " + button, contains=[note])
        until("SSH did not start", lambda: len((root / "children-light").read_text().splitlines()) > count)
        (root / "mode").write_text("ok")
        return child()

    with opened(args, env, receipt) as win:
        settings(win, "data")
        for field, value in (("ssh-label", "longlab"), ("ssh-target", "longlab.invalid")):
            win.choose_id(field)
            win.enter(value)
        win.choose_id("ssh-test")
        win.see("passed", contains=["Test passed"])
        busy_page(win, policy, 4, 1)
        nodes = win.see("result kept", contains=["Test passed"])
        require(next(n for n in nodes if n["id"] == "ssh-save")["enabled"], "The passed test was dropped")
        win.shot("result-kept", 1280, "light")

        process = start("ssh-test", "Testing connection")
        busy_page(win, policy, 5, 2)
        win.see("test still running", contains=["Testing connection"])
        require(process.is_running(), "An action in the same category stopped the test")
        click_control(win, "general")
        until("Leaving the category kept the test running", lambda: not process.is_running())
        click_control(win, "data")
        nodes = win.see("idle after leaving", contains=["Testing checks version"])
        require(not next(n for n in nodes if n["id"] == "ssh-save")["enabled"], "A cancelled test can be saved")

        win.choose_id("ssh-test")
        win.see("passed again", contains=["Test passed"])
        process = start("ssh-save", "Checking again")
        click_control(win, "data")
        win.choose_id("scheduled-sync-3")
        win.choose_id("source-reload")
        win.see("registration still running", contains=["Checking again"])
        require(process.is_running(), "An action in the same category stopped the registration")
        click_control(win, "appearance")
        until("Leaving the category kept the registration running", lambda: not process.is_running())
        require("longlab" not in invoke(env, "remote", "list"), "A cancelled registration was written")

        click_control(win, "data")
        win.choose_id("ssh-label")
        win.ctrl("A")
        win.enter("longlab")
        win.choose_id("ssh-target")
        win.ctrl("A")
        win.enter("longlab.invalid")
        win.choose_id("ssh-test")
        win.see("passed before exit", contains=["Test passed"])
        win.key(wc.VK_ESCAPE)
        win.see("left settings", "Overview", absent=["Data & Sync"])
        settings(win, "data")
        nodes = win.see("reset after exit", contains=["Testing checks version"])
        require(not next(n for n in nodes if n["id"] == "ssh-save")["enabled"], "A test survived leaving Settings")


def receipts(args, env, receipt, db):
    """Another client holds the policy lock, so focus can move before the reply removes controls."""
    policy = db.parent / "sync-policy.json"
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["codex"])))
    save(db.parent / "desktop.json", dict(locale="en", theme="light"))
    invoke(env, "remote", "add", "focuslab", "focuslab.invalid")
    busy = "Not saved. Shared settings are busy. Reload when ready."
    broken = "Cannot read sync-policy.json. Restore a valid version 1 copy and reload."
    cases = [("quota-ttl-600", "quota-reload", "general", busy), ("source-detect", "source-reload", "data", broken),
             ("sync-save", "sync-reload", "data", busy)]
    with opened(args, env, receipt) as win:
        settings(win)
        for button, reload, category, reply in cases:
            for moved in (False, True):
                click_control(win, category)
                win.locate(button)
                intact = policy.read_bytes()
                with exclusive_policy(db.parent):
                    if reply == broken:
                        policy.write_text("{")
                    win.choose_id(button)
                    if moved:
                        click_control(win, category)
                        win.focus("moved away from " + button, category)
                    if reply == busy:
                        win.see("busy " + button, reply, timeout=8)
                nodes = win.see("reply to " + button, reply, timeout=8)
                gone = button not in {n["id"] for n in nodes}
                expected = category if moved else reload if gone else button
                until(f"Focus after {button} is {focused(win.snapshot())}, not {expected}",
                      lambda: focused(win.snapshot()) == [expected], timeout=2)
                receipt.setdefault("reply_focus", []).append(
                    dict(button=button, removed=gone, moved=moved, focus=[expected]))
                if not moved:
                    shown(win, expected)
                    win.shot("reply-" + button, 1280, "light")
                policy.write_bytes(intact)
                win.choose_id(reload)
                win.see("reloaded after " + button, absent=[reply])
        require(sum(r["removed"] and not r["moved"] for r in receipt["reply_focus"]) == 2, "No reply removed a control")

        for moved in (False, True):
            if moved:
                invoke(env, "remote", "add", "focuslab", "focuslab.invalid")
                click_control(win, "general")
                click_control(win, "data")
            win.choose_id("ssh-0-remove")
            win.focus("confirmation", "ssh-keep")
            if moved:
                with slow_release(db):
                    win.choose_id("ssh-confirm")
                    click_control(win, "data")
                    nodes = win.focus("moved away during removal", "data")
                    require("ssh-0-remove" in {n["id"] for n in nodes}, "The reply came too early")
                    win.see("removal reply", contains=["emoved"], timeout=20)
                expected = "data"
            else:
                win.choose_id("ssh-confirm")
                expected = "ssh-reload"
            win.see("host removed", contains=["emoved"])
            until("Row is still listed", lambda: "ssh-0-remove" not in {n["id"] for n in win.snapshot()})
            until(f"Focus after removal is {focused(win.snapshot())}", lambda: focused(win.snapshot()) == [expected],
                  timeout=2)
            receipt["reply_focus"].append(dict(button="ssh-confirm", removed=True, moved=moved, focus=[expected]))


def layers(args, env, receipt, db):
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["codex"])))
    save(db.parent / "desktop.json", dict(locale="en", theme="light"))
    invoke(env, "remote", "add", "layerlab", "layerlab.invalid")
    mode = Path(env["SSH_FIXTURE"]) / "mode"
    with opened(args, env, receipt) as win:
        for name, back in [("Esc", lambda: win.key(wc.VK_ESCAPE)), ("Alt+Left", lambda: alt_left(win))]:
            settings(win)
            win.ctrl("F")
            win.enter("SSH")
            win.key(wc.VK_RETURN)
            win.focus(name + ": jumped", "remote-hosts")
            for field, value in (("ssh-label", "slowlab"), ("ssh-target", "slowlab.invalid")):
                win.choose_id(field)
                win.enter(value)
            mode.write_text("slow")
            win.choose_id("ssh-test")
            win.see(name + ": pending test", contains=["Testing connection"])
            back()
            win.focus(name + ": cancels only the test", "ssh-test", contains=["Cancelled."], absent=["Search results"])
            win.choose_id("ssh-0-remove")
            win.focus(name + ": confirmation", "ssh-keep")
            back()
            nodes = win.focus(name + ": closes only the confirmation", "ssh-0-remove", absent=["Search results"])
            require("ssh-confirm" not in {n["id"] for n in nodes}, "Confirmation stayed open")
            back()
            win.focus(name + ": returns to the results", "edit-value", "Search results")
            win.key(wc.VK_RETURN)
            win.focus(name + ": jump again", "remote-hosts")
            win.choose_id("ssh-test")
            win.see(name + ": second test", contains=["Testing connection"])
            # Results opened over a running test close first. The test is the next layer.
            win.ctrl("F")
            win.enter("Theme")
            win.see(name + ": results over the test", "Search results")
            back()
            win.see(name + ": results closed, test running", contains=["Testing connection"], absent=["Search results"])
            back()
            win.see(name + ": then the test", "Data & Sync", contains=["Cancelled."])
            back()
            win.see(name + ": then Settings", "Overview", absent=["Data & Sync"])
            mode.write_text("ok")


def composition(args, env, receipt, db):
    """Diagnostic build only: F8 starts a composition and F9 commits it, as in popover_window."""
    save(db.parent / "sync-policy.json", dict(version=1, sources=dict(enabled=["codex"])))
    save(db.parent / "desktop.json", dict(locale="en", theme="light"))
    invoke(env, "remote", "add", "imelab", "imelab.invalid")
    with opened(args, env, receipt) as win:
        for name, back in [("Esc", lambda: win.key(wc.VK_ESCAPE)), ("Alt+Left", lambda: alt_left(win))]:
            settings(win)
            win.ctrl("F")
            win.enter("SSH")
            win.key(wc.VK_F8)
            back()
            win.focus(name + ": composing in search", "edit-value", "Search results")
            win.key(wc.VK_F9)
            win.ctrl("A")
            win.enter("SSH")
            win.key(wc.VK_RETURN)
            win.focus(name + ": jumped", "remote-hosts")
            win.choose_id("ssh-0-remove")
            win.choose_id("ssh-label")
            win.key(wc.VK_F8)
            back()
            nodes = win.focus(name + ": composing over a confirmation", "ssh-label", absent=["Search results"])
            require("ssh-confirm" in {n["id"] for n in nodes}, "A composing key closed the confirmation")
            win.key(wc.VK_F9)
            back()
            nodes = win.see(name + ": then the confirmation", "Data & Sync", absent=["Search results"])
            require("ssh-confirm" not in {n["id"] for n in nodes}, "Confirmation stayed open")
            back()
            win.focus(name + ": then the results", "edit-value", "Search results")
            back()
            back()
            win.see(name + ": then Settings", "Overview", absent=["Data & Sync"])


CASES = dict(offline=offline, aliases=aliases, ranking=ranking, order=order, keyboard=keyboard, ssh=ssh,
             register=register, receipts=receipts, layers=layers, composition=composition)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "ssh", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--case", choices=CASES, required=True)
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
    receipt = dict(passed=False, windows=sys.getwindowsversion().build, lane="private-desktop", case=args.case,
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe), cli_sha256=digest(args.cli),
                   ssh_sha256=digest(args.ssh))
    try:
        with TemporaryDirectory(dir=args.out) as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            base = Path(work) / "bin"
            prepare(base, args.cli, args.ssh, env)
            args.exe = Path(shutil.copy(args.exe, base))
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                CASES[args.case](args, env, receipt, db)
            finally:
                gui.DestroyWindow(anchor)
        require("synthetic-" not in json.dumps(receipt), "Synthetic credential leaked into UIA")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
