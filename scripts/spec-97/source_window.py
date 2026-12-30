"""Replay source settings on a private desktop using a disposable #98 DB copy."""
import argparse
from contextlib import closing, contextmanager
import ctypes
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory

from time import sleep
import win32api
import win32con as wc
import win32gui as gui
import win32process

from reading_window import ReadingWindow
from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)


def toggle(win, source):
    node, _ = win.locate(f"source-{source}-toggle")
    win.check()
    x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"])))
    w, h = win.size()
    require(win.owned() and node["enabled"] and not node["offscreen"] and
            node["role"] == "ControlType.CheckBox" and 0 <= x < w and 0 <= y < h,
            "Checkbox outside the owned client")
    for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                       (wc.WM_LBUTTONUP, 0)]:
        gui.PostMessage(win.hwnd, msg, state, win32api.MAKELONG(x, y))
    sleep(.2)


@contextmanager
def opened(args, env, receipt, theme):
    with launch(args.exe, env) as pid:
        win = ReadingWindow(pid, env, args.out, receipt)
        win.query = win.query.replace("::ListItem) {", """::ListItem -or
            $c.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton -or
            $c.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox) {""")
        with win.observer():
            win.layout(1280)
            receipt["dpi"] = win.dpi
            win.see("initial overview", "3,028")
            win.private_input(args.desktop, theme, "auto")
            yield win
            win.close()


def choose(args, win, source, path, cancel):
    """Only address and filename controls on this app's private native dialog."""
    docs = Path(win.env["USERPROFILE"]) / "Documents"
    require(path.parent == docs == docs.resolve() and path.resolve() == path and path.exists(),
            "Source outside the synthetic documents directory")
    kind = "file" if path.is_file() else "folder"
    win.choose_id(f"source-{source}-{kind}")

    def owned(hwnd):
        return win.owned() and win32process.GetWindowThreadProcessId(hwnd)[1] == win.app.pid

    def picker():
        assert_private(args.desktop)
        USER.GetLastActivePopup.restype = ctypes.c_void_p
        popup = USER.GetLastActivePopup(ctypes.c_void_p(win.hwnd))
        if not popup or popup == win.hwnd:
            return None
        require(owned(popup) and gui.GetWindow(popup, wc.GW_OWNER) == win.hwnd
                and gui.GetAncestor(popup, wc.GA_ROOTOWNER) == win.hwnd
                and not gui.IsWindowEnabled(win.hwnd)
                and gui.GetClassName(popup) == "#32770", "Foreign picker")
        return popup

    dialog = until("Missing owned path picker", picker)
    proof = dict(source=source, kind=kind, cancel=cancel, owner=True)
    win.receipt.setdefault("pickers", []).append(proof)

    def read(hwnd):
        require(dialog == picker() and owned(hwnd), "Unexpected picker control")
        buf = ctypes.create_unicode_buffer(32768)
        gui.SendMessageTimeout(hwnd, wc.WM_GETTEXT, len(buf), ctypes.addressof(buf),
                               wc.SMTO_ABORTIFHUNG, 2000)
        return buf.value

    def address(directory):
        edits, bars = [], []

        def inspect(hwnd, _):
            ids = (14148,) if kind == "folder" else (1001, 1148)
            if owned(hwnd) and gui.GetClassName(hwnd) == "Edit" and gui.GetDlgCtrlID(hwnd) in ids:
                edits.append(hwnd)
            if (kind == "file" and owned(hwnd) and gui.GetClassName(hwnd) == "ToolbarWindow32"
                    and gui.IsWindowVisible(hwnd)):
                parent = gui.GetParent(hwnd)
                if owned(parent) and gui.GetClassName(parent) == "Breadcrumb Parent":
                    bars.append(hwnd)
            return True

        require(dialog == picker(), "Unexpected active dialog")
        gui.EnumChildWindows(dialog, inspect, None)
        # The native folder dialog shows only the selected leaf name. The app
        # also requires its initialization callback to match the full path.
        if kind == "folder":
            matched = len(edits) == 1 and read(edits[0]).casefold() == directory.name.casefold()
        else:
            matched = len(bars) == 1 and read(bars[0]).casefold().endswith(str(directory).casefold())
        proof.update(matched=matched, edits=len(edits), bars=len(bars))
        return edits[0] if matched and len(edits) == 1 else None

    edit = until("Picker has no isolated address or edit", lambda: address(docs))
    # The shell populates the edit before it finishes initializing the
    # dialog. Recheck visibility, ownership and address after it settles.
    sleep(.45)
    require(gui.IsWindowVisible(dialog) and gui.IsWindowVisible(edit) and
            address(docs) == edit, "Picker moved before the selection")
    name = str(path) if kind == "folder" else path.name
    text = ctypes.create_unicode_buffer(name)
    require(dialog == picker() and owned(edit), "Picker lost focus")
    gui.SendMessageTimeout(edit, wc.WM_SETTEXT, 0, ctypes.addressof(text),
                           wc.SMTO_ABORTIFHUNG, 2000)
    require(read(edit) == name, "Picker rejected the test name")
    action = gui.GetDlgItem(dialog, wc.IDCANCEL if cancel else wc.IDOK)
    require(action and dialog == picker() and owned(action)
            and gui.IsWindowEnabled(action) and gui.IsWindowVisible(action),
            "Missing picker action")
    if cancel:
        gui.PostMessage(edit, wc.WM_KEYDOWN, wc.VK_ESCAPE, 1)
    else:
        gui.PostMessage(action, wc.BM_CLICK, 0, 0)
    until("Path picker did not close", lambda: not gui.IsWindow(dialog) and win.owned())
    sleep(.3)
    win.check()
    proof["closed"] = True


def counts(db):
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        totals = conn.execute(
            "SELECT count(*), coalesce(sum(total_tokens),0) FROM usage_event "
            "WHERE source='pi' AND host_id='local'").fetchone()
        others = []
        for table in ("usage_event", "source_file", "source_cursor"):
            others.append(conn.execute(
                f"SELECT * FROM {table} WHERE source!='pi' OR host_id!='local' ORDER BY rowid"
            ).fetchall())
        return totals, others


def run(args, env, receipt, prefs):
    file = prefs.with_name("sync-policy.json")
    save(prefs, dict(locale="en", theme="light", filter={"timezone": "America/New_York"}))

    def synced(*expected, override=None, fresh=False):
        before = digest(file)
        child = env.copy()
        if fresh:
            empty = file.parent / "fresh-profile"
            empty.mkdir()
            (empty / file.name).write_bytes(file.read_bytes())
            child["LLMUSAGE_HOME"] = str(empty)
        extra = ["--source", override] if override else []
        result = subprocess.run([args.cli, "sync", "--json-events", *extra], env=child,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        require(result.returncode == 0, "CLI sync failed")
        events = [json.loads(line) for line in result.stdout.splitlines()]
        actual = sorted(e["source"] for e in events if e["event"] == "source_finished")
        # #98 edge has no token accounting markers for local Claude and Codex.
        # They count toward the summary but are skipped before parser startup.
        protected = set() if fresh else {"claude", "codex"}
        receipt.setdefault("sync", []).append(dict(override=override, fresh=fresh,
            sources=actual, summary=events[-1]["summary"]))
        require(events[-1]["summary"]["sources"] == len(expected) and
                sorted(set(expected) - protected) == actual and before == digest(file),
                f"Different CLI scope {actual}")

    def enabled(*sources):
        def changed():
            return file.exists() and sorted(json.loads(file.read_bytes())["sources"]["enabled"]) == sorted(sources)
        until("Desktop did not persist the selection", changed)
        receipt.setdefault("saved", []).append(sources)

    with opened(args, env, receipt, "light") as win:
        win.ctrl(",")
        win.see("entry", "Data sources")
        win.click("Data sources")
        ids = win.shot("source-list", 1280, "light", "Disable all", "Check paths")
        controls = [v for k, v in ids.items() if k.endswith("-toggle") and k.startswith("source-")]
        require(len(controls) >= 12 and all(n["role"] == "ControlType.CheckBox"
                and n["focusable"] and min(n["width"], n["height"]) * 96 / win.dpi >= 44
                for n in controls), "Missing source checkbox or insufficient hit area")
        details = [n for n in receipt["steps"][-1]["uia"] if "Automatic ·" in n["name"]]
        require(len(details) == len(controls), "Missing source descriptions in accessibility tree")
        win.click("Disable all")
        enabled()
        win.see("saved", "Saved for the next sync.")
        synced()
        win.key(wc.VK_TAB)
        win.focus("keyboard on first source", "source-codex-toggle")
        win.key(wc.VK_SPACE)
        enabled("codex")
        toggle(win, "claude")
        enabled("claude", "codex")
        toggle(win, "antigravity_ide")
        enabled("antigravity_ide", "claude", "codex")
        synced("antigravity_ide", "claude", "codex")
        synced("antigravity_ide", "claude", "codex", fresh=True)
        synced("pi", override="pi")
        win.find("Claude", "local-sources", "Local sync sources")
        win.choose_id("source-detect")
        win.layout(720)
        win.shot("source-search", 720, "light", "Claude · Enabled")
        win.see("filtered", absent=["Codex · Enabled"], contains=["Not found", "Legacy history protected"])

    save(prefs, dict(locale="zh", theme="dark", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "dark") as win:
        win.ctrl(",")
        win.see("reopened", "数据来源")
        win.click("数据来源")
        win.shot("source-restored", 1280, "dark", "Codex · 已启用")
        save(file, dict(version=1, sources=dict(enabled=[])))
        win.click("全部启用")
        win.see("conflict", contains=["未保存"])
        enabled()
        win.click("重新加载")
        win.see("external", "Codex · 已停用")
        file.write_bytes(b"{")
        win.click("重新加载")
        win.shot("source-recovery", 1280, "dark")
        win.see("corrupt original", absent=["全部启用"], contains=["无法读取 sync-policy.json"])
        require(file.read_bytes() == b"{", "Replaced a damaged policy")
        target = file.parent / "masked-synthetic-folder"
        target.mkdir()
        save(file, dict(version=1, sources=dict(enabled=["codex"],
                  paths=dict(claude=dict(folders=[str(target)])))))
        win.click("重新加载")
        win.see("repaired", "Codex · 已启用")
        win.ctrl("F")
        win.focus("search box", "edit-value")
        win.enter("Claude")
        win.see("find Claude", "本地同步来源", "搜索结果")
        win.key(wc.VK_RETURN)
        win.focus("reveal local-sources", "local-sources", "本地同步来源")
        win.see("repaired custom folder", "Claude · 已停用", contains=["自定义目录"])
        win.click("检测路径")
        nodes = win.see("custom folder found", contains=["已发现"])
        require("masked-synthetic-folder" not in json.dumps(nodes), "Unmasked path")
        win.choose_id("source-claude-auto")
        until("Did not restore automatic discovery",
              lambda: "claude" not in json.loads(file.read_bytes())["sources"]["paths"])
        synced("codex")

    # Synthetic live Pi and disabled OpenCode both carry importable records.
    docs = Path(env["USERPROFILE"]) / "Documents"
    require(not list(docs.iterdir()), "Unexpected synthetic documents")
    folder = docs / "opaque-pi-folder"
    folder.mkdir()
    sqlite = docs / "opaque-opencode.sqlite"
    with closing(sqlite3.connect(sqlite)) as external:
        external.executescript("""
            CREATE TABLE project(id TEXT PRIMARY KEY, worktree TEXT);
            CREATE TABLE session(id TEXT PRIMARY KEY, project_id TEXT);
            CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
            INSERT INTO message VALUES ('msg', 's', 1767312000000,
              '{"id":"msg","role":"assistant","modelID":"gpt-5","tokens":{"input":14,"output":1},"time":{"created":1767312000000,"completed":1767312000000}}');
        """)
    original = digest(sqlite)
    db = file.parent / "llmusage.db"

    def seed(index):
        msg = dict(type="message", timestamp=f"2026-01-0{index}T00:00:00.000Z",
                   message=dict(role="assistant", model="gpt-5", usage=dict(input=10, output=5)))
        (folder / f"session-{index}.jsonl").write_text(json.dumps(msg) + "\n", encoding="utf-8")

    def check(stage, inserted):
        (events, tokens), remaining = counts(db)
        require((events, tokens) == (base[0]+inserted, base[1]+15*inserted)
                and remaining == untouched and original == digest(sqlite),
                f"{stage} import or exclusion mismatch")
        receipt.setdefault("writes", []).append(
            dict(stage=stage, inserted=inserted, tokens=tokens-base[1], others_unchanged=True))

    base, untouched = counts(db)
    seed(1)
    save(prefs, dict(locale="en", theme="light", filter={"timezone": "America/New_York"}))
    with opened(args, env, receipt, "light") as win:
        win.ctrl(",")
        win.see("picker entry", "Data sources")
        win.click("Data sources")
        win.click("Disable all")
        enabled()
        if args.preconfigured:
            # Some private Windows desktops cannot host a Shell dialog.
            # Exercise the actual writer and readers without claiming that dialog.
            save(file, dict(version=1, sources=dict(enabled=[], paths=dict(
                pi=dict(folders=[str(folder)]), opencode=dict(file=str(sqlite))))))
            win.click("Reload")
            win.see("fixture reloaded", "Codex · Disabled", contains=["Reads usage files only"])
        else:
            for source, target in [("pi", folder), ("opencode", sqlite)]:
                before = digest(file)
                choose(args, win, source, target, True)
                require(before == digest(file), "Cancel changed policy")
                choose(args, win, source, target, False)
                expected = {"file": str(target)} if target.is_file() else {"folders": [str(target)]}
                until("Wrong recorded location",
                      lambda: json.loads(file.read_bytes())["sources"]["paths"].get(source) == expected)
            second = docs / "opaque-pi-extra"
            second.mkdir()
            choose(args, win, "pi", second, False)
            until("Did not append to the Pi selection",
                  lambda: json.loads(file.read_bytes())["sources"]["paths"]["pi"] ==
                  {"folders": [str(folder), str(second)]})
            win.see("per-folder actions", "Pi · Remove folder 1", "Pi · Remove folder 2")
            win.locate("source-pi-remove-1")
            win.shot("source-multiple", 1280, "light")
            before = digest(file)
            choose(args, win, "pi", second, False)
            win.see("duplicate rejected", contains=["Not saved"])
            require(digest(file) == before, "Duplicate changed policy")
            win.choose_id("source-reload")
            win.see("reload after duplicate", contains=["Reads usage files only"])
            win.choose_id("source-pi-remove-1")
            until("Removal changed the wrong folder",
                  lambda: json.loads(file.read_bytes())["sources"]["paths"]["pi"] ==
                  {"folders": [str(folder)]})
            win.focus("focus after removal", "source-pi-folder")
            win.see("last folder retained", absent=["Pi · Remove folder 1"])
        toggle(win, "pi")
        enabled("pi")
        win.locate("source-reload")
        win.shot("source-selected", 1280, "light")
        require("opaque-" not in json.dumps(win.snapshot()), "Picker path was exposed")
        synced("pi")
        require(receipt["sync"][-1]["summary"]["total_inserted"] == 1, "No CLI write")
        check("CLI", 1)
        seed(2)
        win.key(wc.VK_ESCAPE)
        win.see("collapse source settings", "Back", absent=["Disable all"])
        win.click("Back")
        win.see("back to reports", "Sync")
        win.click("Sync")
        win.see("GPUI sync scope", "Start sync", contains=["pi (paths 1)", "All time"])
        win.click("Start sync")
        win.see("GPUI sync completed", "Sync again", timeout=25)
        check("GPUI", 2)
        win.ctrl(",")
        win.see("automatic discovery", "Data sources")
        win.click("Data sources")
        for source in ("pi", "opencode"):
            win.choose_id(f"source-{source}-auto")
            until("Did not restore automatic discovery",
                  lambda: source not in json.loads(file.read_bytes())["sources"]["paths"])
        seed(3)
        synced("pi")
        require(receipt["sync"][-1]["summary"]["total_inserted"] == 0,
                "Automatic discovery used previous directory")
        check("Automatic", 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "cli", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--preconfigured", action="store_true",
                        help="Preload synthetic paths instead of testing Shell dialogs")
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
                   paths="preconfigured" if args.preconfigured else "native-picker",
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
    sys.exit(main())
