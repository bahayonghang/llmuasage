"""Release replay. All interaction targets a fresh, job-contained synthetic HWND.

Run from the ticket checkout. The default is a non-input desktop for semantic
calibration only. --foreground checks for an idle desktop
unless the operator explicitly reserved it. Never accept input during sampling.
"""

import argparse
import ctypes
import json
import sys
from contextlib import nullcontext
from pathlib import Path
from time import perf_counter_ns, sleep


class IdleGate:
    def __init__(self, ticks, last_input, unlocked, *, reserved=False):
        elapsed = (ticks - last_input) & 0xFFFFFFFF
        minimum = 0 if reserved else 60_000
        if not unlocked or not minimum <= elapsed < 0x80000000:
            raise RuntimeError("no idle, unlocked input desktop")
        self.last = last_input

    def check(self, last_input, unlocked, visible):
        if self.last != last_input or not unlocked or not visible:
            raise RuntimeError("input resumed or foreground unavailable")


class Marker:
    """Timestamp first observed positive pixels. Never count unrelated changes."""

    def __init__(self, before, reference, feedback_box, content_box):
        self.size = reference.size
        self.feedback = self.content = None
        self.boxes = (feedback_box, content_box)
        self.targets = self.read(reference)
        if before is not None and any(
            prev == target for prev, target in zip(self.read(before), self.targets)
        ):
            raise ValueError("marker already present")
        if any(reference.crop(box).getcolors(maxcolors=1) is not None for box in self.boxes):
            raise ValueError("blank marker")

    def read(self, frame):
        if frame.size != self.size:
            raise ValueError("geometry changed")
        for l, t, r, b in self.boxes:
            if not (0 <= l < r <= frame.width and 0 <= t < b <= frame.height):
                raise ValueError("offscreen marker")
        return [frame.crop(box).tobytes() for box in self.boxes]

    def observe(self, elapsed, frame):
        feedback, correct = [got == target for got, target in zip(self.read(frame), self.targets)]
        if feedback and self.feedback is None:
            self.feedback = elapsed
        if feedback and correct and self.content is None:
            self.content = elapsed
        return self.content is not None


def shell_prompt(gui):
    """Opaque shell dialogs may bypass the application's HWND z-order."""
    handle = 0
    seen = set()
    while handle := gui.FindWindowEx(0, handle, "Shell_SystemDialog", None):
        if handle in seen or gui.IsWindowVisible(handle):
            return True
        seen.add(handle)
    return False


def desktop_idle():
    import win32api
    import win32gui

    user = ctypes.WinDLL("user32", use_last_error=True)
    user.OpenInputDesktop.restype = user.GetThreadDesktop.restype = ctypes.c_void_p
    name = ctypes.create_unicode_buffer(128)
    size = ctypes.c_ulong()
    desktop = user.OpenInputDesktop(0, False, 1)  # DESKTOP_READOBJECTS

    def is_default(handle):
        return bool(
            user.GetUserObjectInformationW(
                ctypes.c_void_p(handle), 2, name, ctypes.sizeof(name), ctypes.byref(size)
            )
            and name.value.casefold() == "default"
        )

    try:
        unlocked = bool(
            desktop
            and is_default(desktop)
            and is_default(user.GetThreadDesktop(win32api.GetCurrentThreadId()))
            and win32gui.GetForegroundWindow()
            and not shell_prompt(win32gui)
        )
    finally:
        if desktop:
            user.CloseDesktop(ctypes.c_void_p(desktop))
    return win32api.GetTickCount() & 0xFFFFFFFF, win32api.GetLastInputInfo() & 0xFFFFFFFF, unlocked


def idle_probe(seconds):
    peak = 0
    unlocked = 0
    for _ in range(seconds):
        now, last, available = desktop_idle()
        if available:
            unlocked += 1
            peak = max(peak, (now - last) & 0xFFFFFFFF)
        sleep(1)
    print(
        json.dumps(
            {"seconds": seconds, "unlocked": unlocked, "maximum_idle_ms": peak, "eligible": peak >= 60000}
        )
    )


def safe_launch(gate):
    if gate:
        _, last, unlocked = desktop_idle()
        gate.check(last, unlocked, True)


def visible(win, gate):
    _, last, unlocked = desktop_idle()
    gate.check(last, unlocked, win.unobscured() and all(win.input_state()))


def screen(win, gate):
    """Read just the visible client, bracketed by ownership/occlusion checks."""
    import win32con as wc
    import win32gui as gui
    from first_window import GET_BITS
    from PIL import Image

    visible(win, gate)
    origin = gui.ClientToScreen(win.hwnd, (0, 0))
    size = win.size()

    # DirectComposition may return a black client DC. Copy only this unobscured
    # client's pixels from the composed output. Exclude rounded corners.
    dc = gui.GetDC(0)
    target = gui.CreateCompatibleDC(dc)
    bitmap = gui.CreateCompatibleBitmap(dc, *size)
    old = gui.SelectObject(target, bitmap)
    try:
        x, y = origin
        w, h = size
        corner = round(10 * win.dpi / 96)
        gui.PatBlt(target, 0, 0, w, h, wc.BLACKNESS)
        for left, top, width, height in [
            (corner, 0, w - 2 * corner, corner),
            (0, corner, w, h - 2 * corner),
            (corner, h - corner, w - 2 * corner, corner),
        ]:
            gui.BitBlt(target, left, top, width, height, dc, x + left, y + top, wc.SRCCOPY)
        pixels = ctypes.create_string_buffer(size[0] * size[1] * 4)
        if GET_BITS(int(bitmap), len(pixels), pixels) != len(pixels):
            raise RuntimeError("partial client capture")
        at = perf_counter_ns()
        visible(win, gate)
        if origin != gui.ClientToScreen(win.hwnd, (0, 0)) or size != win.size():
            raise RuntimeError("window moved during capture")
        return Image.frombytes("RGB", size, pixels, "raw", "BGRX"), at
    finally:
        gui.SelectObject(target, old)
        gui.DeleteObject(bitmap)
        gui.DeleteDC(target)
        gui.ReleaseDC(0, dc)


def unique_control(nodes, name):
    eligible = [
        node
        for node in nodes
        if node["name"] == name
        and node["enabled"]
        and not node["offscreen"]
        and node["role"].split(".")[-1] in ("Button", "ListItem", "TabItem")
    ]
    if len(eligible) != 1:
        raise ValueError(f"expected one {name} control, found {len(eligible)}")
    return eligible[0]


class Replay:
    def __init__(self, args, win, gate, receipt):
        self.args = args
        self.win = win
        self.gate = gate
        self.receipt = receipt
        self.nodes = []

    def step(
        self,
        name,
        *expected,
        contains=(),
        click=None,
        keys=(),
        text="",
        start=None,
        correct=lambda nodes: True,
        reload_stale=False,
        timeout=22,
    ):
        import win32con as wc
        import win32gui as gui
        from first_window import until
        from PIL import Image

        args, win = self.args, self.win
        stage = {"id": name}
        self.receipt["actions"].append(stage)
        has_input = bool(click or keys or text)
        # Times are diagnostics only. UIA may run between dependent actions.
        # Only a separate frame trace can certify first presentation and layout.
        marker = None
        if self.gate:
            visible(win, self.gate)
            if args.reference and (args.reference / (name + ".json")).is_file():
                boxes = json.loads((args.reference / (name + ".json")).read_text("utf8"))
                with Image.open(args.reference / (name + ".png")) as target:
                    marker = Marker(
                        screen(win, self.gate)[0] if has_input else None,
                        target.convert("RGB"),
                        boxes["feedback"],
                        boxes["content"],
                    )
        if click:
            for key in [click] if isinstance(click, str) else click:
                unique_control(self.nodes, key)
                if self.gate:
                    visible(win, self.gate)
                start = perf_counter_ns()
                win.post_click(key, self.nodes)
        elif keys or text:
            start = perf_counter_ns()
            for key in keys:
                win.press(key)
            for letter in text:
                if not win.owned():
                    raise RuntimeError("target lost during input")
                gui.PostMessage(win.hwnd, wc.WM_CHAR, ord(letter), 1)
        if start is not None:
            stage["start_qpc_ns"] = start
        if marker:
            if not start:
                raise RuntimeError("no correlated start")
            seen = []
            while perf_counter_ns() - start < 15_000_000_000:
                image, when = screen(win, self.gate)
                seen.append(when)
                if marker.observe((when - start) / 1e6, image):
                    break
            if marker.content is None:
                raise RuntimeError("positive content marker not observed")
            stage.update(
                feedback_upper_ms=marker.feedback if has_input else None,
                content_upper_ms=marker.content,
                observed_qpc_ns=seen,
            )

        def matches():
            if self.gate:
                visible(win, self.gate)
            self.nodes = win.snapshot()
            if self.gate:
                visible(win, self.gate)
            names = {n["name"] for n in self.nodes if not n["offscreen"]}
            if reload_stale and "重新加载第一页" in names and "取消" in names:
                attempts = stage.setdefault("stale_reloads_qpc_ns", [])
                if len(attempts) < 4:
                    if self.gate:
                        visible(win, self.gate)
                    attempts.append(perf_counter_ns())
                    win.post_click("重新加载第一页", self.nodes)
                    return False
            return (
                set(expected) <= names
                and all(any(x in n for n in names) for x in contains)
                and correct(self.nodes)
            )

        try:
            until(name, matches, timeout=timeout)
        finally:
            stage["uia_observed_qpc_ns"] = perf_counter_ns()
            stage["nodes"] = len(self.nodes)
            # Scope is synthetic. Exclude runtime paths and never enumerate the desktop.
            keep = [n for n in self.nodes if not any(c in n["name"] for c in ("\\\\", ":/"))]
            (args.out / (name + ".uia.json")).write_text(
                json.dumps(keep, ensure_ascii=False, indent=1), encoding="utf8"
            )
        if self.gate:
            from fixtures import digest
            from frame_probe.composition import check_frame

            frame, _ = screen(win, self.gate)
            check_frame(frame, self.receipt["exe_sha256"])
            target = args.out / (name + ".png")
            frame.save(target)
            self.receipt.setdefault("composed_sha256", {})[name] = digest(target)
        stage["observed"] = True
        return self.nodes

    def reveal(self, name):
        for _ in range(16):
            node = next((n for n in self.nodes if n["name"] == name), None)
            if node and not node["offscreen"]:
                import win32gui as gui

                _, y = gui.ScreenToClient(self.win.hwnd, (round(node["x"]), round(node["y"])))
                if 0.36 * self.win.size()[1] < y < 0.94 * self.win.size()[1]:
                    return
            if self.gate:
                visible(self.win, self.gate)
            self.win.scroll(-3)
            self.nodes = self.win.snapshot()
        raise RuntimeError("unreachable control: " + name)


def count_idle(trace, pid, thread, start_ns, end_ns):
    """Count every successful submission overlapping the interval, even repeats."""
    if (
        not trace["trace_intact"]
        or trace["pid"] != pid
        or trace["chain_count"] != 1
        or trace["target_ended"]
        or end_ns - start_ns < 60_000_000_000
    ):
        raise ValueError("incomplete idle trace")
    hz = trace["qpc_hz"]
    start, end = start_ns * hz, end_ns * hz
    if not (trace["start_qpc"] * 10**9 < start < end < trace["end_qpc"] * 10**9):
        raise ValueError("recorder did not bracket interval")
    before = after = False
    count = 0
    for frame in trace["frames"]:
        if (
            frame["tid"] != thread
            or frame["chain"] != 1
            or frame["flags"]
            or frame["sync_interval"]
            or frame["hresult"]
        ):
            raise ValueError("unattributed or failed presentation")
        if frame["end_qpc"] * 10**9 < start:
            before = True
        elif frame["start_qpc"] * 10**9 > end:
            after = True
        else:
            count += 1
    if not before or not after:
        raise ValueError("missing positive controls")
    return count


def idle_run(win, gate, recorder, out, receipt):
    from subprocess import CREATE_NO_WINDOW, PIPE, Popen
    from time import monotonic

    import win32con as wc
    import win32gui as gui
    from first_window import require

    def guard():
        if gate:
            visible(win, gate)
        else:
            require(win.owned(), "window lost")

    def control():
        guard()
        gui.PostMessage(win.hwnd, wc.WM_KEYDOWN, wc.VK_TAB, 1)
        gui.PostMessage(win.hwnd, wc.WM_KEYUP, wc.VK_TAB, 0xC0000001)
        sleep(0.4)

    def tree():
        return [win.app] + win.app.children(recursive=True)

    def memory():
        return {str(p.pid): p.memory_info().private for p in tree()}

    trace_path = out / "dxgi.json"
    idle = receipt["idle"] = {"lane": receipt["lane"], "stable": [], "peak_bytes": 0}
    with Popen(
        [recorder, "--pid", str(win.app.pid), "--out", str(trace_path)],
        stdin=PIPE,
        stdout=PIPE,
        creationflags=CREATE_NO_WINDOW,
    ) as process:
        try:
            require(process.stdout.readline().strip() == b"READY", "recorder startup failed")
            control()
            anchor = monotonic()
            for second in range(5, 11):
                sleep(max(0, anchor + second - monotonic()))
                guard()
                values = memory()
                idle["peak_bytes"] = max(idle["peak_bytes"], sum(values.values()))
                delay = monotonic() - anchor
                require(second <= delay < second + 0.1, "missed stable sample")
                idle["stable"].append({"second": second, "offset": delay, "private": values})
            from frame_probe.composition import ANCHOR, check_idle, sample
            from PIL import Image

            probes = []
            cpu = win.app.cpu_times()
            begin = perf_counter_ns()
            while perf_counter_ns() - begin < 60_000_000_000:
                guard()
                if gate and (not probes or perf_counter_ns() - probes[-1][0] >= 10**9):
                    probes.append(sample(win))
                idle["peak_bytes"] = max(idle["peak_bytes"], sum(memory().values()))
                sleep(0.05)
            guard()
            end = begin + 60_000_000_000
            final = win.app.cpu_times()
            if gate:
                probes.append(sample(win))
            idle.update(
                start_qpc_ns=begin,
                end_qpc_ns=end,
                thread=win.thread,
                idle_s=(end - begin) / 1e9,
                cpu_ms=1000 * (final.user + final.system - cpu.user - cpu.system),
            )
            if gate:
                idle["composition"] = probes
                with Image.open(out / "cold.overview.png") as image:
                    check_idle(idle, image.getpixel(ANCHOR))
            control()
        finally:
            process.communicate(b"stop\n")
    require(process.returncode == 0, "recorder failed")
    raw = json.loads(trace_path.read_bytes())
    count = count_idle(raw, win.app.pid, win.thread, begin, end)
    idle.update(extra_presents=count, recorder_control=True, present_source="etw_dxgi")


def ranking_visible(nodes, size):
    """The GPUI provider can return offscreen=False beyond the clipped pane."""
    width, height = size
    panes = [n for n in nodes if n["role"] == "ControlType.Pane" and n["name"] == "llmusage"]
    if len(panes) != 1:
        return False
    left, top = panes[0]["x"] - width / 2, panes[0]["y"] - height / 2

    def find(test):
        return [n for n in nodes if not n["offscreen"] and test(n["name"])
                and 0.05 * width < n["x"] - left < 0.95 * width
                and 0.36 * height < n["y"] - top < 0.92 * height]

    button = find(lambda name: name == "活跃分钟")
    first = find(lambda name: name.startswith("打开会话 1 · "))
    return (len(button) == len(first) == 1 and button[0]["y"] < first[0]["y"]
            and button[0]["y"] - top < 0.80 * height)


def sessions_settled(nodes):
    labels = [n["name"] for n in nodes]
    return ("每日活动" in labels and "每周活动" in labels
            and not any(s.startswith("正在读取") for s in labels)
            and sum(s.startswith("打开会话 ") for s in labels) == 10)


def history_ready(labels, before):
    from frame_probe.sync_readback import SINCE, overview

    try:
        result = overview(labels, f"{SINCE} → {before['until']}", "再次同步")
    except ValueError:
        return False
    return result == {k: before[k] for k in ("tokens", "events")}


def exercise_pages(replay, expected):
    import win32con as wc
    from calibrate_frames import members_ready, sessions_ready
    from first_window import require

    step = replay.step
    facts = expected["facts"]
    total = f"{expected['all']['tokens']:,}"
    needle = facts["needle"]
    step("filter.form", "模型 · 不限", "清除筛选", click="筛选")
    choices_all = step("filter.open", "使用此值", "返回", contains=[needle], click="模型 · 不限")
    model_names = [n["name"] for n in choices_all]
    model_names = model_names[model_names.index("返回") + 1 :]
    require(len(model_names) == facts["models"], "wrong initial model count")
    nodes = step("filter.type", "清空", contains=[needle], text=needle)
    choices = [
        n["name"]
        for n in nodes
        if not n["offscreen"] and needle in n["name"] and n["role"] == "ControlType.Button"
    ]
    require(len(choices) == 1, "missing unique model")
    step(
        "filter.clear",
        "返回",
        contains=[needle],
        keys=[wc.VK_BACK] * len(needle),
        correct=lambda nodes: [n["name"] for n in nodes[-len(model_names) :]] == model_names,
    )
    step("filter.close", "取消", keys=[wc.VK_ESCAPE])
    step("filter.cancel", total, keys=[wc.VK_ESCAPE])
    step("records.open", "下一页", contains=["第 1 /", "展开记录 1 ·"], click="用量记录")
    step("records.next", "上一页", contains=["第 2 /", "展开记录 21 ·"], click="下一页")
    step("records.prev", "下一页", contains=["第 1 /", "展开记录 1 ·"], click="上一页")
    step("sessions.open", "活动与排行", click="会话", correct=sessions_settled)
    size = replay.win.size()
    for _ in range(10):
        if ranking_visible(replay.nodes, size):
            break
        if replay.gate:
            visible(replay.win, replay.gate)
        replay.win.scroll(-3)
        replay.nodes = replay.win.snapshot()
    require(ranking_visible(replay.nodes, size), "rank outside client before sort")
    step("sessions.ready", "活跃分钟", start=perf_counter_ns(),
         correct=lambda nodes: sessions_settled(nodes) and ranking_visible(nodes, size))

    def duration_ready(nodes):
        return sessions_ready([n["name"] for n in nodes], expected["duration_labels"])

    ranked = step("sessions.duration", "活跃分钟", correct=duration_ready, click="活跃分钟")
    require(ranking_visible(ranked, size), "rank outside client after sort")
    # Equal summaries can hide distinct sessions. Check each row by event key
    # outside the timed sort, reopening the ranking before the next drilldown.
    for rank, (label, keys) in enumerate(
        zip(expected["duration_labels"], expected["duration_members"], strict=True), 1
    ):
        replay.reveal(label)
        step(
            f"sessions.member.{rank}",
            "返回会话排行",
            click=label,
            correct=lambda nodes, keys=keys: members_ready([n["name"] for n in nodes], keys),
        )
        step(f"sessions.ranking.{rank}", correct=duration_ready, click="返回会话排行")
    step("status.open", "费用明细", click="运行状态")

    def costs_ready(nodes):
        values = [n["name"] for n in nodes]
        for source, model, tokens, count, priced, cost in facts["costs"]:
            label = f"{source} · {model}"
            if label not in values:
                return False
            index = values.index(label)
            if (
                len(values) <= index + 2
                or values[index + 1] != f"{tokens:,} Token · {count} 条记录"
                or f"已计价 {priced}/{count}" not in values[index + 2]
            ):
                return False
        return True

    step("status.costs", "已知费用 · USD", click="费用明细", correct=costs_ready)
    step("behavior.activity", contains=["活动分类", "缺少回合记录"], click="行为分析")
    totals = expected["all"]
    coverage = f"记录 · 已计价 {totals['priced']:,} / {totals['events']:,}"
    amount = (
        "未计价"
        if not totals["priced"]
        else f"${totals['cost']:.2f} · 部分计价"
        if totals["cost"] >= 1
        else f"${totals['cost']} · 部分计价"
    )
    step(
        "usage.explorer",
        "指标 · 归因费用 · USD",
        "分组 · 来源",
        "总计 · 归因费用 · USD",
        amount,
        coverage,
        click="用量分析",
    )
    step("quota.offline", "未找到凭据。", click="额度")
    step("overview.return", total, click="总览")
    # A previous All snapshot must not satisfy the last click without any change.
    step(
        "range.prepare",
        "没有符合筛选条件的记录。",
        click="今天",
        correct=lambda nodes: not any(n["name"] in (total, "全部时间") for n in nodes),
    )
    step("range.burst", total, "全部时间", click=["7 天", "30 天", "全部"])


def exercise_sync(replay, expected, start):
    step = replay.step
    total = expected["before_sync"]["tokens"]
    step("sync.initial", f"{total:,}", "同步", start=start)
    step("sync.start", "取消", click="同步")
    started = replay.receipt["actions"][-1]["start_qpc_ns"]
    failed = False
    try:
        step("sync.browse", "取消", contains=[f"{total:,} Token"], click="用量记录", reload_stale=True)
    except TimeoutError:
        # Keep the failure. A successful terminal reload is a distinct observation.
        failed = True
        replay.receipt["actions"][-1]["error"] = "browse timeout"
    terminal = step("sync.finish", "再次同步", start=started, timeout=100)
    if failed:
        recover = any(n["name"] == "重新加载第一页" and n["enabled"] for n in terminal)
        step("sync.recovery", contains=[f"{total:,} Token"], click="重新加载第一页" if recover else None)
    step("sync.readback", "全部", click="总览",
         correct=lambda nodes: history_ready([n["name"] for n in nodes if not n["offscreen"]],
                                             expected["before_sync"]))
    step(
        "sync.all",
        f"{expected['all']['tokens'] + 425984:,}",
        f"{expected['all']['events'] + 32768:,}",
        click="全部",
    )
    if failed:
        if replay.args.baseline_terminal:
            # Keep the failed action and the same load. No sync.browse sample may use this receipt.
            replay.receipt["terminal_only_after_failed_browse"] = True
        else:
            raise TimeoutError("sync.browse failed, separate terminal recovery verified")


def exercise(args, env, expected, receipt):
    from first_window import launch
    from frame_probe.record import recording, watch_visibility
    from scope_window import ScopeWindow

    gate = IdleGate(*desktop_idle(), reserved=args.reserved) if args.foreground else None
    safe_launch(gate)
    start = perf_counter_ns()

    with recording(launch, args, env) as pid:
        if args.presentmon:
            # The ordinary 80 ms UIA poll can miss the first result on a warm OS cache.
            # Observe only foreground ownership here. The full guard must still pass.
            import win32gui as gui
            import win32process

            deadline = start + 5_000_000_000
            while perf_counter_ns() < deadline:
                safe_launch(gate)
                hwnd = gui.GetForegroundWindow()
                if hwnd and win32process.GetWindowThreadProcessId(hwnd)[1] == pid and gui.IsWindowVisible(hwnd):
                    break
                sleep(0.003)
        win = ScopeWindow(pid, env, args.out, receipt)
        replay = Replay(args, win, gate, receipt)
        if gate:
            from first_window import until

            def ready():
                shown = win.unobscured()
                active, focus = win.input_state()
                receipt["foreground_check"] = {
                    "ns": perf_counter_ns(),
                    "unobscured": shown,
                    "owner_active": win.active(),
                    "active": active,
                    "focus": focus,
                }
                return shown and active and focus

            until("foreground unavailable", ready, timeout=3)
            visible(win, gate)
        watch = watch_visibility(lambda: visible(win, gate), receipt) if args.presentmon else nullcontext()
        with watch:
            if win.size() != win.pixels(1280):
                win.resize(1280)
                receipt["adjusted_before_observation"] = True
            step = replay.step
            if args.profile == "fresh":
                step("startup.migrate", contains=["还没有用量记录"], start=start)
            elif args.scenario == "sync":
                exercise_sync(replay, expected, start)
            else:
                totals = expected["all"]
                tokens = f"{totals['tokens']:,}"
                events = f"{totals['events']:,}"
                step("cold.overview", tokens, events, "总览", start=start)
                if args.scenario == "idle":
                    idle_run(win, gate, args.recorder, args.out, receipt)
                else:
                    step("overview.trend", tokens, "来源", "模型", start=start)
                    if args.scenario == "explore":
                        exercise_pages(replay, expected)
        win.close()


def prepare(args, work):
    import workload

    if args.profile == "fresh":
        env = workload.isolate(work)
        workload.check_folders(env)
        expected = {}
    else:
        import fixtures

        fixtures.verify(args.fixtures)
        expected = json.loads((args.fixtures / "manifest.json").read_bytes())["expected"][args.profile]
        if args.scenario == "explore":
            from calibrate_frames import duration_labels, duration_members

            db_path = args.fixtures / args.profile / fixtures.DB
            ranking = expected["facts"]["duration"]
            expected["duration_labels"] = duration_labels(db_path, ranking)
            expected["duration_members"] = duration_members(db_path, ranking)
        stage = fixtures.stage_sync if args.scenario == "sync" else workload.stage
        env = stage(args.fixtures, work, args.profile)
    for key in ("CODEX_HOME", "GROK_HOME", "KIMI_CODE_HOME", "XDG_DATA_HOME"):
        if key == "KIMI_CODE_HOME" and key in env:
            continue
        env[key] = str(work / key)
        Path(env[key]).mkdir()
    profile = {"range_preset": "all", "window": "all", "filter": {"timezone": "UTC"}, "auto_refresh_ms": 0}
    if args.scenario == "sync":
        profile.update(range_preset="custom")
        profile["filter"].update(until="2026-11-14", since="2026-01-01")
    workload.save(Path(env["LLMUSAGE_HOME"]) / "desktop.json", profile)
    return env, expected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    path = lambda x: Path(x).resolve()
    parser.add_argument("--out", type=path, required=True)
    parser.add_argument("--exe", type=path, required=True)
    parser.add_argument("--fixtures", type=path)
    parser.add_argument("--reference", type=path)
    parser.add_argument("--profile", choices=("edge", "main", "stress", "wide", "fresh"), required=True)
    parser.add_argument("--scenario", choices=("overview", "explore", "sync", "idle"), default="overview")
    parser.add_argument("--recorder", type=path)
    parser.add_argument(
        "--presentmon",
        type=path,
        help="record per-process displayed and dropped frames",
    )
    parser.add_argument(
        "--baseline-terminal",
        action="store_true",
        help="separate terminal path for known old stress browse failure",
    )
    parser.add_argument("--foreground", action="store_true")
    parser.add_argument(
        "--measure",
        action="store_true",
        help="collect opt-in QPC events from a diagnostic build",
    )
    parser.add_argument(
        "--reserved",
        action="store_true",
        help="operator explicitly reserved the foreground, still reject input during capture",
    )
    parser.add_argument("--launcher-socket", help="optional Cua socket for the owned foreground proxy")
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.presentmon and not (args.measure and args.foreground):
        parser.error("--presentmon needs foreground and measurement build")
    if args.baseline_terminal and not (args.presentmon and args.profile == "stress" and args.scenario == "sync"):
        parser.error("terminal path only for a recorded stress baseline")
    if args.measure and args.scenario == "idle":
        parser.error("use an original uninstrumented executable for idle and stable memory")
    if args.reserved and not args.foreground:
        parser.error("--reserved requires --foreground")
    if args.launcher_socket and not args.foreground:
        parser.error("launcher requires explicit foreground mode")
    if args.profile == "fresh" and args.scenario != "overview":
        parser.error("fresh measures startup only")
    if args.profile != "fresh" and not args.fixtures:
        parser.error("supply a sealed fixture root")
    if args.scenario == "idle" and not args.recorder:
        parser.error("idle needs the DXGI recorder")
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spec-77"))
    import win32gui as gui
    import workload
    from first_window import USER, check_exe, require
    from scope_window import assert_private, private_desktop

    if not args.foreground and not args.desktop:
        return private_desktop()
    if args.desktop:
        assert_private(args.desktop)
    require(not (args.foreground and args.desktop), "incompatible desktop")
    require(USER.SetThreadDpiAwarenessContext(-4), "per-monitor DPI required")
    check_exe(args.exe)
    if args.baseline_terminal:
        require(
            workload.digest(args.exe) == "60bce8bc11d2b89f3ed7a5ee0e9c89aef8953c0173326e60f79c4d13e6a1d9f8",
            "terminal-only diagnosis is restricted to the measured baseline",
        )
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {
        "reserved": args.reserved,
        "lane": "foreground" if args.foreground else "private-desktop",
        "profile": args.profile,
        "scenario": args.scenario,
        "clock": "QPC",
        "actions": [],
        "launches": [],
        "windows": sys.getwindowsversion().build,
        "exe_sha256": workload.digest(args.exe),
        "driver_sha256": workload.digest(Path(__file__)),
        "semantic_path_complete": False,
    }
    anchor = None
    try:
        if args.desktop:
            anchor = gui.CreateWindow("STATIC", "", 0, 0, 0, 1, 1, 0, 0, 0, None)
        env, expected = prepare(args, args.out / "sandbox")
        if args.measure:
            env["LLMUSAGE_SPEC97_MEASURE"] = "1"
            receipt["instrumented"] = True
        if args.launcher_socket:
            from first_window import foreground_launcher

            gate = IdleGate(*desktop_idle(), reserved=args.reserved)
            with foreground_launcher(args.launcher_socket):
                # Activation itself can change the last input. Start a separate
                # uninterrupted interval immediately before the measured launch.
                if not args.reserved:
                    safe_launch(gate)
                exercise(args, env, expected, receipt)
        else:
            exercise(args, env, expected, receipt)
        if args.measure:
            trace = Path(env["LLMUSAGE_HOME"]) / "spec97.tsv"
            require(trace.is_file(), "missing measurement trace")
            receipt["trace_sha256"] = workload.digest(trace)
        receipt["semantic_path_complete"] = True
    except Exception as error:
        import traceback

        receipt.update(
            error=type(error).__name__,
            detail=str(error).splitlines()[0][:140],
            trace=[[Path(row.filename).name, row.lineno] for row in traceback.extract_tb(error.__traceback__)],
        )
        raise
    finally:
        if anchor:
            gui.DestroyWindow(anchor)
        workload.save(args.out / "receipt.json", receipt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
