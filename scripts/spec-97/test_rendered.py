"""Reject a different state drawn between a successful query and UIA readback."""

import unittest

from frame_probe.join import Event
from frame_probe.rendered import check_render, key_info
from test_frame_bounds import timeline


def mark(label, *values, frame=1):
    return Event(41, 1, 0, frame, label, "point", values)


class RenderedState(unittest.TestCase):
    def setUp(self):
        self.surface = mark("surface.render", 2, 0, 0, 0)
        self.keys = ["same:13-9", "same:13-8"]
        self.clocks = {"content": 54, "feedback": 54, "layout": 40, "paint": 41}

    def rows(self, keys):
        return [
            mark("records.row.render", i, *key_info(k), len(keys))
            for i, k in enumerate(keys)
        ]

    def test_identical_labels_cannot_mask_duplicate_swapped_or_missing_keys(self):
        del self.clocks["feedback"]  # This test isolates the result frame.
        for keys in [self.keys, self.keys[::-1], self.keys[:1] * 2, self.keys[1:]]:
            with self.subTest(keys=keys):
                tl = timeline([self.surface, *self.rows(keys)], [(40, 54)])
                if keys == self.keys:
                    check_render(tl, "records.next", self.clocks, self.keys)
                else:
                    with self.assertRaisesRegex(ValueError, "row identity"):
                        check_render(tl, "records.next", self.clocks, self.keys)

    def test_wrong_surface_or_frame_cannot_supply_feedback(self):
        for marker in [
            mark("surface.render", 1, 0, 0, 0),
            mark("surface.render", 2, 0, 0, 0, frame=3),
        ]:
            tl = timeline([marker], [(40, 54)])
            with self.assertRaises(ValueError):
                check_render(tl, "records.prev", self.clocks, self.keys)

    def test_picker_feedback_requires_the_search_to_change(self):
        for name, ref, unchanged, changed, end in (
            ("filter.type", "gpt-5", 0, 1, 5),
            ("filter.clear", {}, 5, 4, 0),
        ):
            with self.subTest(name=name):
                clocks = {
                    "start": 36,
                    "feedback": 54,
                    "content": 72,
                    "layout": 60,
                    "paint": 61,
                }
                events = []
                for frame, length in enumerate([unchanged, unchanged, end], 1):
                    events.append(
                        Event(
                            frame * 20 + 1,
                            1,
                            0,
                            frame,
                            "surface.render",
                            "point",
                            (1, 1, 0, 0),
                        )
                    )
                    events.append(
                        Event(
                            frame * 20 + 1,
                            1,
                            0,
                            frame,
                            "picker.render",
                            "point",
                            (length, 1, 0, 0),
                        )
                    )
                tl = timeline(events, [(20, 30), (40, 54), (60, 72)])
                with self.assertRaisesRegex(ValueError, "unchanged search"):
                    check_render(tl, name, clocks, ref)
                tl.events[3] = mark("picker.render", changed, 1, 0, 0, frame=2)
                check_render(tl, name, clocks, ref)

    def test_feedback_is_active_and_completion_is_no_longer_busy(self):
        marks = [
            mark("surface.render", 1, 0, 1, 0),
            Event(61, 1, 0, 2, "surface.render", "point", (2, 0, 0, 0)),
        ]
        tl = timeline(marks, [(40, 54), (60, 75)])
        clocks = dict(self.clocks, content=75, layout=60, paint=61)
        check_render(tl, "sync.finish", clocks, {})
        tl.events[0] = self.surface
        with self.assertRaisesRegex(ValueError, "surface"):
            check_render(tl, "sync.finish", clocks, {})
