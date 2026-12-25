"""The `features` group (backlog W1): every Bedrock feature on prepared grounds. `PLAN=FILE` plays the spots `backlog_tables.py
feature-plan` chose from a pilot, 200 tries each; without it every feature is tried 3 times on every spot of every ground.
`ONLY=TEXT` plays the features with TEXT in the name."""

import json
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
    if plan := os.environ.get('PLAN'):
        jobs = json.loads(Path(plan).read_text(encoding='utf-8'))
    else:
        jobs = [[name, ground, at, 3] for ground, facts in GROUNDS.items() for at in facts['at'] for name in names()]
    by_ground: dict[str, list] = {}
    for name, ground, at, tries in jobs:
        if only in name:
            by_ground.setdefault(ground, []).append([name, at, tries])
    # An arena keeps its ground; the grounds with the most to do get several.
    shares = {ground: 1 for ground in by_ground}
    load = {ground: sum(job[2] for job in jobs) for ground, jobs in by_ground.items()}
    while sum(shares.values()) < ARENAS:
        shares[max(shares, key=lambda ground: load[ground] / shares[ground])] += 1
    arenas = [{'ground': ground, 'jobs': jobs[n::shares[ground]]} for ground, jobs in by_ground.items() for n in range(shares[ground])]
    functions = {name.removeprefix('minecraft:').replace(':', '_'): [f'place feature {name} ~ ~ ~'] for name in names()}
    return {'functions': functions, 'properties': {'function_permission_level': 4}, 'shared': {'size': SIZE, 'deep': DEEP, 'high': HIGH, 'grounds': grounds, 'arenas': arenas, 'ticks': 72000}}


if __name__ == '__main__':
    shared = extras()['shared']
    print(len(names()), 'features', len(shared['arenas']), 'arenas', sum(job[2] for arena in shared['arenas'] for job in arena['jobs']), 'tries')
