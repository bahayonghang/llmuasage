"""Join the target swap chain to PresentMon v1 QPC events. No nearest-frame inference."""

import csv
from dataclasses import dataclass
from decimal import Decimal
from io import StringIO

from fixtures import require


@dataclass(frozen=True)
class Event:
    ns: int
    thread: int
    request: int
    frame: int
    name: str
    phase: str
    values: tuple


@dataclass
class Draw:
    frame: int
    present: int
    layout: int
    paint: int
    submit: int
    returned: int
    # None means unknown, zero means a proven dropped frame.
    shown: int | None = None


def read_events(tsv, pid):
    header, *lines, end = tsv.splitlines()
    require(
        header.split("\t") == ["qpc", "10000000", str(pid), "0"],
        "wrong process, clock or lost events",
    )
    require(end.split("\t") == ["complete", str(len(lines))], "truncated QPC stream")
    result = []
    for line in lines:
        t, tid, rid, frame, name, phase, a, b, c, d = line.split("\t")
        result.append(
            Event(
                int(t) * 100,
                int(tid),
                int(rid),
                int(frame),
                name,
                phase,
                tuple(map(int, (a, b, c, d))),
            )
        )
    require(
        result
        and result[0].name == "process.main"
        and result[-1].name == "process.exit",
        "open trace",
    )
    return sorted(result, key=lambda e: e.ns)


def draws(events):
    layout, painting, paint = {}, set(), {}
    thread = events[0].thread
    rendering = submit = returned = None
    present = 0
    for e in events:
        if e.name not in {
            "layout.begin",
            "paint.begin",
            "paint.end",
            "renderer.draw",
            "dxgi.submit",
            "dxgi.return",
            "dxgi.id",
            "dxgi.error",
        }:
            continue
        require(e.thread == thread and e.frame > 0, "mixed renderer")
        f = e.frame
        if e.name == "layout.begin":
            require(f not in layout, "duplicate layout")
            layout[f] = e.ns
        elif e.name == "paint.begin":
            require(
                f in layout and f not in painting and f not in paint, "unmatched paint"
            )
            painting.add(f)
        elif e.name == "paint.end":
            require(f in painting, "missing paint")
            painting.remove(f)
            paint[f] = e.ns
        elif e.name == "renderer.draw":
            require(f in paint and rendering is None, "ambiguous draw")
            rendering = f
        elif e.name == "dxgi.submit":
            require(f == rendering and submit is None, "ambiguous submit")
            submit = e.ns
        elif e.name == "dxgi.return":
            require(
                f == rendering and submit and returned is None and not e.values[0],
                "failed Present",
            )
            returned = e.ns
        else:
            require(
                e.name == "dxgi.id"
                and f == rendering
                and returned
                and e.values[0] == present + 1,
                "missing or duplicate swap-chain ID",
            )
            present += 1
            yield Draw(f, present, layout[f], paint[f], submit, returned)
            rendering = submit = returned = None
    require(present and rendering is None and not painting, "incomplete draw sequence")


def ns(ms):
    value = Decimal(ms)
    require(value.is_finite() and value >= 0, "invalid duration")
    return round(value * 1_000_000)


class Timeline:
    def __init__(self, tsv, pm, pid):
        self.events = read_events(tsv, pid)
        self.draws = list(draws(self.events))
        chain = None
        cursor = 0
        last = 0
        for row in csv.DictReader(StringIO(pm.lstrip("\ufeff"))):
            require(
                row["Runtime"] == "DXGI" and int(row["ProcessID"]) == pid,
                "wrong target",
            )
            address = int(row["SwapChainAddress"], 16)
            require(address and chain in (None, address), "multiple swap chains")
            chain = address
            start = int(row["QPCTime"]) * 100
            while cursor < len(self.draws) and self.draws[cursor].returned < start:
                cursor += 1
            require(cursor < len(self.draws), "unattributed Present")
            draw = self.draws[cursor]
            cursor += 1
            require(
                draw.submit
                <= start
                <= start + ns(row["msInPresentAPI"])
                <= draw.returned,
                "Present outside renderer call",
            )
            delay = ns(row["msUntilDisplayed"])
            if row["Dropped"] == "1":
                require(delay == 0, "conflicting drop")
                draw.shown = 0
            else:
                require(row["Dropped"] == "0" and delay > 0, "no actual display")
                draw.shown = start + delay
                require(
                    last < draw.shown < self.events[-1].ns, "display order or lifetime"
                )
                last = draw.shown
        require(chain is not None, "no swap-chain records")

    def first(self, after, before=None):
        """Require a known disposition for every relevant submit up to first display."""
        for draw in self.draws:
            if draw.layout < after:
                continue
            require(draw.shown is not None, "missing display disposition")
            if draw.shown:
                require(before is None or draw.shown < before, "late display")
                return draw
        raise ValueError("no displayed frame")
