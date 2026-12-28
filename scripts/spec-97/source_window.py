"""Replay source settings on a private desktop using a disposable #98 DB copy."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from time import sleep
import win32api
import win32con as wc
import win32gui as gui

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
        win.see("repaired", "Codex · 已启用", contains=["自定义目录"])
        win.click("检测路径")
        nodes = win.see("custom folder found", contains=["已发现"])
        require("masked-synthetic-folder" not in json.dumps(nodes), "Unmasked path")
        win.choose_id("source-claude-auto")
        until("Did not restore automatic discovery",
              lambda: "claude" not in json.loads(file.read_bytes())["sources"]["paths"])
        synced("codex")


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
