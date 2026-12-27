"""Summarize one uninterrupted release run on one machine, never pool systems."""
import argparse
import json
import math
from pathlib import Path
from statistics import median

from workload import require


def stable(samples):
    require([s['second'] for s in samples] == list(range(5, 11)), 'incomplete stable window')
    totals = []
    for sample in samples:
        values = sample['private'].values()
        require(values and min(values) > 0, 'empty process tree')
        totals.append(sum(values))
    return median(totals)


def summarize(rows, paired):
    sides = ('old', 'new') if paired else ('old',)
    count = len(rows) // len(sides)
    require(count >= 20, 'fewer than 20 rounds')
    order = [(n, side) for n in range(1, count + 1) for side in sides]
    require([(r['round'], r['side']) for r in rows] == order, 'broken alternation or missing sample')
    keys = rows[0]['ms'].keys()
    require(keys, 'empty sample')
    for r in rows:
        require(r['ok'] and keys == r['ms'].keys() and r['bytes'].keys() == rows[0]['bytes'].keys(),
                f"failed/incomplete round {r['round']} {r['side']}")
        require(all(math.isfinite(t) and t >= 0 for t in r['ms'].values()), 'invalid time')
    result = {}
    for side in sides:
        group = [r for r in rows if r['side'] == side]
        stat = {'rounds': count, 'p95_ms': {}, 'max_bytes': {}}
        for key in keys:
            stat['p95_ms'][key] = sorted(r['ms'][key] for r in group)[math.ceil(.95 * count) - 1]
        for key in rows[0]['bytes']:
            stat['max_bytes'][key] = max(r['bytes'][key] for r in group)
        if 'cold' in keys and 'stable' in group[0]:
            stat['private_bytes'] = median(stable(r['stable']) for r in group)
        if 'peak_bytes' in group[0]:
            stat['peak_bytes'] = max(r['peak_bytes'] for r in group)
        result[side] = stat
    return result


def compare(folder):
    meta = json.loads((folder / 'run.json').read_bytes())
    rows = [json.loads(line) for line in (folder / 'rounds.jsonl').read_bytes().splitlines()]
    paired = 'new' in meta['binaries']
    require(len(rows) == len(meta['binaries']) * meta['rounds'], 'interrupted or edited run')
    require(all(r['ok'] for r in rows), 'failed sample retained: consult rounds.jsonl')
    stats = summarize(rows, paired)
    if meta['profile'] != 'main' or not paired:
        return stats
    old, new = stats['old'], stats['new']
    checks = {}
    if meta['kind'] == 'native':
        a = new['p95_ms']['cold'] / old['p95_ms']['cold']
        b = new['private_bytes'] / old['private_bytes']
        checks['startup_and_memory'] = min(a, b) <= .8 and max(a, b) <= 1.05
    for key, before in old['p95_ms'].items():
        if key == 'cold' and meta['kind'] == 'native':
            continue
        after = new['p95_ms'][key]
        checks[key] = after <= before + max(.05 * before, 5)
        if key == 'during-sync.feedback' or (meta['kind'] == 'web' and key.endswith('.feedback')):
            checks[key + '.100ms'] = after <= 100
        if key in new['max_bytes']:
            checks[key + '.web'] = after <= 400 and new['max_bytes'][key] <= 128 * 1024
    stats['path_checks'] = checks
    return stats


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run', type=Path)
    args = parser.parse_args()
    result = compare(args.run)
    print(json.dumps(result, indent=2))
    if not all(result.get('path_checks', {}).values()):
        raise SystemExit(1)
