"""Recompute #97 display endpoints from the current launch, with no UIA latency fallback."""

import json
from hashlib import sha256
from pathlib import Path

from fixtures import require
from frame_probe.join import Timeline
from frame_probe.rendered import check_render
from frame_probe.visibility import coverage_start

PM = "809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a"


def match_span(events, name):
    found = [e for e in events if e.name == name]
    require(len(found) == 2, "missing or ambiguous " + name)
    a, b = found
    require(
        a.thread == b.thread
        and a.request == b.request
        and (a.phase, b.phase) == ("begin", "end")
        and a.ns < b.ns,
        "unpaired " + name,
    )
    return a.ns, b.ns


def accepted_query(events, name):
    ids = {e.request for e in events if e.name == name}
    applied = [e for e in events if e.name == "request.applied" and e.request in ids]
    require(
        len(applied) == 1 and applied[0].request > 0,
        "ambiguous accepted result " + name,
    )
    e = applied[0]
    batch = [v for v in events if v.request == e.request]
    reads = [v for v in batch if v.name == name]
    if len(reads) == 2:
        a, b = match_span(batch, name)
    else:
        # Include the elapsed time across stale reads and the worker retry.
        # Never join distinct requests or accidentally accept an open attempt.
        attempts = [v for v in batch if v.name == "worker.attempt"]
        require(len(attempts) == len(reads) and len(reads) % 2 == 0, "unresolved retry")
        for i in range(0, len(reads), 2):
            left, right = match_span(attempts[i : i + 2], "worker.attempt")
            x, y = match_span(reads[i : i + 2], name)
            require(
                left <= x < y <= right and reads[i].thread == attempts[i].thread,
                "read outside attempt",
            )
            require(not i or attempts[i - 1].ns <= left, "overlapping attempts")
        a, b = reads[0].ns, reads[-1].ns
    require(
        b <= e.ns
        and not any(v.name in {"request.error", "request.discarded"} for v in batch),
        "rejected result",
    )
    return a, b, e.ns


def one(events, name):
    values = [e for e in events if e.name == name]
    require(len(values) == 1, "missing or ambiguous " + name)
    return values[0]


def action(receipt, name):
    found = [a for a in receipt["actions"] if a["id"] == name]
    require(
        len(found) == 1
        and found[0].get("observed") is True
        and not found[0].get("error"),
        "incomplete action " + name,
    )
    return found[0]


def load_trace(folder, receipt):
    path = Path(folder)
    tsv = path / "sandbox/user/.llmusage/spec97.tsv"
    data = tsv.read_bytes()
    require(sha256(data).hexdigest() == receipt["trace_sha256"], "trace digest")
    meta = json.loads((path / "pm.json").read_bytes())
    pid = receipt["launches"][0]["pid"]
    require(
        meta["recorder_sha256"] == PM
        and meta["pid"] == pid
        and meta["pm_exit"] == 0
        and not meta.get("stop_exit"),
        "recorder identity",
    )
    log = (path / "pm.log").read_bytes()
    log = log.decode(
        "utf-16" if log.startswith(b"\xff\xfe") else "utf-8-sig"
    ).casefold()
    require(
        not any(
            token in log
            for token in ("lost", "error:", "dropped event", "buffers dropped")
        ),
        "lost display events",
    )
    clock = meta["clock"]
    created = clock["start_qpc_ns"]
    estimates = [x for delay, x in clock["samples"] if 0 <= delay <= 20000]
    require(
        len(estimates) >= 3
        and max(estimates) - min(estimates) < 20000
        and min(clock["samples"])[1] == created
        and meta["prelaunch_ns"] <= created <= meta["resumed_ns"],
        "clock drift",
    )
    tl = Timeline(data.decode(), (path / "pm.csv").read_text("utf-8-sig"), pid)
    tl.initial_visibility = meta.get("initial_visibility")
    require(created < tl.events[0].ns, "invalid launch time")
    return tl, created


def sync_times(events, start):
    # Sync content covers the whole job. Only the preflight observer is a shared query.
    ran = one(events, "sync.run")
    done = one(events, "sync.finished")
    returned = one(events, "sync.returned")
    publish = one(events, "sync.completed")
    x, y = match_span(events, "query.sync.preflight")
    require(
        ran.request == done.request == returned.request == publish.request
        and all(
            e.request == ran.request for e in events if e.name == "query.sync.preflight"
        )
        and start <= ran.ns <= x < y <= done.ns <= returned.ns <= publish.ns,
        "sync lifecycle",
    )
    return x, y, publish.ns


def endpoints(tl, created, receipt, name):
    check = receipt["visibility"]
    require(
        not check.get("lost_ns")
        and check["checks"] > 2
        and receipt["foreground_check"]["unobscured"]
        and not receipt.get("adjusted_before_observation"),
        "unconfirmed foreground",
    )
    a = action(receipt, name)
    before = a["uia_observed_qpc_ns"]
    posted = a["start_qpc_ns"]
    if name == "sync.finish":
        busy = action(receipt, "sync.start")
        require(posted == busy["start_qpc_ns"], "unrelated sync")
        input_end = busy["uia_observed_qpc_ns"]
    else:
        input_end = before
    all_events = tl.events
    events = [e for e in all_events if posted <= e.ns < before]
    launch = name in ("startup.migrate", "cold.overview", "overview.trend")
    if launch:
        start = created
    else:
        kind = {"filter.type": "input.char", "filter.clear": "input.accelerator"}.get(
            name, "input.mouse.up"
        )
        inputs = [e.ns for e in events if e.name == kind and e.ns < input_end]
        require(inputs, "input missing " + name)
        if kind == "input.mouse.up" and name not in ("sync.finish", "range.burst"):
            require(
                len(inputs) == 1 or name == "sync.browse", "multiple command releases"
            )
        start = inputs[0]
        if name == "range.burst":
            # Start at delivery of the final “all” command, not an earlier queued preset.
            start = inputs[-1]
    require(posted <= start < before, "action clock")
    latest = start
    clocks = {"start": start}
    if name in {"filter.clear", "filter.type"}:
        latest = inputs[-1]
    elif name == "filter.open":
        first = action(receipt, "filter.form")
        between = [e for e in all_events if first["start_qpc_ns"] <= e.ns < before]
        spans = [
            accepted_query(between, "query.options." + k)
            for k in ("sources", "models", "hosts", "projects")
        ]
        begin, _, last = spans[0]
        end = spans[-1][1]
        options = one(between, "request.options")
        trigger = one([e for e in between if e.ns < posted], "input.mouse.up")
        require(
            options.request > 0
            and {e.request for e in between if e.name.startswith("query.options.")}
            == {options.request}
            and all(t == last for _, _, t in spans)
            and trigger.ns <= options.ns <= begin
            and all(spans[i][1] <= spans[i + 1][0] for i in range(3)),
            "different options reads",
        )
        clocks.update(query_start=begin, query_end=end)
        latest = max(start, last)
    elif name == "sync.finish":
        x, y, latest = sync_times(events, start)
        clocks.update(query_start=x, query_end=y)
    elif name == "quota.offline":
        marked = {
            e.frame
            for e in events
            if e.name == "quota.offline.render" and e.ns >= start
        }
        drawn = [d for d in tl.draws if d.layout >= start and d.frame in marked]
        require(drawn, "missing offline result")
        latest = drawn[0].layout
    elif name == "settings.open":
        # A settings action may have more than one frame.
        # Only a single unambiguous displayed state can be inferred from the frozen UIA oracle.
        frames = [
            d
            for d in tl.draws
            if d.layout >= start and d.layout < before and d.shown != 0
        ]
        require(
            len({d.frame for d in frames}) == 1
            and frames
            and all(d.shown for d in frames),
            "ambiguous offline or settings content",
        )
    else:
        query = {
            "cold.overview": "summary.history",
            "overview.trend": "trend",
            "startup.migrate": "summary.history",
            "records.next": "records.logs",
            "records.prev": "records.logs",
            "sessions.duration": "sessions.duration",
            "range.burst": "summary",
            "status.costs": "status.costs",
            "behavior.activity": "activity",
            "usage.explorer": "explorer",
            "sync.browse": "records.logs",
        }[name]
        begin, end, latest = accepted_query(events, "query." + query)
        if name == "startup.migrate":
            x, y = match_span(events, "migration.bootstrap")
            clocks.update(migration_start=x, migration_end=y)
        else:
            if name == "status.costs":
                prices = [
                    e
                    for e in events
                    if e.name == "query.status.price" and e.phase == "end"
                ]
                if prices:
                    end = max(end, prices[-1].ns)
            if name == "sync.browse":
                begin, _, applied = accepted_query(events, "query.records.summary")
                require(applied == latest, "inconsistent history result")
            clocks.update(query_start=begin, query_end=end)
    # UIA provides an attribution bound, never a display timestamp. A dropped
    # frame cannot borrow the next input's layout, even if its numbers match.
    display = tl.first(latest, before)
    if name == "quota.offline":
        require(display.frame in marked, "offline content not displayed")
    clocks.update(layout=display.layout, paint=display.paint, content=display.shown)
    start_guard = check["begin_ns"]
    if name in ("cold.overview", "overview.trend"):
        start_guard = coverage_start(receipt["launches"][0], tl.initial_visibility, start_guard)
        require(created <= start_guard, "invalid early visibility")
    require(
        start_guard <= display.shown < check["end_ns"],
        "display outside observed foreground",
    )
    if not launch:
        feedback = tl.first(start, input_end)
        require(
            check["begin_ns"] <= feedback.shown <= display.shown, "unobserved feedback"
        )
        if name == "sync.browse":
            job = one(all_events, "sync.run")
            done = one(all_events, "sync.finished")
            returned = one(all_events, "sync.returned")
            require(
                job.request == done.request == returned.request
                and job.request > 0
                and job.ns < start <= display.shown < done.ns <= returned.ns,
                "outside active sync",
            )
            require(
                display.shown <= before
                and not any(
                    e.name == "sync.terminal" and e.ns <= display.shown
                    for e in all_events
                ),
                "not browsing during sync",
            )
        clocks.update(feedback=feedback.shown)
    return clocks


def verify_sample(folder, raw, receipt):
    require(raw["present_source"] == "presentmon_displayed", "not a display capture")
    folder = Path(folder)
    identifiers = raw["capture_sha256"]
    for name in ["pm.json", "pm.log", "pm.csv"]:
        file = folder / name
        require(
            not file.is_symlink()
            and file.is_file()
            and file.stat().st_nlink == 1
            and sha256(file.read_bytes()).hexdigest() == identifiers[name],
            "wrong recorder output",
        )
    timeline, start = load_trace(folder, receipt)
    actual = endpoints(timeline, start, receipt, raw["scenario"])
    check_render(timeline, raw["scenario"], actual, raw["result"])
    require(raw["events_qpc_ns"] == actual, "display endpoints differ")
