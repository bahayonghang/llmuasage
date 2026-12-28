"""Replay bounds for the two documented #98 measurement cases."""

import unittest
from copy import deepcopy

from window_evidence import check_timings


def action(name, posted, observed):
    return {
        "id": name,
        "start_qpc_ns": posted,
        "uia_observed_qpc_ns": observed,
        "observed": True,
    }


class OptionsPrefetchTests(unittest.TestCase):
    def test_only_the_immediately_preceding_form_can_supply_the_complete_read(self):
        receipt = {
            "scenario": "explore",
            "actions": [action("filter.form", 1, 9), action("filter.open", 10, 30)],
        }
        raw = {
            "scenario": "filter.open",
            "replay_start_qpc_ns": 10,
            "events_qpc_ns": {
                "start": 12,
                "query_start": 2,
                "query_end": 6,
                "feedback": 16,
                "layout": 20,
                "paint": 21,
                "content": 25,
            },
        }
        metrics = {
            "content_ms": 13e-6,
            "feedback_ms": 4e-6,
            "query_ms": 4e-6,
            "layout_paint_ms": 1e-6,
            "present_ms": 4e-6,
        }
        with self.assertRaisesRegex(ValueError, "read outside"):
            check_timings(raw, metrics, receipt)
        self.assertEqual(check_timings(raw, metrics, receipt, measured=True), (10, 25))
        for change in (
            lambda actions: actions.pop(0),
            lambda actions: actions.insert(1, action("filter.type", 5, 8)),
            lambda actions: actions[0].update(observed=False),
            lambda actions: actions[0].update(error="timeout"),
            lambda actions: actions[0].update(start_qpc_ns=3),
            lambda actions: actions[0].update(uia_observed_qpc_ns=14),
            lambda actions: actions.insert(0, actions[0].copy()),
        ):
            altered = deepcopy(receipt)
            change(altered["actions"])
            with self.assertRaises(ValueError):
                check_timings(raw, metrics, altered, measured=True)
        for name, start in (("records.next", 2), ("filter.open", 9)):
            altered = deepcopy(receipt)
            altered["actions"][1]["id"] = name
            events = dict(raw["events_qpc_ns"], query_start=start, query_end=start + 4)
            with self.assertRaises(ValueError):
                check_timings(
                    dict(raw, scenario=name, events_qpc_ns=events),
                    metrics,
                    altered,
                    measured=True,
                )
