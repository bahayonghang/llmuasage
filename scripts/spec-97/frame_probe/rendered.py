"""Bind the first displayed frame to the expected workbench state and synthetic rows."""

from fixtures import require

PAGES = {
    "startup": 1,
    "cold": 1,
    "overview": 1,
    "range": 1,
    "filter": 1,
    "records": 2,
    "sessions": 3,
    "behavior": 4,
    "usage": 5,
    "status": 6,
    "quota": 7,
    "settings": 8,
}


def key_info(key):
    data = key.encode("utf8")
    value = 0xCBF29CE484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) % 2**64
    return len(data), value if value < 2**63 else value - 2**64


def prior_picker_length(tl, start):
    previous = [d for d in tl.draws if d.shown and d.shown < start]
    require(previous, "missing previous search")
    draw = previous[-1]
    lengths = [
        e.values[0]
        for e in tl.events
        if e.frame == draw.frame
        and e.name == "picker.render"
        and draw.layout <= e.ns <= draw.paint
    ]
    require(len(lengths) == 1, "missing previous search")
    return lengths[0]


# At the fixed revision these actions set loading or the new selection before
# dispatch. Page identity alone cannot distinguish an unrelated earlier redraw.
DISPATCH = {
    "records.next": ("records", "records.logs"),
    "records.prev": ("records", "records.logs"),
    "sessions.duration": ("sessions", "sessions.duration"),
    "status.costs": ("status", "status.costs"),
    "range.burst": ("summary", "summary"),
}


def check_dispatch(events, name, clocks, layout):
    command, query = DISPATCH[name]

    def only(test):
        found = [(i, e) for i, e in enumerate(events) if test(e)]
        require(len(found) == 1, "missing or ambiguous feedback dispatch " + name)
        return found[0]

    i, press = only(lambda e: e.name == "input.mouse.up" and e.ns == clocks.get("start"))
    j, read = only(lambda e: e.name == "query." + query and e.phase == "begin"
                   and e.ns == clocks.get("query_start"))
    a, sent = only(lambda e: e.name == "request." + command and e.request == read.request)
    done, applied = only(lambda e: e.name == "request.applied" and e.request == read.request)
    # Use stream order as well as QPC. Dispatch and its nested marker may
    # share one 100 ns tick. No other dispatch can supply the matching ID.
    def envelope(phase):
        return only(lambda e: e.name == "request.dispatch" and e.phase == phase
                    and e.thread == press.thread and e.request == press.request)

    b, begin = envelope("begin")
    c, end = envelope("end")
    require(
        press.request > 0 and read.request > 0 and press.request != read.request
        and press.thread == sent.thread == applied.thread
        and i < b < a < c and a < j < done
        and press.ns <= begin.ns <= sent.ns <= end.ns <= layout
        and sent.ns <= read.ns < applied.ns <= clocks["layout"],
        "feedback before matching dispatch " + name,
    )


def check_render(tl, name, clocks, ref):
    family = name.split(".")[0]
    for phase in ("feedback", "content"):
        if phase not in clocks:
            continue
        shown = [d for d in tl.draws if d.shown == clocks[phase]]
        require(len(shown) == 1, "ambiguous surface presentation")
        draw = shown[0]
        events = [
            e
            for e in tl.events
            if e.frame == draw.frame and draw.layout <= e.ns <= draw.paint
        ]

        def metrics(label, events=events):
            return [tuple(e.values) for e in events if e.name == label]

        surfaces = metrics("surface.render")
        require(len(surfaces) == 1, "missing or ambiguous surface")
        page, editing, active, pending = surfaces[0]
        if family == "sync":
            busy = phase == "feedback" or name == "sync.browse"
            target = 1 if name == "sync.finish" and busy else 2
            require(
                not editing and page == target and active == busy, "wrong sync surface"
            )
        else:
            require(
                page == PAGES[family]
                and editing == (family == "filter")
                and not active,
                "wrong rendered surface",
            )
        if phase == "feedback" and name in DISPATCH:
            check_dispatch(tl.events, name, clocks, draw.layout)
        if family == "filter":
            pickers = metrics("picker.render")
            require(len(pickers) == 1 and pickers[0][1] == 1, "missing options")
            if phase == "feedback" and name != "filter.open":
                previous = prior_picker_length(tl, clocks["start"])
                current = pickers[0][0]
                require(
                    (previous == 0 and 0 < current <= len(ref.encode("utf8")))
                    if name == "filter.type"
                    else 0 <= current < previous,
                    "unchanged search",
                )
            if phase == "content":
                length = len(ref.encode("utf8")) if name == "filter.type" else 0
                require(pickers[0][0] == length, "wrong displayed search")
        if phase == "content":
            require(
                (draw.layout, draw.paint) == (clocks["layout"], clocks["paint"]),
                "wrong result frame",
            )
            if family == "records":
                expected = [(i, *key_info(key), len(ref)) for i, key in enumerate(ref)]
                require(
                    metrics("records.row.render") == expected,
                    "wrong displayed row identity",
                )
            if family in ("range", "cold", "startup"):
                require(not pending, "overview still pending")
