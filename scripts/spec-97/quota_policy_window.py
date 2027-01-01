"""Exercise quota in an isolated GPUI desktop using a synthetic legacy cache."""
import argparse
from contextlib import contextmanager
import json
import msvcrt
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import pywintypes
import win32con as wc
import win32file
import win32gui as gui
from winerror import ERROR_LOCK_VIOLATION

from source_window import opened
from shell_window import USER, assert_private, check_exe, digest, fixture, private_desktop, require, save
from time import monotonic, sleep, time
import win32api
from quota_window import seed


def verify_tree(win, step, *required, focus=None, **kwargs):
    try:
        nodes = win.see(step, *required, **kwargs)
    finally:
        # see() records the last snapshot even on timeout. Scrub it before saving.
        proof = win.receipt["steps"][-1]
        encoded = json.dumps(proof.get("uia"))
        if "example.invalid" in encoded or "synthetic-" in encoded:
            del proof["uia"]
    require("uia" in proof, "Private identity in UIA")
    ids = [n["id"] for n in nodes if n["id"]]
    require(len(ids) == len(set(ids)), "Duplicate UIA ids")
    if focus is not None:
        focused = [n["id"] or n["name"] for n in nodes if n["focused"]]
        require(focused == [focus], f"{step}: {focused} instead of {focus}")
    controls = [node for node in nodes if node["id"].startswith("quota-")
                and node["role"] in ("ControlType.Button", "ControlType.CheckBox",
                                     "ControlType.RadioButton")]
    for node in controls:
        require(node["name"] and node["focusable"], "Quota action missing name/focus")
        require(min(node["width"], node["height"]) * 96 / win.dpi >= 44, "Small quota action")
    return nodes


def toggle(win, key):
    node, _ = win.locate("quota-provider-" + key)
    win.check()
    x, y = gui.ScreenToClient(win.hwnd, (round(node["x"]), round(node["y"])))
    w, h = win.size()
    require(win.owned() and node["enabled"] and not node["offscreen"]
            and node["role"] == "ControlType.CheckBox" and 0 <= x < w and 0 <= y < h,
            "Checkbox outside the owned client")
    for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                       (wc.WM_LBUTTONUP, 0)]:
        gui.PostMessage(win.hwnd, msg, state, win32api.MAKELONG(x, y))
    sleep(.22)


def policy_snapshot(path):
    info = path.stat()
    require(info.st_ino != 0, "Policy file identity unavailable")
    return info.st_dev, info.st_ino, info.st_mtime_ns, path.read_bytes()


@contextmanager
def policy_writer(path):
    with path.open("a+b") as lock:
        handle = msvcrt.get_osfhandle(lock.fileno())
        flags = wc.LOCKFILE_EXCLUSIVE_LOCK | wc.LOCKFILE_FAIL_IMMEDIATELY
        offset = pywintypes.OVERLAPPED()
        # The policy watcher may briefly hold a shared lock before replay starts.
        deadline = monotonic() + .5
        while True:
            try:
                win32file.LockFileEx(handle, flags, 1, 0, offset)
                break
            except pywintypes.error as error:
                if error.winerror != ERROR_LOCK_VIOLATION or monotonic() >= deadline:
                    raise
                sleep(.01)
        yield


def exercise_remap(args, env, receipt, cache, lock_path=None):
    prefix = "contended " if lock_path else ""
    with opened(args, env, receipt, "light") as win:
        # Start the expiry window only once the app and UIA observer are ready.
        cache.parent.mkdir(exist_ok=True)
        now = int(time())
        oldest = now - 296
        save(cache, dict(fetched_at=oldest, providers={
            "claude": dict(fetched_at=oldest, started_ns=0, revision=0),
            "codex": dict(fetched_at=now, started_ns=0, revision=0),
        }, report=dict(outputs=[
            dict(provider="Claude", email="synthetic-first@example.invalid", metrics=[]),
            dict(provider="Codex", email="synthetic-second@example.invalid", metrics=[]),
        ], diagnostics=[])))
        win.click("Quota")
        rows = verify_tree(win, prefix + "two masked cached identities", "Cached", "Show email · Claude",
                           "Show email · Codex", absent=["Email is visible"])
        require(any(n["id"] == "quota-email-1" and n["name"] == "Show email · Codex"
                    for n in rows), "Codex was not the second cached identity")
        sleep(max(0, oldest + 301 - time()))
        if lock_path:
            with policy_writer(lock_path):
                win.click("Show email · Codex")
                waiting = verify_tree(win, "mask during writer contention", "Checking quota…",
                                      absent=["Email is visible", "Invalid settings", "Codex · Disabled",
                                              "Show email · Codex", "Hide email · Codex", "Show email · Claude"],
                                      focus="Quota details", timeout=2)
                require(not any(n["id"].startswith("quota-email-") for n in waiting),
                        "Email control still mounted while verifying access")
        else:
            win.click("Show email · Codex")
        shown = verify_tree(win, prefix + "reveal surviving identity", "Hide email · Codex",
                            "Email is visible", "Claude · Refresh to check",
                            absent=["Show email · Claude"])
        win.key(wc.VK_SPACE)
        verify_tree(win, prefix + "space masks the remapped identity", "Show email · Codex",
                    absent=["Email is visible", "Hide email · Codex"], focus="quota-email-0", timeout=3)
        require([n["id"] for n in shown if n["focused"]] == ["quota-email-0"],
                "Focus did not follow the surviving identity")
        if lock_path:
            with policy_writer(lock_path):
                win.key(wc.VK_SPACE)
                verify_tree(win, "queued keyboard disclosure", "Checking quota…",
                            absent=["Email is visible"], focus="Quota details", timeout=2)
                win.key(wc.VK_TAB)
                moved = verify_tree(win, "tab away while waiting", "Checking quota…",
                                    absent=["Email is visible"], timeout=2)
                target = [n["id"] or n["name"] for n in moved if n["focused"]]
                require(len(target) == 1 and target[0] != "Quota details", "Tab did not move focus")
            verify_tree(win, "no disclosure after moving focus", "Show email · Codex",
                        absent=["Email is visible", "Hide email · Codex"], focus=target[0], timeout=3)


def exercise(args, env, db, receipt):
    cache = db.parent / "cache" / "subscription-usage.json"
    policy = db.parent / "sync-policy.json"
    prefs = db.parent / "desktop.json"
    inputs = {"version": 1, "quota": {"extra": "keep"}, "future": {"tag": "keep"}}
    save(policy, dict(version=1, quota=dict(providers=dict(kimi=False, grok=False))))
    save(prefs, dict(locale="en", theme="light"))
    exercise_remap(args, env, receipt, cache)
    exercise_remap(args, env, receipt, cache, db.parent / "sync-policy.lock")
    initial = seed(cache)
    save(policy, inputs)
    save(prefs, dict(locale="zh", theme="dark"))
    with opened(args, env, receipt, "dark") as win:
        win.click("设置")
        win.ctrl("F")
        win.enter("Grok")
        verify_tree(win, "find provider", "额度服务商与缓存", timeout=3)
        win.click("额度服务商与缓存")
        verify_tree(win, "default provider grants", "Claude · 已启用", "Kimi · 已启用",
                    "Grok Build · 已启用", "Codex · 已启用", "缓存有效期 · 5 分钟")
        win.capture(1280, "dark", "settings")
        win.key(wc.VK_TAB)
        win.focus("keyboard reload", "quota-reload")
        win.key(wc.VK_TAB)
        win.focus("keyboard provider", "quota-provider-claude")
        win.key(wc.VK_SPACE)
        verify_tree(win, "disable via keyboard", "Claude · 已停用")
        win.key(wc.VK_RETURN)
        verify_tree(win, "enable with enter", "Claude · 已启用")
        win.choose_id("quota-reload")
        verify_tree(win, "reloaded unchanged policy", "缓存有效期 · 5 分钟",
                    absent=["正在处理…", "已保存。桌面和 TUI 共用此设置。"])
        original = policy_snapshot(policy)
        for button in ("quota-ttl-300", "quota-reset"):
            win.choose_id(button)
            sleep(.25)
            verify_tree(win, "unchanged " + button, "缓存有效期 · 5 分钟",
                        absent=["正在处理…", "已保存。桌面和 TUI 共用此设置。"])
            require(policy_snapshot(policy) == original, "Unchanged TTL touched or replaced policy")
        win.choose_id("quota-ttl-600")
        verify_tree(win, "longer ttl", "缓存有效期 · 10 分钟")
        updated = json.loads(policy.read_bytes())
        require(updated["quota"]["ttl_seconds"] == 600 and updated["quota"]["extra"] == "keep"
                and updated["future"] == inputs["future"], "Policy merge lost an unrelated field")
        win.choose_id("quota-reset")
        verify_tree(win, "reset ttl", "缓存有效期 · 5 分钟")
        require(cache.read_bytes() == initial, "Settings must leave the cache untouched")
        win.key(wc.VK_ESCAPE)
        win.focus("restore search", "edit-value")
        win.key(wc.VK_ESCAPE)
        win.key(wc.VK_ESCAPE)
        win.focus("back to workspace", "settings", "3,028")
        win.click("额度")
        legacy = verify_tree(win, "masked legacy result", "显示邮箱 · Codex", "67%",
                             contains=["更新于", "2026-12-01 18:00:00 UTC"])
        win.capture(1280, "dark", "quota")
        win.layout(720)
        verify_tree(win, "narrow mode", "显示邮箱 · Codex", "67%")
        win.capture(720, "dark", "quota")
        win.click("显示邮箱 · Codex")
        verify_tree(win, "intentional disclosure never enters UIA", "隐藏邮箱 · Codex", "当前邮箱已显示")
        win.key(wc.VK_SPACE)
        verify_tree(win, "keyboard masks", "显示邮箱 · Codex", absent=["当前邮箱已显示"])
        win.key(wc.VK_RETURN)
        verify_tree(win, "keyboard disclosure", "隐藏邮箱 · Codex")
        win.ctrl(",")
        verify_tree(win, "enter settings", "搜索设置", absent=["当前邮箱已显示", "67%"])
        win.key(wc.VK_ESCAPE)
        verify_tree(win, "return masked", "显示邮箱 · Codex", absent=["当前邮箱已显示"])
        win.click("显示邮箱 · Codex")
        verify_tree(win, "before external change", "隐藏邮箱 · Codex")
        external = json.loads(policy.read_bytes())
        external["quota"]["providers"]["codex"] = False
        external["quota"]["revisions"]["codex"] = 1
        save(policy, external)
        verify_tree(win, "external disable hides current row", "Codex · 已停用",
                    absent=["当前邮箱已显示", "67%", "隐藏邮箱 · Codex"], focus="额度明细")
        win.ctrl(",")
        verify_tree(win, "shortcut works after revoking focused control", "搜索设置")
        win.locate("quota-provider-codex")
        verify_tree(win, "share disabled state", "Codex · 已停用")
        win.capture(720, "dark", "settings")
        for key, label in [("grok", "Grok Build"), ("kimi", "Kimi"), ("claude", "Claude")]:
            toggle(win, key)
            verify_tree(win, "disable " + key, label + " · 已停用")
        win.key(wc.VK_ESCAPE)
        verify_tree(win, "all disabled", "全部停用", "Codex · 已停用", absent=["67%"])
        before = cache.read_bytes()
        win.ctrl("R")
        sleep(.35)
        verify_tree(win, "force respects disabled", "全部停用", absent=["67%"])
        require(cache.read_bytes() == before, "All-off refresh rewrote cache")
        require("@" not in policy.read_text(), "Identity in policy")
        reopened = json.loads(policy.read_bytes())
        for key in ("claude", "kimi", "grok", "codex"):
            reopened["quota"]["providers"][key] = True
            reopened["quota"]["revisions"][key] += 1
        save(policy, reopened)
        verify_tree(win, "new grants await refresh", "请刷新以查询", "Codex · 请刷新以查询",
                    absent=["本次查询", "缓存与本次查询", "未找到凭据。", "67%"])
        win.capture(720, "dark", "reopened")
        require("Kimi · 请刷新以查询" in {node["name"] for node in legacy},
                "Legacy snapshot without a Kimi entry cannot establish sign-in status")
        require(cache.read_bytes() == before, "Reopening providers rewrote cache")
        policy.write_text("{")
        verify_tree(win, "damaged policy blocks quota", "设置错误", absent=["67%"])
        win.ctrl(",")
        win.locate("quota-reload")
        verify_tree(win, "damaged policy is read-only", contains=["请还原有效"], absent=["67%"])
        require(policy.read_text() == "{", "Rewrote damaged policy")
    save(policy, inputs)
    save(prefs, dict(locale="en", theme="light"))
    seed(cache)
    with opened(args, env, receipt, "light") as win:
        win.click("Quota")
        verify_tree(win, "light masked", "Show email · Codex", "67%", "Kimi · Refresh to check",
                    contains=["Updated"], absent=["Kimi · Not signed in"])
        win.capture(1280, "light", "quota")
        win.layout(720)
        verify_tree(win, "light narrow", "Show email · Codex", "Remaining / used",
                    "67%", "(33.00% used)", "41% (41 / 100 credits)", "(59.00% used)",
                    "0 credits", "(100.00% used)")
        win.capture(720, "light", "quota")
        win.ctrl(",")
        win.locate("quota-reset")
        verify_tree(win, "light settings", "Kimi · Enabled", "10 min", "Restore default")
        win.capture(720, "light", "settings")
        win.layout(1280)
        win.locate("quota-reset")
        verify_tree(win, "light wide settings", "Kimi · Enabled", "10 min", "Restore default")
        win.capture(1280, "light", "settings")
        original = policy_snapshot(policy)
        with policy_writer(db.parent / "sync-policy.lock"):
            win.choose_id("quota-ttl-600")
            verify_tree(win, "busy save", "Not saved. Shared settings are busy. Reload when ready.",
                        "Reload", focus="quota-reload", timeout=4)
            win.key(wc.VK_RETURN)
            verify_tree(win, "busy reload", "Shared settings are busy. Reload when ready.",
                        "Reload", focus="quota-reload", timeout=4)
        win.key(wc.VK_SPACE)
        verify_tree(win, "reload after contention", "Cache lifetime · 5 min", focus="quota-reload")
        require(policy_snapshot(policy) == original, "A blocked save ran after lock release")
        external = json.loads(policy.read_bytes())
        external["quota"]["ttl_seconds"] = 3600
        save(policy, external)
        win.choose_id("quota-ttl-600")
        verify_tree(win, "concurrent edit", "Not saved. Settings changed in another client. Reload and retry.",
                    "Reload", focus="quota-reload")
        require(json.loads(policy.read_bytes()) == external, "Lost concurrent edit")
        win.key(wc.VK_RETURN)
        verify_tree(win, "reread", "Cache lifetime · 1 h", focus="quota-reload")
        win.choose_id("quota-reset")
        verify_tree(win, "reload then reset", "Cache lifetime · 5 min")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("exe", "db", "out"):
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
                   launches=[], steps=[], images=[], exe_sha256=digest(args.exe))
    try:
        with TemporaryDirectory() as work:
            env, db = fixture(args.db, Path(work))
            receipt["input_sha256"] = digest(db)
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                exercise(args, env, db, receipt)
            finally:
                gui.DestroyWindow(anchor)
        images = receipt["images"]
        require(len({image["file"] for image in images}) == len(images)
                and all(image["sha256"] == digest(args.out / image["file"]) for image in images),
                "Missing, overwritten or duplicate settings capture")
        receipt["passed"] = True
    except Exception as error:
        receipt["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
