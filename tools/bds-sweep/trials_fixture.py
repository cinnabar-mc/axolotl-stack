"""The tables `unastar`'s tests compare the breeze, the wind charges, the creaking and the trial spawner with, out of the
recordings of the `trials_*` groups (BDS 1.26.71, docs/research/trial-mobs-bds-1.26.71.md).

    python tools/bds-sweep/trials_fixture.py <runtime>/captures/technical

It reads every run of a group that lies there and writes `crates/unastar/src/entity/mob/testdata/bds-1.26.71-*.json`. Positions
are blocks from the cell's corner on a floor at 0, motions blocks a tick.
"""

from __future__ import annotations

import json
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / 'crates/unastar/src/entity/mob/testdata'
STOOD = [(0.5, 0, 0.5), (0.2, 0, 0.8), (0.5, 0, 0.5), (0.5, 4, 0.5)]
FACED = [0, 90, 180, -45]
# What the first tick of a jump rises more than its launch, and gravity.
LIFT = 0.2655
GRAVITY = 0.08
MOODS = {'neutral': 'N', 'hostile_observed': 'o', 'hostile_unobserved': 'u'}


def runs(folder: Path, group: str) -> list[dict]:
    return [json.loads(path.read_text(encoding='utf-8')) for path in sorted(folder.glob(f'{group}-*Z.json'))]


def write(name: str, table: dict) -> None:
    lines = [f' {json.dumps(key)}: {json.dumps(value, separators=(",", ":"))}' for key, value in table.items()]
    text = '{\n' + ',\n'.join(lines) + '\n}\n'
    (OUT / f'bds-1.26.71-{name}.json').write_bytes(text.encode())
    print(name, len(text) // 1024, 'KB', {key: len(value) for key, value in table.items() if hasattr(value, '__len__')})


def fights(folder: Path):
    """Each breeze in the open: its body by tick, `(feet, motion, on the ground)`, whom it fights by tick, its shots, and whether
    these push its player about, who turns as well."""
    for run in runs(folder, 'trials_breeze'):
        for i in range(4):
            rows = run[f'free {i}']['rows']
            body = {t: v for t, what, v in rows if what == 'b'}
            yield ({t: (v[:3], v[3:6], v[8]) for t, v in body.items()}, {t: (v[9:12], v[12]) for t, v in body.items()},
                   [t for t, what, _ in rows if what == 'shot'], True)
    for run in runs(folder, 'trials_jumps'):
        for i in (0, 1, 3):
            rows = run[f'jumps {i}']['rows']
            body = {t: v for t, what, v in rows if what == 'b'}
            yield ({t: (v[:3], v[3:6], v[7]) for t, v in body.items()}, defaultdict(lambda i=i: (STOOD[i], FACED[i])),
                   [t for t, what, _ in rows if what == 'shot'], False)


def breeze(folder: Path) -> None:
    launches, gaps = [], defaultdict(Counter)
    for body, target, shots, pushed in fights(folder):
        events = [(t, 'shot') for t in shots]
        ticks = sorted(body)
        for t in ticks[1:-1]:
            (_, _, stood), (_, up, flies), (_, on, _) = body[t - 1], body[t], body[t + 1]
            if not stood or flies or abs(up[1] - on[1] - LIFT - GRAVITY) > 0.001 or t - 10 not in body:
                continue
            events.append((t, 'jump'))
            events += [(u, 'land') for u in range(t + 1, t + 90) if u in body and body[u][2]][:1]
            feet, yaw = target[t - 10]
            # It is where it crouched, ten ticks before.
            launches.append([*body[t - 10][0], *feet, yaw, on[0], round(on[1] + GRAVITY, 4), on[2], int(pushed)])
        events.sort()
        for (a, one), (b, two) in zip(events, events[1:]):
            gaps[f'{one} to {two}'][b - a] += 1
    shots, spread = [], []
    for run in runs(folder, 'trials_breeze'):
        for key, case in run.items():
            if not key.startswith('roofed'):
                continue
            for _, what, v in case['rows']:
                if what == 'shot':
                    row = [*v['breeze'][:3], *v['player'], *v['from'], *v['v']]
                    (spread if 'easy' in key else shots).append(row)
    others = []
    for run in runs(folder, 'trials_jumps'):
        for key, case in run.items():
            if key.startswith('at '):
                others += [[re.search(r'at (\w+)', key)[1], *v['from'], *v['v']] for _, what, v in case['rows'] if what == 'shot'][:1]
    write('breeze', {
        'launches': launches,
        'gaps': {key: sorted(count.items()) for key, count in sorted(gaps.items())},
        'shots': [list(row) for row in dict.fromkeys(map(tuple, shots))],
        'shots at others': others,
        'shots on easy': spread,
    })


def wind(folder: Path) -> None:
    pushes, falls = [], []
    for run in runs(folder, 'trials_push'):
        for case in run.values():
            for _, key, v in case['rows']:
                if key.startswith('push') and isinstance(v, dict):
                    burst = next((told for told in v['told'] if told[1] == 'burst'), None)
                    if burst is None or any(told[1] == 'hurt' for told in v['told']):
                        continue
                    who, kind, off = re.match(r'push: (.+) by (\w+) at (.+)', key).groups()
                    if who == 'player flying':
                        # It never took off: it was pushed and fell as the one who stood in creative.
                        continue
                    path = {row[0]: row[1:] for row in v['path'] if len(row) > 2}
                    # The first tick it moves on: what the client or the body makes of it later is its own.
                    first = next((path[t] for t in range(burst[0], burst[0] + 3) if t in path and any(abs(n) > 1e-3 for n in path[t][3:])), None)
                    pushes.append([kind.split('_')[0], who, [float(n) for n in off.split(',')], first[3:] if first else [0, 0, 0]])
                if key.startswith('fall') and isinstance(v, dict) and 'walk' not in key and 'way' not in key:
                    kind = 'breeze' if 'breeze' in key else 'wind'
                    top = max(row[2] for row in v['path'] if len(row) > 3)
                    falls.append([kind, int(re.search(r'(\d+) high', key)[1]), top, sum(told[1] for told in v['told'] if told[2] == 'fall')])
    works, reach, walls = {}, defaultdict(lambda: [0, 0]), []
    for run in runs(folder, 'trials_bursts')[-1:]:
        for key, case in run.items():
            kind, what = key.split(': ')
            seen = defaultdict(list)
            for t, name, value in case['rows']:
                seen[name].append((t, value))
            changed = [any(4 < t < 70 for t, _ in seen[name]) for name in ('block', 'lever')]
            off = [any(t > 71 for t, _ in seen[name]) for name in ('block', 'lever')]
            if around := re.match(r'levers around ([\d.]+)', what):
                x = float(around[1])
                z = (x + 0.5) % 1
                near, far = (2, 2) if kind == 'wind' else (5, 4)
                for name, gap in (('east', near - x), ('west', near - 1 + x), ('south', far - z), ('north', far - 1 + z)):
                    count = reach[f'{kind} {gap:.2f}']
                    count[0] += any(4 < t < 70 for t, _ in seen[name] if t)
                    count[1] += 1
            elif behind := re.match(r'lever behind (\d) (\w+)', what):
                walls.append([kind, int(behind[1]), behind[2], changed[1]])
            elif way := re.match(r'(beside|into) (\w+)', what):
                works.setdefault(way[2], {})[f'{kind} {way[1]}'] = [changed[0], off[0]]
    write('wind', {
        'pushes': pushes, 'falls': falls, 'works': works,
        'reach': sorted([*key.split(), *count] for key, count in reach.items()), 'walls': walls,
    })


def creaking(folder: Path) -> None:
    looks, walls, pairs = {}, {}, {}
    for run in runs(folder, 'trials_creaking'):
        for i in range(4):
            for _, key, v in run[f'looks {i}']['rows']:
                end = {MOODS.get(mood, 'x') for mood in v['moods'][-6:]}
                if len(end) == 1:
                    (walls if 'behind' in key or 'stone' in key else looks).setdefault(key, set()).update(end)
        for i in (0, 2):
            for _, key, v in run[f'pairs {i}']['rows']:
                pairs.setdefault(key, set()).add(MOODS[v[-1][0]])
    camera = defaultdict(dict)
    for run in runs(folder, 'trials_camera'):
        for i in range(4):
            for _, key, (way, there, mood) in run[f'camera {i}']['rows']:
                if there and mood in 'ou':
                    camera[key][way] = mood
    calls, waits, compared, oozes = [], Counter(), {}, []
    for run in runs(folder, 'trials_heart'):
        for i in range(4):
            taken = None
            for t, key, v in run[f'heart {i}']['rows']:
                if key == 'taken':
                    taken = t
                if key == 'called' and t < 1860:
                    # Block columns from the heart's.
                    calls.append([math.floor(v['at'][0]), round(v['at'][1]), math.floor(v['at'][2])])
                    if taken is not None:
                        waits[t - taken] += 1
    for run in runs(folder, 'trials_resin'):
        for i in range(4):
            for _, key, v in run[f'resin {i}']['rows']:
                if key == 'compares' and v[1] is not None:
                    compared.setdefault(v[1], set()).add(v[2])
                if key == 'hit':
                    oozes.append([[x, y, z, bits] for x, y, z, bits in v['resin']])
    write('creaking', {
        'looks': {key: ''.join(sorted(v)) for key, v in looks.items()},
        'walls': {key: ''.join(sorted(v)) for key, v in walls.items()},
        'pairs': {key: ''.join(sorted(v)) for key, v in pairs.items()},
        'camera passes': sorted(key for key, ways in camera.items() if set(ways.values()) == {'o'}),
        'camera stops': sorted(key for key, ways in camera.items() if set(ways.values()) == {'u'}),
        'camera by state': {key: ways for key, ways in sorted(camera.items()) if len(set(ways.values())) == 2},
        'calls': calls, 'waits': sorted(waits.items()),
        'comparator': sorted([far, *read] for far, read in compared.items() if len(read) == 1),
        'oozes': oozes,
    })


def spawner(folder: Path) -> None:
    fights_, waits, hangs, saved = [], [], [], None
    for run in runs(folder, 'trials_spawner'):
        for key, case in run.items():
            if key == 'world':
                saved = saved or next(actor for name, actor in case['rows'][0][2] if name == 'TrialSpawner')
                continue
            egg = key.split()[-1]
            rows = case['rows']
            for name, low, high in (('ordinary', 0, 1000), ('ominous', 1000, 3300)):
                told = []
                for t, what, v in rows:
                    if not low <= t < high:
                        continue
                    if what == 'state':
                        told.append([t - low, 'state', v[0], int(v[1])])
                    elif what == 'came' and v[0] == egg and max(abs(v[1]), abs(v[3])) <= 4.01 and abs(v[2]) in (0.5, 1.5):
                        told.append([t - low, 'mob'])
                    elif what == 'came' and v[0] == 'ominous_item_spawner':
                        told.append([t - low, 'hangs'])
                        hangs.append(v[2])
                    elif what == 'came' and v[0] == 'item' and v[2] == 0.375:
                        told.append([t - low, 'reward'])
                    elif what == 'let go after':
                        waits.append(v)
                fights_.append([int(key.split()[0]), name, told])
    write('trial-spawner', {'fights': fights_, 'waits': sorted(waits), 'hangs over the middle': sorted(hangs), 'saved': saved})


def main() -> None:
    folder = Path(sys.argv[1])
    for table in (breeze, wind, creaking, spawner):
        table(folder)


if __name__ == '__main__':
    main()
