"""Regression guards for action-specific feedback and stable screen geometry."""

import unittest
from types import SimpleNamespace

from frame_probe.join import Draw, Event
from frame_probe.rendered import check_render


class ResponseTest(unittest.TestCase):
    def test_stale_page_cannot_be_feedback_before_the_command_dispatches(self):
        def event(ns, request, frame, label, phase="point", values=()):
            return Event(ns, 1, request, frame, label, phase, values)

        for timing in (9, 13):
            trace = SimpleNamespace(
                draws=[Draw(4, 1, 10, 12, 13, 14, 16)],
                events=[
                    event(5, 2, 3, "input.mouse.up"),
                    event(7, 2, 3, "request.dispatch", "begin"),
                    event(timing, 3, 3, "request.sessions"),
                    event(timing, 2, 3, "request.dispatch", "end"),
                    event(11, 0, 4, "surface.render", values=(3, 0, 0, 0)),
                    event(17, 3, 0, "query.sessions.duration", "begin"),
                    event(18, 3, 0, "query.sessions.duration", "end"),
                    event(19, 3, 0, "request.applied"),
                ],
            )
            clocks = dict(start=5, feedback=16, query_start=17, query_end=18, layout=20)
            if timing == 9:
                check_render(trace, "sessions.duration", clocks, [])
                trace.events[2] = event(9, 9, 3, "request.sessions")
            with self.assertRaisesRegex(ValueError, "feedback"):
                check_render(trace, "sessions.duration", clocks, [])

    def test_offscreen_flag_alone_cannot_prove_a_visible_rank(self):
        from frames import ranking_visible

        def node(name, y, role="Button"):
            return dict(name=name, x=1000, y=y, offscreen=False, role="ControlType." + role)

        pane = node("llmusage", 705, "Pane")
        for y, expected in [(976, True), (1135, False), (1246, False), (340, False)]:
            nodes = [pane, node("活跃分钟", y), node("打开会话 1 · row", y + 74)]
            self.assertEqual(ranking_visible(nodes, (1600, 1000)), expected)

    def test_wait_for_history_before_switching_to_all(self):
        from frames import history_ready

        before = dict(tokens=1200, events=10, until="2026-11-14")
        labels = ["全部", "再次同步", "全部来源", "时区 · UTC", "2026-01-01 → 2026-11-14",
                  "Token 总量", "1,200", "记录", "10"]
        self.assertFalse(history_ready(["全部", "正在读取本地用量…"], before))
        self.assertFalse(history_ready(labels[:-1] + ["11"], before))
        self.assertTrue(history_ready(labels, before))
