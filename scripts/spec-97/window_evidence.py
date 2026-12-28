"""Read only the local, sealed captures alongside a #97 window sample list."""

import json
import re
import stat
from hashlib import sha256
from pathlib import Path

from fixtures import require
from scenarios import WINDOW, fingerprint


def read_capture(root, name, expected):
    require(root is not None and isinstance(name, str) and name.endswith(".json"), "missing evidence")
    path = root
    for part in name.replace("\\", "/").split("/"):
        require(
            re.fullmatch(r"[\w.-]+", part)
            and not part.endswith(".")
            and not re.fullmatch(r"(?i:con|prn|aux|nul|(?:com|lpt)[0-9¹²³])", part.split(".")[0]),
            "invalid evidence path",
        )
        path = path / part
        try:
            info = path.lstat()
        except OSError as err:
            raise ValueError("missing evidence file") from err
        require(
            not stat.S_ISLNK(info.st_mode)
            and not (getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT),
            "evidence links are not allowed",
        )
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "expected regular evidence file")
    data = path.read_bytes()
    require(sha256(data).hexdigest() == expected, "wrong evidence digest")
    capture = json.loads(data)
    require(isinstance(capture, dict), "invalid evidence")
    return capture


def replay_action(raw, receipt, name):
    matches = [a for a in receipt.get("actions", []) if a.get("id") == name]
    require(len(matches) == 1, "missing or duplicate replay action")
    action = matches[0]
    posted, observed = action.get("start_qpc_ns"), action.get("uia_observed_qpc_ns")
    require(
        action.get("observed") is True
        and not action.get("error")
        and type(posted) is int
        and type(observed) is int
        and 0 < posted < observed
        and posted == raw.get("replay_start_qpc_ns"),
        "wrong replay action",
    )
    return posted, observed


def check_timings(raw, metrics, receipt):
    events = raw.get("events_qpc_ns")
    intervals = {
        "content_ms": ("start", "content"),
        "layout_paint_ms": ("layout", "paint"),
        "present_ms": ("paint", "content"),
    }
    if "feedback_ms" in metrics:
        intervals["feedback_ms"] = ("start", "feedback")
    for kind in ("query", "migration"):
        if kind + "_ms" in metrics:
            intervals[kind + "_ms"] = (kind + "_start", kind + "_end")
    require(
        isinstance(events, dict)
        and set(events) == {k for pair in intervals.values() for k in pair}
        and all(type(n) is int and n > 0 for n in events.values()),
        "missing QPC timing",
    )
    posted, observed = replay_action(raw, receipt, raw["scenario"])
    if raw["scenario"] == "sync.finish":
        # The terminal action reuses the original input. Only the first busy
        # observation bounds its delivery, not the later terminal observation.
        _, busy = replay_action(raw, receipt, "sync.start")
        require(busy < observed, "sync finished before start observation")
        observed = busy
    require(posted <= events["start"] <= observed, "wrong replay action")
    for metric, (begin, end) in intervals.items():
        duration = events[end] - events[begin]
        require(duration > 0 and duration / 1_000_000 == metrics[metric], "wrong timing " + metric)
        if metric in ("query_ms", "migration_ms"):
            require(
                events["start"] <= events[begin] < events[end] <= events["layout"],
                "read outside timing interval",
            )
    require(
        events["start"] <= events["layout"] and events.get("feedback", 0) <= events["content"],
        "impossible frame timing",
    )
    return posted, events["content"]


def check_idle(raw, row, receipt, trace):
    from frames import count_idle

    idle = receipt.get("idle")
    require(
        receipt.get("scenario") == "idle"
        and isinstance(idle, dict)
        and idle.get("lane") == "foreground"
        and idle.get("recorder_control") is True
        and raw.get("quiet") is True
        and raw.get("recorder_control") is True
        and raw["present_source"] == idle.get("present_source") == trace.get("source") == "etw_dxgi",
        "missing idle capture",
    )
    require(
        all(
            trace.get(k) == 0
            for k in (
                "events_lost",
                "buffers_lost",
                "unmatched",
                "unsupported",
                "rejected",
                "stop_result",
                "read_result",
                "close_result",
            )
        ),
        "dropped or incomplete DXGI events",
    )
    require(
        idle.get("stable") == row.get("stable") == raw.get("stable")
        and idle.get("stable")
        and all(
            str(raw["pid"]) in p["private"] and p["second"] <= p["offset"] < p["second"] + 0.1
            for p in idle["stable"]
        ),
        "wrong memory interval",
    )
    start, end = idle.get("start_qpc_ns"), idle.get("end_qpc_ns")
    require(
        type(start) is int
        and type(end) is int
        and start > 0
        and end - start == row["metrics"]["idle_s"] * 10**9,
        "wrong idle interval",
    )
    _, observed = replay_action(raw, receipt, "cold.overview")
    require(observed < start, "idle started before overview")
    previous = trace["start_qpc"]
    for frame in trace["frames"]:
        require(
            previous <= frame["start_qpc"] <= frame["end_qpc"] <= trace["end_qpc"], "disordered DXGI trace"
        )
        previous = frame["end_qpc"]
    count = count_idle(trace, raw["pid"], idle["thread"], start, end)
    require(
        count == idle.get("extra_presents") and all(idle.get(k) == v for k, v in row["metrics"].items()),
        "wrong idle measurements",
    )
    return start, end


class Evidence:
    def __init__(self, root, baseline):
        self.root = Path(root).resolve(strict=True) if root is not None else None
        self.seen = set()
        self.last = {}
        self.startups = {}
        self.builds = {"base": baseline} if baseline else {}
        self.dpi = self.driver = None

    def check(self, row, case):
        try:
            self.check_sample(row, case)
        except (KeyError, TypeError, AttributeError, OSError) as error:
            raise ValueError("incomplete window evidence") from error

    def check_sample(self, row, case):
        digest = row.get("evidence_sha256")
        raw = read_capture(self.root, row.get("evidence"), digest)
        require(digest not in self.seen, "reused evidence")
        self.seen.add(digest)
        require(
            type(row.get("round")) is int and row["round"] > 0 and row.get("side") in ("base", "candidate"),
            "invalid sample identity",
        )
        for key in (
            "profile",
            "scenario",
            "round",
            "side",
            "device",
            "clock",
            "oracle",
            "present_source",
            "ok",
            "foreground",
            "unobscured",
            "lost",
        ):
            require(
                key in row and type(raw.get(key)) is type(row[key]) and raw[key] == row[key],
                "mismatched evidence " + key,
            )
        require(
            not raw.get("error")
            and "result" in raw
            and "reference" in case
            and fingerprint(raw["result"]) == fingerprint(case["reference"]),
            "wrong observed output",
        )

        def sibling(name):
            return read_capture(
                self.root,
                str(Path(row["evidence"].replace("\\", "/")).with_name(name + ".json")),
                raw.get(name + "_sha256"),
            )

        receipt = sibling("receipt")
        self.check_launch(raw, row, receipt)
        if row["scenario"] == "idle":
            start, end = check_idle(raw, row, receipt, sibling("dxgi"))
        else:
            start, end = check_timings(raw, row["metrics"], receipt)
        key = row["profile"], row["scenario"]
        require(self.last.get(key, 0) < start, "reused or out-of-order action")
        self.last[key] = end
        if row["scenario"] in ("cold.overview", "overview.trend"):
            launch = row["profile"], row["side"], row["round"]
            # The verified receipt identifies the single process and HWND. The replay
            # anchor and actual process creation event must also match across actions.
            origin = raw["receipt_sha256"], start, raw["events_qpc_ns"]["start"]
            self.startups.setdefault(launch, {})[row["scenario"]] = origin, end

    def check_launch_pairs(self, contract):
        for (profile, side, number), pair in self.startups.items():
            if (profile, "overview.trend") not in contract:
                continue
            label = f"{profile} {side} {number} launch"
            require(len(pair) == 2, label + " missing overview or trend")
            overview, first = pair["cold.overview"]
            trend, complete = pair["overview.trend"]
            require(overview == trend, label + " different process or start time")
            require(first <= complete, label + " trend displayed before overview")

    def check_launch(self, raw, row, receipt):
        require(
            receipt.get("lane") == "foreground"
            and receipt.get("semantic_path_complete") is True
            and receipt.get("clock") == "QPC"
            and not receipt.get("error")
            and receipt.get("profile") == row["profile"],
            "failed or mismatched replay",
        )
        driver = receipt.get("driver_sha256", "")
        require(
            re.fullmatch("[0-9a-f]{64}", driver) and self.driver in (None, driver), "wrong replay driver"
        )
        self.driver = driver
        exe = receipt.get("exe_sha256", "")
        require(
            re.fullmatch("[0-9a-f]{64}", exe)
            and exe == raw.get("exe_sha256")
            and exe == self.builds.setdefault(row["side"], exe),
            "wrong replay build",
        )
        launches = receipt.get("launches", [])
        require(len(launches) == 1, "ambiguous launch")
        launch = launches[0]
        for k in ("pid", "hwnd"):
            require(type(raw.get(k)) is int and raw[k] > 0 and raw[k] == launch.get(k), "wrong replay " + k)
        dpi = launch.get("dpi")
        require(
            type(dpi) is int
            and dpi > 0
            and (self.dpi is None or self.dpi == dpi)
            and launch.get("initial_client") == [round(n * dpi / 96) for n in WINDOW]
            and not receipt.get("adjusted_before_observation"),
            "wrong client geometry",
        )
        self.dpi = dpi
