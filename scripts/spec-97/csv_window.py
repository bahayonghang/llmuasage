"""#106 owned Save As. Default private mode verifies only structure and file contents."""
import argparse
import ctypes
from contextlib import nullcontext
from datetime import UTC, datetime
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import win32con as wc
import win32gui as gui
import win32process

from shell_window import (USER, assert_private, check_exe, digest, fixture, launch,
                          private_desktop, require, save, until)
from first_window import change_one_token, foreground_launcher
from settings_window import SettingsWindow
from shell_foreground import check_launcher
from shell_material import require_input_desktop


class LastInputInfo(ctypes.Structure):
    _fields_ = [("size", ctypes.c_uint32), ("tick", ctypes.c_uint32)]


def input_tick():
    require_input_desktop()
    sample = LastInputInfo(ctypes.sizeof(LastInputInfo), 0)
    require(USER.GetLastInputInfo(ctypes.byref(sample)), "No input status")
    return sample.tick


def check_session(args):
    if args.exclusive_interactive:
        require(input_tick() == args.tick, "Input changed. Aborting the interactive run.")


class CsvWindow(SettingsWindow):
    """Do not try to regain focus, inspect an unrelated window or send global input."""
    def check(self):
        check_session(self.args)
        require(self.active() if self.interactive else self.owned(), "Wrong test window")
        require(gui.GetWindowText(self.hwnd) == "llmusage", "Unexpected title")

    def snapshot(self):
        self.check()
        return super().snapshot()

    def post_click(self, name, nodes):
        self.check()
        super().post_click(name, nodes)
        check_session(self.args)


def reference(chinese, model=False):
    """The two checked-in full files plus literal localized headers, all sealed by Web."""
    reports = Path(__file__).resolve().parents[2] / "docs/reports"
    names = ("model.csv", "global-model.csv")
    key = ("zh/" if chinese else "") + ("model.csv" if model else "full.csv")
    oracle = json.loads((reports / "spec-77/native/export/web.json").read_bytes())
    data = (reports / "spec-69/76-native-review/data" / names[model]).read_bytes()
    if chinese:
        csv = data.decode("utf-8")
        for en, zh in [
            ("Summary", "汇总"), ("Metric,Value", "指标,值"), ("Sessions", "会话数"),
            ("Requests", "请求数"), ("Token usage", "Token 用量"), ("Estimated cost", "估算成本"),
            ("Active days", "活跃天数"), ("Cache-read share", "缓存读取占比"),
            ("Daily token usage", "每日 Token 用量"), ("Date", "日期"), ("Projects", "项目"),
            ("Project", "项目"), ("Models", "模型"), ("Model", "模型"), ("Sources", "来源"),
            ("Source", "来源"), ("Highest-usage sessions", "高用量会话"),
            ("Session", "会话"), ("Active minutes", "活跃分钟"),
        ]:
            csv = csv.replace(en, zh)
        data = csv.encode("utf-8")
    require(sha256(data).hexdigest() == oracle["downloads"][key]["sha256"],
            "Reference mismatch: " + key)
    return data


def operate_picker(win, name, *, cancel=False, stale=False, lock=False):
    """Interact with the real common dialog, never the shell tree or another process."""
    documents = Path(win.env["USERPROFILE"]) / "Documents"
    require(documents.is_dir() and documents.resolve() == documents
            and set(documents.iterdir()) == win.generated, "Unexpected directory contents")
    target = documents / name
    copy = win.out / name
    require(Path(name).name == name and target.suffix == ".csv" and ":" not in name
            and not target.exists() and not copy.exists(), "Output must be a fresh test file")
    if lock:
        with target.open("xb") as stream:
            stream.write(b"test content")
    before = datetime.now(UTC).strftime("%Y%m%d")
    win.click("另存为…" if win.chinese else "Save As…")

    def owned(hwnd):
        return win.owned() and win32process.GetWindowThreadProcessId(hwnd)[1] == win.app.pid

    def picker():
        check_session(win.args)
        if win.interactive:
            hwnd = gui.GetForegroundWindow()
        else:
            USER.GetLastActivePopup.restype = ctypes.c_void_p
            hwnd = USER.GetLastActivePopup(ctypes.c_void_p(win.hwnd))
        if not hwnd or hwnd == win.hwnd:
            return None
        require(owned(hwnd) and gui.GetWindow(hwnd, wc.GW_OWNER) == win.hwnd
                and gui.GetClassName(hwnd) == "#32770", "Expected owned foreground Save As")
        return hwnd

    dialog = until("Missing owned Save As", picker)

    def read(hwnd, message):
        require(dialog == picker() and owned(hwnd), "Save As lost focus")
        buffer = ctypes.create_unicode_buffer(32768)
        gui.SendMessageTimeout(hwnd, message, len(buffer), ctypes.addressof(buffer),
                               wc.SMTO_ABORTIFHUNG, 2000)
        return buffer.value

    # Query only the dialog address and filename, never the Shell view.
    # WM_GETTEXT is marshalled by USER32 across process boundaries.
    controls = []
    addresses = []

    def find_edit(hwnd, _):
        if owned(hwnd) and gui.GetClassName(hwnd) == "Edit" and gui.GetDlgCtrlID(hwnd) == 1001:
            controls.append(hwnd)
        if owned(hwnd) and gui.GetClassName(hwnd) == "ToolbarWindow32":
            addresses.append(hwnd)
        return True

    diagnostic = {}
    win.receipt.setdefault("addresses", []).append(diagnostic)

    def ready():
        require(dialog == picker(), "Inactive Save As during enumeration")
        controls.clear()
        addresses.clear()
        gui.EnumChildWindows(dialog, find_edit, None)
        matched = any(read(h, wc.WM_GETTEXT).casefold().endswith(str(documents).casefold())
                      for h in addresses)
        diagnostic.update(edits=len(controls), toolbars=len(addresses), matched=matched)
        return controls and matched

    until("Save As did not confirm an isolated directory", ready, timeout=6)
    edit, = controls
    after = datetime.now(UTC).strftime("%Y%m%d")
    require(read(edit, wc.WM_GETTEXT) in {f"llmusage-analytics-{d}.csv" for d in (before, after)},
            "Wrong UTC filename")
    text = ctypes.create_unicode_buffer(name)
    require(dialog == picker() and owned(edit), "Save As lost focus")
    gui.SendMessageTimeout(edit, wc.WM_SETTEXT, 0, ctypes.addressof(text), wc.SMTO_ABORTIFHUNG, 2000)
    require(read(edit, wc.WM_GETTEXT) == name, "Target mismatch")

    def action():
        button = gui.GetDlgItem(dialog, wc.IDCANCEL if cancel else wc.IDOK)
        require(dialog == picker() and owned(button), "Unexpected dialog action")
        if gui.IsWindowEnabled(button) and gui.IsWindowVisible(button):
            return button
        return None

    button = until("Missing owned action", action, timeout=3)
    require(ready() and controls == [edit] and read(edit, wc.WM_GETTEXT) == name,
            "Target changed while dialog opened")
    if stale:
        change_one_token(Path(win.env["LLMUSAGE_HOME"]) / "llmusage.db", 1)
    with target.open("rb") if lock else nullcontext():
        require(dialog == picker() and owned(button), "Inactive Save As")
        gui.PostMessage(button, wc.BM_CLICK, 0, 0)
        if lock:
            def confirmation():
                hwnd = USER.GetLastActivePopup(ctypes.c_void_p(win.hwnd))
                if hwnd and hwnd != dialog and owned(hwnd) and gui.GetWindow(hwnd, wc.GW_OWNER) == dialog:
                    return hwnd
                return None
            confirm = until("Missing overwrite prompt", confirmation)
            require(gui.GetClassName(confirm) == "#32770" and gui.GetWindowText(confirm) in
                    ("Confirm Save As", "确认另存为"), "Unexpected overwrite prompt")
            gui.PostMessage(confirm, wc.WM_USER + 102, wc.IDYES, 0)  # TDM_CLICK_BUTTON

        def closed():
            check_session(win.args)
            if win.interactive:
                require(gui.GetForegroundWindow() in (win.hwnd, dialog, 0), "Foreign foreground window")
            return not gui.IsWindow(dialog) and (win.active() if win.interactive else win.owned())
        until("Save As did not close", closed)
        win.check()
        if lock or stale:
            win.see(name, "Retry export")
            if lock:
                require(target.read_bytes() == b"test content", "Failed save lost previous bytes")
                win.generated.add(target)
            else:
                require(not target.exists(), "Wrote obsolete data")
            win.receipt.setdefault("rejected", []).append(name)
            return target
    message = (("已取消导出" if cancel else "CSV 已保存") if win.chinese
               else ("Export cancelled" if cancel else "CSV saved"))
    win.see(name, message)
    require(target.exists() != cancel, "Unexpected file outcome")
    if not cancel:
        require(target.resolve() == target and target.is_file(), "Unexpected destination")
        win.generated.add(target)
        with copy.open("xb") as stream:
            stream.write(target.read_bytes())
        require(digest(copy) == digest(target), "Evidence mismatch")
    require(set(documents.iterdir()) == win.generated, "Unexpected file after Save As")
    win.receipt.setdefault("dialogs", []).append(dict(owner=True, foreground=win.interactive, isolated=True,
        cancelled=cancel, file=name, sha256=None if cancel else digest(copy)))
    return copy


def interactive(args, env, receipt, chinese, model):
    filters = {"timezone": "UTC"}
    if model:
        filters["model"] = "gpt-5"
    doc = dict(locale="zh" if chinese else "en", range_preset="all",
               filter=filters, auto_refresh_ms=0)
    (Path(env["LLMUSAGE_HOME"]) / "desktop.json").write_text(json.dumps(doc), encoding="utf-8")
    if args.exclusive_interactive:
        check_session(args)
        check_launcher(args.launchers)
    require(digest(args.exe) == receipt["exe_sha256"], "Changed binary")
    with launch(args.exe, env) as pid:
        win = CsvWindow(pid, env, args.out, receipt)
        win.args = args
        win.generated = set()
        win.chinese = chinese
        win.interactive = args.exclusive_interactive
        if win.interactive:
            def active():
                check_session(args)
                require(gui.GetForegroundWindow() in [*args.launchers, win.hwnd, 0],
                        "Unexpected foreground on launch")
                return win.active()
            until("Test window never acquired foreground", active, timeout=4)
            win.check()
        with win.observer():
            win.layout(1280)
            win.see("ready", "139" if model else "3,028")
            export = "导出 CSV" if chinese else "Export CSV"
            expected = reference(chinese, model)
            for i, destination in enumerate([None, "用量记录" if chinese else "Usage records",
                                             "会话" if chinese else "Sessions"]):
                if destination:
                    win.click(destination)
                    win.see("destination", export)
                if i == 1 and not model:
                    win.click("下一页" if chinese else "Next page")
                    win.see("second page", contains=["21–40 / 96"])
                name = f"{'zh' if chinese else 'en'}-{'model' if model else 'all'}-{i}"
                for cancel in (True, False):
                    win.click(export)
                    win.see("review " + name, "另存为…" if chinese else "Save As…",
                            contains=["1/6" if model else "3/96"])
                    target = operate_picker(win, name + (".cancel.csv" if cancel else ".csv"),
                                            cancel=cancel)
                    if not cancel:
                        require(target.read_bytes() == expected, "CSV mismatch: " + name)
            if not (win.interactive or model or chinese):
                for failure in ("lock", "stale"):
                    win.click(export)
                    win.see("before " + failure, "Save As…")
                    operate_picker(win, failure + ".csv", lock=failure == "lock", stale=failure == "stale")
                    if failure == "stale":
                        change_one_token(Path(env["LLMUSAGE_HOME"]) / "llmusage.db", -1)
                    win.click("Retry export")
                    win.see("retry " + failure, "Save As…")
                    retry = operate_picker(win, failure + "-retry.csv")
                    require(retry.read_bytes() == expected, "Retry file mismatch")
            win.check()
            win.close()
    if args.exclusive_interactive:
        def returned():
            check_session(args)
            hwnd = gui.GetForegroundWindow()
            if not hwnd:
                return False
            check_launcher(args.launchers)
            return True

        until("Launcher did not resume", returned, timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--exclusive-interactive", action="store_true")
    parser.add_argument("--cua-socket", help="Focus the test launcher only")
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    parser.add_argument("--probe", action="store_true", help="Run the private English full-report case")
    args = parser.parse_args()
    if not args.exclusive_interactive:
        require(not args.cua_socket, "A private run does not use a foreground launcher")
        if not args.desktop:
            raise SystemExit(private_desktop())
        assert_private(args.desktop)
    else:
        require(not args.desktop and not args.probe, "Foreground mode excludes private desktops")
        require_input_desktop()
    check_exe(args.exe)
    require(not args.out.is_relative_to(Path(__file__).resolve().parents[2]),
            "Use a new external evidence directory")
    require(USER.SetThreadDpiAwarenessContext(-4), "No per-monitor DPI support")
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(passed=False, lane="foreground" if args.exclusive_interactive else "private", launches=[], steps=[],
                   exe_sha256=digest(args.exe), input_sha256=digest(args.db))
    anchor = None if args.exclusive_interactive else gui.CreateWindow(
        "STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
    try:
        guard = foreground_launcher(args.cua_socket) if args.exclusive_interactive else nullcontext()
        with guard as launchers:
            if args.exclusive_interactive:
                check_launcher(launchers)
                args.tick = input_tick()
                receipt["input_tick"] = args.tick
                args.launchers = launchers
            for chinese in (False, True):
                for model in (False, True):
                    if args.probe and (model or chinese):
                        continue
                    with TemporaryDirectory(dir=args.out) as work:
                        env, _ = fixture(args.db, Path(work))
                        interactive(args, env, receipt, chinese, model)
            if args.exclusive_interactive:
                check_session(args)
                receipt["input_tick_after"] = input_tick()
                require(receipt["input_tick_after"] == args.tick, "User input during exit")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = type(error).__name__ + ": " + (str(error) if isinstance(error, (TimeoutError, RuntimeError)) else "Aborted")
        raise
    finally:
        if anchor:
            gui.DestroyWindow(anchor)
        save(args.out / "receipt.json", receipt)


if __name__ == "__main__":
    main()
