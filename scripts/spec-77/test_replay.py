import json
import tempfile
import unittest
from pathlib import Path
from urllib.request import ProxyHandler, build_opener

import workload


class Replay(unittest.TestCase):
    def test_selected_range_alone_is_not_correct_content(self):
        from PIL import Image
        from window import matches
        correct = Image.new('RGB', (4, 2), 'white')
        correct.putpixel((0, 0), (10, 5, 8))
        stale = correct.copy()
        stale.putpixel((2, 0), (0, 0, 0))
        feedback = [[0, 0, 2, 2]]
        values = [[2, 0, 4, 2]]
        self.assertTrue(matches(stale, correct, feedback))
        self.assertFalse(matches(stale, correct, feedback + values))
        with self.assertRaises(ValueError):
            matches(stale, correct, [])

    def test_ties_and_rolling_boundary_do_not_collapse_sessions(self):
        from probe import edge_cases, sessions
        cases = edge_cases()
        self.assertEqual(cases['bounds'][1]['total_tokens'], 6)
        self.assertEqual(cases['priced-zero'][1]['cost_usd'], 0)
        self.assertIsNone(cases['unknown'][1]['cost_usd'])
        self.assertEqual(cases['all'][1]['session_count'], 63)
        recent, ranking = sessions(1)
        self.assertEqual((recent[0]['session_id'], recent[20]['session_id']),
                         ('opencode:range-59-23', 'codex:range-59-3'))
        self.assertEqual(ranking[0]['session_id'], 'claude:range-0-1')
        self.assertEqual(ranking[0]['active_minutes'], 15)
        stress, _ = sessions(10)
        self.assertEqual(stress[20]['session_id'], 'codex:range-59-21')

    def test_failed_or_unpaired_samples_cannot_be_excluded(self):
        from compare import summarize
        rows = [{'side': side, 'round': n, 'ok': True, 'ms': {'duration': n},
                 'bytes': {'duration': 128}} for n in range(1, 21) for side in ('old', 'new')]
        result = summarize(rows, paired=True)
        self.assertEqual(result['old']['p95_ms']['duration'], 19)
        rows[3]['ok'] = False
        with self.assertRaises(ValueError):
            summarize(rows, paired=True)
        del rows[3]
        with self.assertRaises(ValueError):
            summarize(rows, paired=True)

    def test_private_bytes_are_summed_before_taking_medians(self):
        from compare import stable
        samples = [{'second': sec, 'private': {'1': a, '2': b}}
                   for sec, (a, b) in enumerate([(5, 5), (9, 1), (1, 9), (12, 1), (1, 2), (1, 2)], 5)]
        self.assertEqual(stable(samples), 10)
        with self.assertRaises(ValueError):
            stable(samples[1:])

    def test_nonempty_input_and_local_prices_are_replayable(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            workload.inputs(root)
            files = list((root / 'projects').glob('*/*.jsonl'))
            records = [json.loads(line) for line in files[0].read_bytes().splitlines()]
            self.assertEqual(len({r['requestId'] for r in records}), 512)
            self.assertEqual(sum(r['message']['usage']['total_tokens'] for r in records), 6656)
            with workload.prices(root) as origin:
                client = build_opener(ProxyHandler({}))
                with client.open(origin + '/litellm', timeout=2) as response:
                    catalog = json.load(response)
                self.assertEqual(catalog[records[0]['message']['model']]['output_cost_per_token'], 1e-5)
            env = workload.isolate(root / 'run')
            self.assertTrue(Path(env['LLMUSAGE_HOME']).is_relative_to(root))
            self.assertEqual(Path(env['HOME']) / '.llmusage', Path(env['LLMUSAGE_HOME']))
            self.assertNotIn('ANTHROPIC_API_KEY', env)
            with self.assertRaises(FileExistsError):
                workload.isolate(root / 'run')
