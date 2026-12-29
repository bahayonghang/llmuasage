"""Negative controls for the last displayed frame attributable to one action."""

import unittest

from frame_probe.join import Draw, Event, Timeline
from frame_probe.timing import endpoints
from test_measured_actions import action


def point(t, name, phase="point", request=1):
    return Event(t, 1, request, 0, name, phase, ())


def timeline(events, draws):
    trace = object.__new__(Timeline)
    trace.events = events
    trace.draws = [
        Draw(i, i, t, t + 1, t + 2, t + 3, shown)
        for i, (t, shown) in enumerate(draws, 1)
    ]
    return trace


def receipt(*steps):
    return {
        "actions": list(steps),
        "visibility": {"begin_ns": 1, "end_ns": 180, "checks": 12},
        "foreground_check": {"unobscured": True},
    }


class FrameBounds(unittest.TestCase):
    def test_display_after_next_command_is_not_feedback(self):
        steps = receipt(action("filter.type", 19, 40), action("filter.clear", 49, 80))
        tl = timeline(
            [
                point(20, "input.char"),
                point(22, "input.char"),
                point(50, "input.accelerator"),
            ],
            [(24, 0), (51, 60)],
        )
        self.assertEqual(endpoints(tl, 1, steps, "filter.clear")["content"], 60)
        with self.assertRaisesRegex(ValueError, "late display"):
            endpoints(tl, 1, steps, "filter.type")

    def test_job_is_already_finished_while_ui_still_says_cancel(self):
        steps = receipt(
            action("sync.start", 18, 39),
            action("sync.browse", 47, 80),
            action("sync.finish", 18, 160),
        )
        tl = timeline(
            [
                point(22, "sync.run"),
                point(50, "input.mouse.up"),
                point(51, "query.records.summary", "begin", 2),
                point(52, "query.records.summary", "end", 2),
                point(53, "query.records.logs", "begin", 2),
                point(54, "query.records.logs", "end", 2),
                point(55, "request.applied", request=2),
                point(60, "sync.finished"),
                point(61, "sync.returned"),
                point(100, "sync.completed"),
                point(101, "sync.terminal"),
            ],
            [(56, 70)],
        )
        with self.assertRaisesRegex(ValueError, "outside active sync"):
            endpoints(tl, 1, steps, "sync.browse")
        tl.draws[0].shown = 59
        self.assertEqual(endpoints(tl, 1, steps, "sync.browse")["content"], 59)
        tl.events[7] = point(60, "sync.finished", request=3)
        with self.assertRaisesRegex(ValueError, "outside active sync"):
            endpoints(tl, 1, steps, "sync.browse")
