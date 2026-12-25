"""The `features` group (backlog W1): every Bedrock feature on prepared grounds. `PLAN=FILE` plays the spots `backlog_tables.py
feature-plan` chose from a pilot, 200 tries each; without it every feature is tried 3 times on every spot of every ground.
`ONLY=TEXT` plays the features with TEXT in the name, `PART=0/4` every fourth: what some leave
behind slows a long session down."""

import json
import math
import os
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
SIZE, DEEP, HIGH, MIDDLE = 40, 14, 34, 20
ARENAS = 20
ALL = lambda y0, y1: [0, y0, 0, SIZE - 1, y1, SIZE - 1]
SURFACE = [[MIDDLE, 0, MIDDLE], [MIDDLE, -1, MIDDLE]]


def trunks(log: str, leaves: str) -> list:
    """Trunks every fourth block under a closed layer of leaves, and a pile of logs."""
    return [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -2), 'dirt'], [ALL(-1, -1), 'grass_block'], *([[x, 0, z, x, 5, z], log] for x in range(8, 33, 4) for z in range(8, 33, 4)),
            [[25, 0, 25, 27, 5, 27], log], [[4, 6, 4, 35, 6, 35], leaves]]


GROUNDS = {
    'meadow': {'blocks': [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -2), 'dirt'], [ALL(-1, -1), 'grass_block']], 'at': SURFACE},
    'sand': {'blocks': [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -1), 'sand']], 'at': SURFACE},
    'mud': {'blocks': [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -1), 'mud']], 'at': SURFACE},
    'snow': {'blocks': [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -1), 'snow']], 'at': SURFACE},
    'rock': {'blocks': [[ALL(-DEEP, 20), 'stone']], 'at': [[MIDDLE, 0, MIDDLE]]},
    'deepslate': {'blocks': [[ALL(-DEEP, 20), 'deepslate']], 'at': [[MIDDLE, 0, MIDDLE]]},
    'netherrack': {'blocks': [[ALL(-DEEP, 20), 'netherrack']], 'at': [[MIDDLE, 0, MIDDLE]]},
    # Ten blocks of water in a basin, for what grows on its floor and on its face.
    'sea on dirt': {'blocks': [[ALL(-DEEP, -11), 'stone'], [ALL(-10, 0), 'dirt'], [[1, -9, 1, 38, 0, 38], 'water']], 'at': [[MIDDLE, -9, MIDDLE], [MIDDLE, 0, MIDDLE], [MIDDLE, 1, MIDDLE]]},
    'sea on sand': {'blocks': [[ALL(-DEEP, -11), 'stone'], [ALL(-10, 0), 'sand'], [[1, -9, 1, 38, 0, 38], 'water']], 'at': [[MIDDLE, -9, MIDDLE], [MIDDLE, 0, MIDDLE]]},
    'pond': {'blocks': [[ALL(-DEEP, -5), 'stone'], [ALL(-4, -2), 'dirt'], [ALL(-1, -1), 'grass_block'], [[14, -1, 14, 19, -1, 26], 'water']], 'at': [[MIDDLE, 0, MIDDLE], [18, 0, MIDDLE], [18, -1, MIDDLE]]},
    # A room of eight in rock.
    'cave': {'blocks': [[ALL(-DEEP, 20), 'stone'], [[4, 0, 4, 35, 7, 35], 'air']], 'at': [[MIDDLE, 0, MIDDLE], [MIDDLE, -1, MIDDLE], [MIDDLE, 7, MIDDLE], [MIDDLE, 8, MIDDLE], [4, 3, MIDDLE]]},
    'mossy cave': {'blocks': [[ALL(-DEEP, 20), 'stone'], [[4, -3, 4, 35, 10, 35], 'moss_block'], [[4, 0, 4, 35, 7, 35], 'air']], 'at': [[MIDDLE, 0, MIDDLE], [MIDDLE, 7, MIDDLE], [MIDDLE, -1, MIDDLE]]},
    'sulfur cave': {'blocks': [[ALL(-DEEP, 20), 'sulfur'], [[4, 0, 4, 35, 7, 35], 'air']], 'at': [[MIDDLE, 0, MIDDLE], [MIDDLE, -1, MIDDLE], [MIDDLE, 7, MIDDLE]]},
    'hell': {'blocks': [[ALL(-DEEP, -1), 'netherrack']], 'at': SURFACE},
    'crimson': {'blocks': [[ALL(-DEEP, -2), 'netherrack'], [ALL(-1, -1), 'crimson_nylium']], 'at': SURFACE},
    'warped': {'blocks': [[ALL(-DEEP, -2), 'netherrack'], [ALL(-1, -1), 'warped_nylium']], 'at': SURFACE},
    'oaks': {'blocks': trunks('oak_log', 'oak_leaves'), 'at': [[21, 3, MIDDLE], [MIDDLE, 3, MIDDLE], [22, 5, 22], [21, 0, MIDDLE], [26, 3, 26]]},
    'jungle': {'blocks': trunks('jungle_log', 'jungle_leaves'), 'at': [[21, 3, MIDDLE], [MIDDLE, 3, MIDDLE], [22, 5, 22], [26, 3, 26]]},
    'pale garden': {'blocks': trunks('pale_oak_log', 'pale_oak_leaves'), 'at': [[21, 3, MIDDLE], [22, 5, 22], [26, 3, 26]]},
}


def names() -> list[str]:
    rows = tomllib.loads((REPO / 'docs/parity/worldgen.toml').read_text(encoding='utf-8'))
    return [f'minecraft:{row.split("/", 2)[2]}' for row in rows if row.startswith(('bedrock/feature/', 'bedrock/builtin_feature/'))]


def extras() -> dict:
    grounds = {name: {**ground, 'kinds': sorted({'air', *(block for _, block in ground['blocks'])})} for name, ground in GROUNDS.items()}
    only = os.environ.get('ONLY', '')
    part, parts = map(int, os.environ.get('PART', '0/1').split('/'))
    every = [name for name in names() if only in name][part::parts]
    if plan := os.environ.get('PLAN'):
        # [feature, ground, spot, tries]: the grounds with the most to do get several arenas, one crew a ground.
        by_ground: dict[str, list] = {}
        for name, ground, at, tries in json.loads(Path(plan).read_text(encoding='utf-8')):
            if name in every:
                by_ground.setdefault(ground, []).append([name, at, tries])
        shares = {ground: 1 for ground in by_ground}
        load = {ground: sum(job[2] for job in jobs) for ground, jobs in by_ground.items()}
        while sum(shares.values()) < ARENAS:
            shares[max(shares, key=lambda ground: load[ground] / shares[ground])] += 1
        arenas, crews = [], []
        for n, (ground, jobs) in enumerate(by_ground.items()):
            crews.append({'name': f'c{n}', 'arenas': list(range(len(arenas), len(arenas) + shares[ground])),
                          'jobs': [[name, math.ceil(tries / shares[ground]), [at] * shares[ground]] for name, at, tries in jobs]})
            arenas += [{'ground': ground}] * shares[ground]
    else:
        # All grounds at once, a spot of each at a time.
        arenas = [{'ground': ground} for ground in GROUNDS]
        spots = [ground['at'] for ground in GROUNDS.values()]
        rounds = [[at[k] if k < len(at) else None for at in spots] for k in range(max(map(len, spots)))]
        crews = [{'name': 'c0', 'arenas': list(range(len(arenas))), 'jobs': [[name, 3, spot] for name in every for spot in rounds]}]
    corner = lambda i: (i % 5 * (SIZE + 8), 40, i // 5 * (SIZE + 8))
    functions = {}
    for crew in crews:
        x, y, z = corner(crew['arenas'][0])
        for n, (name, _, spots) in enumerate(crew['jobs']):
            places = [' '.join(str(a + b) for a, b in zip(corner(i), spot)) for i, spot in zip(crew['arenas'], spots) if spot]
            functions[f"{crew['name']}_{n}"] = [*(f'place feature {name} {place}' for place in places), f'setblock {x + SIZE} {y} {z} stone']
    return {'functions': functions, 'shared': {'size': SIZE, 'deep': DEEP, 'high': HIGH, 'grounds': grounds, 'arenas': arenas, 'crews': crews, 'ticks': 72000,
                                               'strict': bool(os.environ.get('STRICT'))}}


if __name__ == '__main__':
    shared = extras()['shared']
    print(len(names()), 'features', len(shared['arenas']), 'arenas', [(crew['name'], len(crew['arenas']), sum(job[1] for job in crew['jobs'])) for crew in shared['crews']], '(crew, arenas, rounds)')
