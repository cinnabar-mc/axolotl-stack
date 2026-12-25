#!/usr/bin/env python3
"""The Overworld structures BDS builds in code: where they start and what they are made of (session W3 of
docs/research/verification-backlog.md), on plain BDS with natural worlds:

    code_structures.py ask --seed 12345                 # `/locate` for every kind from many points, 2 minutes
    code_structures.py save RUN --nth 0                 # the chunks around one place of each kind in RUN, nobody online
    code_structures.py save RUN --every village         # smaller squares around all places of one kind in RUN
    code_structures.py people RUN --nth 0               # the same for the kinds with mobs, with a player beside each
    code_structures.py table RUN [RUN ...]              # the answers of `ask` as a fixture

RUN is the folder `ask` printed; its `answers.json` holds rows `[kind, x, z, found x, found z]`, null where BDS found
none. `/locate` knows desert and jungle temples, igloos and swamp huts by one name, so they are asked for once more
beside a biome that has only the one; those rows have the kind `temple in BIOME`. `save` and `people` copy the world,
with `sites.json` beside it. `--nth` takes the nth nearest place to (0, 0) of each kind, `--only` a part of the kinds.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dimensions  # noqa: E402
import overworld  # noqa: E402

OUT = Path(__file__).resolve().parents[2] / 'crates/unastar/tests/fixtures/bds_1_26_51_overworld_structures.json'
# How many chunks around its place a kind can reach.
RADIUS = {'village': 5, 'mineshaft': 5, 'stronghold': 7, 'monument': 3, 'pillager_outpost': 4, 'shipwreck': 2, 'ruins': 3,
          'buried_treasure': 1, 'ruined_portal': 2, 'mansion': 5, 'ancient_city': 8, 'temple': 2}
TEMPLE_BIOMES = ('swampland', 'desert', 'jungle', 'bamboo_jungle', 'ice_plains', 'cold_taiga')
WITH_MOBS = r'village|monument|pillager_outpost|mansion|ruins|swampland|ice_plains|cold_taiga|ancient_city'
AT = re.compile(r'at block (-?\d+), \S+, (-?\d+)')
# A temple further from the biome asked for may be another kind.
BESIDE = 400


def circle(distance: int, count: int) -> list[tuple[int, int]]:
    # A turn off the axes, so that no point lies on a border of cells.
    turns = [math.tau * (i + 0.3) / count for i in range(count)]
    return [(round(distance * math.cos(turn)), round(distance * math.sin(turn))) for turn in turns]


def points(kind: str) -> list[tuple[int, int]]:
    """Where a kind is asked for: strongholds are far apart, treasures side by side."""
    if kind == 'stronghold':
        return [(0, 0)] + [at for distance in (1000, 2500, 4500, 7000, 10000) for at in circle(distance, 10)]
    if kind == 'mansion':
        return [(0, 0), *circle(6000, 8), *circle(14000, 12)]
    step = 200 if kind in ('buried_treasure', 'mineshaft') else 700
    return [(x * step, z * step) for x in range(-2, 3) for z in range(-2, 3)] + circle(5000, 8) + circle(10000, 8)


def place_in(line: str) -> tuple[int, int] | None:
    found = AT.search(line)
    return (int(found[1]), int(found[2])) if found else None


def choose(answers: list[list], nth: int, only: str = '') -> dict[str, tuple[int, int]]:
    """The nth nearest place of each kind, plain `temple` left to its biomes."""
    places: dict[str, set[tuple[int, int]]] = {}
    for kind, _, _, x, z in answers:
        if x is not None and kind != 'temple' and re.search(only, kind):
            places.setdefault(kind, set()).add((x, z))
    ranked = {kind: sorted(found, key=lambda at: (math.hypot(*at), at)) for kind, found in places.items()}
    return {kind: found[nth] for kind, found in ranked.items() if len(found) > nth}


def ask(args: argparse.Namespace) -> None:
    rows: list[list] = []
    with dimensions.Session(f'code-structures-{args.seed}', None, level_type='DEFAULT', level_seed=args.seed) as s:
        # BDS prints its banner after it says that it started; an answer has to name what was asked.
        time.sleep(5)

        def locate(what: str, name: str, x: int, z: int) -> tuple[int, int] | None:
            line = s.ask(f'execute positioned {x} 64 {z} run locate {what} {name}',
                         rf'nearest (minecraft:)?{name} is|No valid structure|ould not find|Syntax error', 180).string
            if 'Syntax error' in line:
                raise SystemExit(f'BDS does not know {what} {name}: {line}')
            return place_in(line)

        for kind in RADIUS:
            for x, z in points(kind):
                rows.append([kind, x, z, *(locate('structure', kind, x, z) or (None, None))])
            print(kind, len({tuple(row[3:]) for row in rows if row[0] == kind and row[3] is not None}), 'places', flush=True)
        for biome in TEMPLE_BIOMES:
            for x, z in [(0, 0), *circle(3000, 6), *circle(7000, 6)]:
                if there := locate('biome', f'minecraft:{biome}', x, z):
                    found = locate('structure', 'temple', *there)
                    near = found and max(abs(a - b) for a, b in zip(found, there)) < BESIDE
                    rows.append([f'temple in {biome}' if near else 'temple', *there, *(found or (None, None))])
            print(biome, len({tuple(row[3:]) for row in rows if row[0] == f'temple in {biome}'}), 'temples', flush=True)
        # Written before the server stops, so that a failed stop loses nothing.
        (s.out / 'answers.json').write_text(json.dumps({'seed': args.seed, 'rows': rows}), encoding='utf-8')
    strongholds = {tuple(row[3:]) for row in rows if row[0] == 'stronghold' and row[3] is not None}
    if len(strongholds) < 10:
        print(f'only {len(strongholds)} strongholds: ask from more points')


def save(args: argparse.Namespace) -> None:
    people = args.action == 'people'
    known = json.loads((args.run / 'answers.json').read_text(encoding='utf-8'))
    if every := getattr(args, 'every', ''):
        places = sorted({(x, z) for kind, _, _, x, z in known['rows'] if kind == every and x is not None}, key=lambda at: math.hypot(*at))
        sites = {f'{every} {n}': at for n, at in enumerate(places)}
    else:
        sites = choose(known['rows'], args.nth, args.only or (WITH_MOBS if people else ''))
    radius = lambda kind: getattr(args, 'radius', None) or RADIUS[kind.split()[0]]  # noqa: E731
    with dimensions.Session(f'{args.action}-{known["seed"]}-{every or args.nth}', None, snapshot=True, level_type='DEFAULT', level_seed=known['seed']) as s:
        # Natural spawning stays on where mobs are asked for: whether it brings those of structures is part of the question.
        s.cmd(*dimensions.QUIET[int(people):], 'gamerule dofiretick false', 'gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'time set noon')
        time.sleep(5)
        (s.out / 'sites.json').write_text(json.dumps({'seed': known['seed'], 'player': people, 'sites': sites}), encoding='utf-8')
        if people:
            s.join(dimensions.PLAYER)
            s.cmd(f'gamemode creative {dimensions.PLAYER}')
            for kind, (x, z) in sites.items():
                s.cmd(f'tp {dimensions.PLAYER} {x} 140 {z}')
                s.await_loaded('overworld', [(x, z)])
                time.sleep(10)
                print(kind, flush=True)
        else:
            overworld.generate(s, [overworld.around(x, z, radius(kind)) for kind, (x, z) in sites.items()])
        time.sleep(10)


def table(args: argparse.Namespace) -> None:
    seeds: dict[int, set[tuple]] = {}
    for run in args.runs:
        known = json.loads((run / 'answers.json').read_text(encoding='utf-8'))
        rows = {tuple(row) for row in known['rows']}
        if rows != seeds.setdefault(known['seed'], rows):
            raise SystemExit(f'two runs of seed {known["seed"]} differ: {sorted(rows ^ seeds[known["seed"]], key=str)[:5]}')
    parts = []
    for seed, rows in sorted(seeds.items()):
        kinds: dict[str, list] = {}
        for kind, *row in sorted(rows, key=str):
            kinds.setdefault(kind, []).append(row)
        parts.append(f' "{seed}": {{\n' + ',\n'.join(f'  "{kind}": {json.dumps(asked)}' for kind, asked in kinds.items()) + '\n }')
    source = '"source": "BDS 1.26.51, tools/bds-sweep/code_structures.py ask: by seed and kind, rows of x, z, found x, found z"'
    OUT.write_text('{\n ' + source + ',\n' + ',\n'.join(parts) + '\n}\n', encoding='utf-8', newline='\n')
    print(OUT.name, {seed: len(rows) for seed, rows in seeds.items()})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='action', required=True)
    p = sub.add_parser('ask')
    p.add_argument('--seed', type=int, required=True)
    p.set_defaults(do=ask)
    for name in ('save', 'people'):
        p = sub.add_parser(name)
        p.add_argument('run', type=Path)
        p.add_argument('--nth', type=int, default=0)
        p.add_argument('--only', default='', help='a regular expression for the kinds')
        if name == 'save':
            p.add_argument('--every', default='', help='all places of this kind')
            p.add_argument('--radius', type=int, help='chunks around each place')
        p.set_defaults(do=save)
    p = sub.add_parser('table')
    p.add_argument('runs', type=Path, nargs='+')
    p.set_defaults(do=table)
    args = parser.parse_args()
    args.do(args)
    return 0


if __name__ == '__main__':
    sys.exit(main())
