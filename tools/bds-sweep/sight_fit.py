"""Eye heights that explain a `melee-sight` sweep.

    python tools/bds-sweep/sight_fit.py SWEEP_DIR [SWEEP_DIR ...]

For each sweep: the heights of the mob's eye whose straight line to the
player's eye (1.62 over its feet) the blocks cut in exactly the cases without
a hit, once with a fence 1.0 tall (what one sees) and once 1.5 tall (what stops
a body); spells before the mob's first hit of a trial do not count.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import sight

PLAYER_EYE = 1.62


def boxes(case: str, fence: float) -> list:
    """The blocks of a case as boxes, relative to the floor."""
    group, name = case.split('-', 1)
    out = []
    if group == 'corner':
        for y0, y1, block in sight.CORNERS[name]:
            low, high = y0, y1 + 1
            if 'slab' in block:
                low, high = (y0, y0 + 0.5) if 'bottom' in block else (y0 + 0.5, y0 + 1)
            out.append(((1, low, 0), (2, high, 1)))
    elif name in sight.ROWS:
        for y0, y1, block in sight.ROWS[name]:
            edge = 0.375 if 'fence' in block else 0.4375
            out.append(((1 + edge, y0, -2), (2 - edge, y1 + (fence if 'fence' in block else 1), 3)))
    else:
        for y0, y1, block in sight.PANELS[name]:
            out.append(((1, y0, 0), (1.1825 if block.startswith('trapdoor') else 1.1875, y1 + 1, 1)))
    return out


def crosses(a, b, low, high) -> bool:
    """Whether the line from `a` to `b` runs through the box."""
    enter, leave = 0.0, 1.0
    for k in range(3):
        d = b[k] - a[k]
        if abs(d) < 1e-12:
            if not low[k] <= a[k] <= high[k]:
                return False
            continue
        near, far = sorted(((low[k] - a[k]) / d, (high[k] - a[k]) / d))
        enter, leave = max(enter, near), min(leave, far)
    return enter < leave - 1e-9


def cases(sweep: Path) -> tuple[str, list]:
    """The mob and per case whether it hit, and where both stood."""
    specs = {item['key']: item for item in json.loads((sweep / 'job.json').read_text(encoding='utf-8'))['items']}
    out, mob = [], ''
    for line in (sweep / 'results.jsonl').read_text(encoding='utf-8').splitlines():
        row = json.loads(line)
        mob, case = row['key'].split('|')
        if not case.startswith(('thin-', 'corner-')) or case in ('thin-none', 'thin-door_open'):
            continue
        spec = specs[row['key']]
        held = spec.get('held', 60)
        hits = [d[0] - row['first_tick'] for d in row['damage']
                if d[1] == 'minecraft:player' and d[3] == 'entity_attack']
        spells = [any(start < t < start + held for t in hits) for start in spec.get('placed', (50, 140, 230))
                  if any(t < start + held for t in hits)]
        if spells:
            out.append((case, any(spells), spec['at'], spec['player']))
    return mob, out


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    for sweep in map(Path, sys.argv[1:]):
        mob, seen = cases(sweep)
        for fence in (1.0, 1.5):
            wrong = {}
            for step in range(1, 200):
                eye = step / 100
                wrong[eye] = [case for case, hit, at, stand in seen
                              if any(crosses((at[0], eye, at[2]), (stand[0], PLAYER_EYE, stand[2]), *box)
                                     for box in boxes(case, fence)) == hit]
            least = min(map(len, wrong.values()))
            fits = [eye for eye, cases_ in wrong.items() if len(cases_) == least]
            print(f'{mob}, fences {fence} tall, {len(seen)} cases: eye {min(fits)} to {max(fits)}'
                  + (f', but not {wrong[fits[0]]}' if least else ' explains all'))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
