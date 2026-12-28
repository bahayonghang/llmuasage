import unittest

from frame_probe.join import Event
from frame_probe.timing import accepted_query, match_span


def event(t, name, phase="point", req=1):
    return Event(t, 7, req, 0, name, phase, ())


class QueryCases(unittest.TestCase):
    def test_no_borrowing_between_requests_or_retries(self):
        events = [
            event(1, "query.records.logs", "begin"),
            event(2, "query.records.logs", "end", 2),
            event(3, "request.applied"),
        ]
        with self.assertRaises(ValueError):
            accepted_query(events, "query.records.logs")
        events[1] = event(2, "query.records.logs", "end")
        self.assertEqual(accepted_query(events, "query.records.logs"), (1, 2, 3))
        with self.assertRaises(ValueError):
            accepted_query(events + events, "query.records.logs")

    def test_final_correct_request_only(self):
        wrong = [
            event(1, "query.summary", "begin"),
            event(2, "query.summary", "end"),
            event(3, "request.discarded"),
        ]
        with self.assertRaises(ValueError):
            accepted_query(wrong, "query.summary")
        right = [
            event(4, "query.summary", "begin", 2),
            event(5, "query.summary", "end", 2),
            event(6, "request.applied", "point", 2),
        ]
        self.assertEqual(accepted_query(wrong + right, "query.summary"), (4, 5, 6))

    def test_migration_needs_complete_span(self):
        with self.assertRaises(ValueError):
            match_span(
                [event(1, "migration.bootstrap", "begin")], "migration.bootstrap"
            )
        self.assertEqual(
            match_span(
                [
                    event(1, "migration.bootstrap", "begin"),
                    event(6, "migration.bootstrap", "end"),
                ],
                "migration.bootstrap",
            ),
            (1, 6),
        )

    def test_timed_retry_counts_both_attempts_and_the_gap(self):
        events = []
        for at in [1, 8]:
            events += [
                event(at, "worker.attempt", "begin"),
                event(at + 1, "query.records.logs", "begin"),
                event(at + 2, "query.records.logs", "end"),
                event(at + 3, "worker.attempt", "end"),
            ]
        events.append(event(14, "request.applied"))
        self.assertEqual(accepted_query(events, "query.records.logs"), (2, 10, 14))
        with self.assertRaises(ValueError):
            accepted_query(events[1:], "query.records.logs")

    def test_sync_read_does_not_include_the_import_writes(self):
        from frame_probe.timing import sync_times

        events = [
            event(2, "sync.run"),
            event(3, "query.sync.preflight", "begin"),
            event(4, "query.sync.preflight", "end"),
            event(80, "sync.finished"),
            event(95, "sync.returned"),
            event(97, "sync.completed"),
        ]
        self.assertEqual(sync_times(events, 1), (3, 4, 97))
        events[2] = event(4, "query.sync.preflight", "end", 3)
        with self.assertRaises(ValueError):
            sync_times(events, 1)
