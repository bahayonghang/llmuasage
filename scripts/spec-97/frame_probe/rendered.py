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
