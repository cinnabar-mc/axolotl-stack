"""What `/place` answers and builds on BDS 1.26.51.

    BDS_RUNTIME=<slot> BDS_PORT=<port> python tools/bds-sweep/place.py OUT [small|large|pools[:SEED] ...]

Each run is a new flat world (grass at y -61) with 30 by 30 chunks kept loaded. Every case has a pad of its own; the
console's answer is noted, and once the server is stopped, what of the pad differs from the flat ground: the box of the
changes and how many blocks of each kind, with every cell of the small ones. `small` holds the features and feature
rules, `large` the jigsaw structures, `pools` the template pools. OUT gets `<run>-<seed>.json`; `fixture` writes the
answers and block counts of the three with seed 12345 to crates/unastar/src/command/exec/testdata/bds-place.json.
"""

from __future__ import annotations

import json
import re
import shutil
import struct
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import leveldb_read  # noqa: E402
from subchunk_fixture import Console, start, subchunk  # noqa: E402

FIXTURE = Path(__file__).resolve().parents[2] / 'crates/unastar/src/command/exec/testdata/bds-place.json'
SIDE = 30
TOWER, ROADS = 'minecraft:trail_ruins/tower', 'minecraft:trail_ruins/roads'
CAMP = 'minecraft:abandoned_camp/camp/forest'

# (what is asked, commands before it, the command, commands after it). `{x}` and `{z}` are the middle of the pad.
STONE = 'fill {x0} 0 {z0} {x15} 15 {z15} stone'
SMALL = [
    ('ore in stone', [STONE], 'place feature minecraft:coal_ore_feature {x} 8 {z}'),
    ('ore without a namespace', [STONE], 'place feature coal_ore_feature {x} 8 {z}'),
    ('ore in the air', [], 'place feature minecraft:coal_ore_feature {x} 8 {z}'),
    ('ore at the edge of the stone', [STONE], 'place feature minecraft:coal_ore_feature {x0} 8 {z0}'),
    ('oak on grass', [], 'place feature minecraft:oak_tree_feature {x} -60 {z}'),
    ('oak in the air', [], 'place feature minecraft:oak_tree_feature {x} 8 {z}'),
    ('oak in the ground', [], 'place feature minecraft:oak_tree_feature {x} -61 {z}'),
    ('oak under a roof', ['fill {x0} -56 {z0} {x15} -56 {z15} stone'],
     'place feature minecraft:oak_tree_feature {x} -60 {z}'),
    ('oak at y 319', ['setblock {x} 318 {z} dirt'], 'place feature minecraft:oak_tree_feature {x} 319 {z}'),
    ('oak at y 320', ['setblock {x} 319 {z} dirt'], 'place feature minecraft:oak_tree_feature {x} 320 {z}'),
    ('oak at y -65', [], 'place feature minecraft:oak_tree_feature {x} -65 {z}'),
    ('oak far away', [], 'place feature minecraft:oak_tree_feature 5000 -60 5000'),
    ('geode', [STONE], 'place feature minecraft:amethyst_geode_feature {x0} 2 {z0}'),
    ('geode over chests', [STONE, 'fill {x0} 7 {z0} {x15} 7 {z15} chest'],
     'place feature minecraft:amethyst_geode_feature {x0} 2 {z0}'),
    ('geode in the air', [], 'place feature minecraft:amethyst_geode_feature {x0} 8 {z0}'),
    ('fossil in stone', [STONE], 'place feature minecraft:fossil_feature {x} 8 {z}'),
    ('cave carver in stone', [STONE], 'place feature minecraft:underground_cave_carver_feature {x} 8 {z}'),
    ('scattered flowers', [], 'place feature minecraft:scatter_plains_flower_feature {x} -60 {z}'),
    ('a bush', [], 'place feature minecraft:scatter_bush_feature {x} -60 {z}'),
    ('oak and a beehive', [], 'place feature minecraft:oak_tree_with_beehive_feature {x} -60 {z}'),
    ('seagrass on land', [], 'place feature minecraft:scatter_ocean_seagrass_feature {x} -60 {z}'),
    ('rule: flowers of plains', [], 'place featurerule minecraft:plains_after_surface_flowers_feature_rules {x} -60 {z}'),
    ('rule: flowers of plains, high up', [],
     'place featurerule minecraft:plains_after_surface_flowers_feature_rules {x} 100 {z}'),
    ('rule: grass of plains', [], 'place featurerule minecraft:plains_after_surface_tall_grass_feature_rules {x} -60 {z}'),
    ('rule: grass of plains from the corner', [],
     'place featurerule minecraft:plains_after_surface_tall_grass_feature_rules {x0} -60 {z0}'),
    ('rule: of another biome', [], 'place featurerule minecraft:savanna_after_surface_tall_grass_feature_rules {x} -60 {z}'),
    ('rule: cherry trees', [], 'place featurerule minecraft:cherry_grove_after_surface_cherry_tree_feature_rules {x} -60 {z}'),
    ('rule: diorite', [STONE], 'place featurerule minecraft:overworld_underground_diorite_feature {x} 8 {z}'),
    ('rule: coal', [STONE], 'place featurerule minecraft:overworld_underground_coal_ore_lower_feature {x} 8 {z}'),
    ('rule: of the Nether', [], 'place featurerule minecraft:crimson_feature {x} -60 {z}'),
    ('rule: far away', [], 'place featurerule minecraft:plains_after_surface_flowers_feature_rules 5000 -60 5000'),
    ('rule: over the world', [], 'place featurerule minecraft:plains_after_surface_flowers_feature_rules {x} 400 {z}'),
    ('rule: under the world', [], 'place featurerule minecraft:plains_after_surface_flowers_feature_rules {x} -70 {z}'),
    *((f'ore again {i}', [STONE], 'place feature minecraft:coal_ore_feature {x} 8 {z}') for i in range(5)),
    *((f'oak again {i}', [], 'place feature minecraft:oak_tree_feature {x} -60 {z}') for i in range(5)),
    *((f'flowers again {i}', [], 'place feature minecraft:scatter_plains_flower_feature {x} -60 {z}') for i in range(3)),
    ('carver in a thick stone', [f'fill {{x0}} {y} {{z0}} {{x15}} {y + 15} {{z15}} stone' for y in (0, 16, 32)],
     'place feature minecraft:underground_cave_carver_feature {x} 20 {z}'),
    ('rule: diorite in a thick stone', [f'fill {{x0}} {y} {{z0}} {{x15}} {y + 15} {{z15}} stone' for y in range(0, 80, 16)],
     'place featurerule minecraft:overworld_underground_diorite_feature {x} 8 {z}'),
    ('oak over a chest', ['setblock {x} -58 {z} chest'], 'place feature minecraft:oak_tree_feature {x} -60 {z}'),
    ('ore over chests', [STONE, 'fill {x0} 8 {z0} {x15} 8 {z15} chest'],
     'place feature minecraft:coal_ore_feature {x} 8 {z}'),
    ('rule: no such one', [], 'place featurerule minecraft:no_such_rule {x} -60 {z}'),
    # The corner of what is loaded.
    ('ore at the last loaded chunk', ['fill 464 0 464 479 15 479 stone'],
     'place feature minecraft:coal_ore_feature 479 8 479'),
    ('geode at the last loaded chunk', [], 'place feature minecraft:amethyst_geode_feature 470 8 470'),
    ('rule at the last loaded chunk', [],
     'place featurerule minecraft:plains_after_surface_tall_grass_feature_rules 472 -60 472'),
]
LARGE = [
    ('camp', [], 'place structure minecraft:abandoned_camp_forest {x} -60 {z}'),
    ('camp above the ground, start height ignored', [], 'place structure abandoned_camp_forest {x} 40 {z} true'),
    ('ruins', [], 'place structure minecraft:trail_ruins {x} 40 {z}'),
    ('camp above the ground with its jigsaws', [], 'place structure abandoned_camp_forest {x} 40 {z} true true true'),
    ('ruins, start height ignored', [], 'place structure minecraft:trail_ruins {x} 40 {z} true'),
    ('chambers', [], 'place structure minecraft:trial_chambers {x} 40 {z}'),
    ('camp above the ground again', [], 'place structure abandoned_camp_forest {x} 40 {z} true'),
    ('camp over chests', ['fill {x0} 40 {z0} {x15} 41 {z15} chest'], 'place structure abandoned_camp_forest {x} 40 {z} true'),
    ('chambers, start height ignored', [], 'place structure minecraft:trial_chambers {x} 40 {z} true false false ignore_waterlogging'),
]
POOLS = [
    ('tower, depth 1', [], f'place jigsaw {TOWER} minecraft:road_anchor 1 {{x}} 40 {{z}}'),
    ('tower, depth 7', [], f'place jigsaw {TOWER} minecraft:road_anchor 7 {{x}} 40 {{z}}'),
    ('tower, depth 20', [], f'place jigsaw {TOWER} minecraft:road_anchor 20 {{x}} 40 {{z}}'),
    ('tower with its jigsaws', [], f'place jigsaw {TOWER} minecraft:road_anchor 3 {{x}} 40 {{z}} true'),
    ('no such target', [], f'place jigsaw {TOWER} minecraft:no_such_target 3 {{x}} 40 {{z}}'),
    ('target without a namespace', [], f'place jigsaw {TOWER} road_anchor 3 {{x}} 40 {{z}}'),
    ('pool without a namespace', [], 'place jigsaw trail_ruins/tower minecraft:road_anchor 3 {x} 40 {z}'),
    ('camp', [], f'place jigsaw {CAMP} minecraft:bottom 3 {{x}} 40 {{z}}'),
    ('roads', [], f'place jigsaw {ROADS} minecraft:road_in 3 {{x}} 40 {{z}}'),
]
# Only the answer is of interest; they stand where nothing else does.
STRUCTURE_ANSWERS = [
    'place structure minecraft:trail_ruins 5000 40 5000',
    'place structure minecraft:trail_ruins 3000 40 3000 true',
    'place structure minecraft:abandoned_camp_forest 3000 40 3000 true',
    'place structure minecraft:abandoned_camp_forest 2000 400 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 400 2000',
    'place structure minecraft:abandoned_camp_forest 2000 318 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 -64 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 -100 2000 true',
    'place structure minecraft:trail_ruins 2000 -60 2000 false',
    'place structure village 2000 40 2000',
    'place structure minecraft:abandoned_camp_forest 2000 40 2000',
    'place structure minecraft:abandoned_camp_forest 2000 40 2000 false',
    'place structure minecraft:abandoned_camp_forest 2000 -54 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 -53 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 319 2000 true',
    'place structure minecraft:abandoned_camp_forest 2000 320 2000 true',
    *(f'place structure minecraft:abandoned_camp_forest 2000 {y} 2000 true' for y in (330, 350, 365, 367, 369, 371, 373, 375)),
    *(f'place structure minecraft:trail_ruins 2000 {y} 2000 true' for y in (-100, -65, -64, 319, 320, 371, 383, 384, 400, 600)),
    *(f'place structure minecraft:trial_chambers 2000 {y} 2000 true' for y in (-100, -65, -64, -54, -53, 319, 320, 380, 400)),
    'execute in nether run place structure minecraft:trail_ruins 50 40 50',
    'execute in nether run place structure minecraft:abandoned_camp_forest 50 140 50 true',
]
POOL_ANSWERS = [
    f'place jigsaw {TOWER} minecraft:road_anchor 0 2000 40 2000',
    f'place jigsaw {TOWER} minecraft:road_anchor -1 2000 40 2000',
    f'place jigsaw {TOWER} minecraft:road_anchor 21 2000 40 2000',
    f'place jigsaw {TOWER} minecraft:road_anchor 3 5000 40 5000',
    f'place jigsaw {TOWER} minecraft:road_anchor 3 3000 40 3000',
    f'place jigsaw {TOWER} minecraft:road_anchor 3 2000 400 2000',
    f'place jigsaw {TOWER} minecraft:road_anchor 3 2000 318 2000',
    f'place jigsaw {TOWER} minecraft:road_anchor 3 2000 -64 2000',
    *(f'place jigsaw {TOWER} minecraft:road_anchor 3 2000 {y} 2000' for y in (-100, -65, 319, 320)),
    'place jigsaw minecraft:no_such_pool minecraft:road_anchor 0 2000 40 2000',
    'place jigsaw minecraft:empty minecraft:bottom 3 2000 40 2000',
]


def pads(count: int, pitch: int, first: int):
    """The middle block of each pad's first chunk."""
    row = (SIDE * 16 - first + pitch - 1) // pitch
    for index in range(count):
        yield first + index % row * pitch + 8, first + index // row * pitch + 8


def fill_in(text: str, x: int, z: int) -> str:
    return text.format(x=x, z=z, x0=x - 8, z0=z - 8, x15=x + 7, z15=z + 7)


def answers(con: Console, commands: list[str]) -> list[str]:
    lines = con.run(commands, 60)
    return [re.sub(r'^\[?.*?(INFO|ERROR|WARN)\]? ?', r'\1 ', line).strip() for line in lines if line.strip()]


def column(db: dict[bytes, bytes], cx: int, cz: int) -> dict[int, dict]:
    out = {}
    for y in range(-4, 20):
        value = db.get(struct.pack('<ii', cx, cz) + bytes([0x2F, y & 0xFF]))
        if value:
            layers = subchunk(value)
            if layers:
                out[y] = layers[0]
    return out


FLAT = {-64: 'bedrock', -63: 'dirt', -62: 'dirt', -61: 'grass_block'}


def changes(db: dict[bytes, bytes], x: int, z: int, reach: int) -> dict:
    """What differs from the flat ground within `reach` chunks of the chunk of (x, z)."""
    kinds, box, cells = Counter(), None, []
    for cx in range((x >> 4) - reach, (x >> 4) + reach + 1):
        for cz in range((z >> 4) - reach, (z >> 4) + reach + 1):
            for sy, layer in column(db, cx, cz).items():
                names = [name.removeprefix('minecraft:') for name, _ in layer['palette']]
                if len(names) == 1 and names[0] == 'air' and sy != -4:
                    continue
                for at, index in enumerate(layer['indices']):
                    y = sy * 16 + (at & 15)
                    if names[index] == FLAT.get(y, 'air'):
                        continue
                    here = (cx * 16 + (at >> 8), y, cz * 16 + (at >> 4 & 15))
                    kinds[names[index]] += 1
                    if names[index] not in ('stone', 'chest'):
                        cells.append([here[0] - x, y, here[2] - z, names[index]])
                    box = [list(map(min, box[0], here)), list(map(max, box[1], here))] if box else [list(here)] * 2
    if box:
        box = [[a - b for a, b in zip(corner, (x, 0, z))] for corner in box]
    return {'box': box, 'blocks': dict(kinds.most_common())} | ({'cells': cells} if len(cells) < 700 else {})


RUNS = {
    'small': (SMALL, [], 48, 16, 1),
    'large': (LARGE, STRUCTURE_ANSWERS, 160, 64, 4),
    'pools': (POOLS, POOL_ANSWERS, 160, 64, 4),
}


def run(out: Path, name: str, seed: str) -> None:
    cases, more, pitch, first, reach = RUNS[name]
    level = f'place-{name}-{seed}'
    world = bds_runtime.SERVER / 'worlds' / level
    if world.exists():
        shutil.rmtree(world)
    result = {}
    spots = list(pads(len(cases), pitch, first))
    with start(level, out / f'{name}-{seed}.log', level_type='FLAT', level_seed=seed) as bds:
        con = Console(bds, (0, 200, 0))
        for rule in ('randomtickspeed 0', 'domobspawning false', 'dotiletick false'):
            con.ask(f'gamerule {rule}', r'Game rule|ERROR|rror')
        for i in range(9):
            x, z = i % 3 * 160, i // 3 * 160
            con.ask(f'tickingarea add {x} 0 {z} {x + 159} 0 {z + 159} a{i} true', r'ticking areas in use|ERROR|rror')
        con.wait_loaded({(0, x, z) for x in range(0, SIDE, 1) for z in (0, 9, 19, 29)} | {(0, 9, 9), (0, 29, 29)})
        for (case, before, command), (x, z) in zip(cases, spots):
            if before:
                answers(con, [fill_in(line, x, z) for line in before])
            line = fill_in(command, x, z)
            result[case] = {'command': line, 'at': [x, z], 'answer': answers(con, [line])}
            print(case, '->', result[case]['answer'], flush=True)
        if name == 'large':
            line = 'place structure minecraft:abandoned_camp_forest 2008 40 2008 true'
            result['where nothing is loaded'] = {'command': line, 'at': [2008, 2008], 'answer': answers(con, [line])}
            con.ask('tickingarea add 1920 0 1920 2079 0 2079 later true', r'ticking areas in use|ERROR|rror')
            con.wait_loaded({(0, x, z) for x in range(120, 130) for z in range(120, 130)})
        for command in more:
            line = fill_in(command, 40, 40)
            result[line] = {'answer': answers(con, [line])}
            print(line, '->', result[line]['answer'], flush=True)
    db = leveldb_read.read_db(world / 'db')
    for (case, *_), (x, z) in zip(cases, spots):
        result[case] |= changes(db, x, z, reach)
    if name == 'large':
        result['where nothing is loaded'] |= changes(db, 2008, 2008, 4)
    (out / f'{name}-{seed}.json').write_text(json.dumps(result, indent=1) + '\n', encoding='utf-8', newline='\n')


def fixture(out: Path) -> None:
    result = {'source': 'BDS 1.26.51, tools/bds-sweep/place.py: new flat worlds, seed 12345'}
    for name in RUNS:
        cases = json.loads((out / f'{name}-12345.json').read_text(encoding='utf-8'))
        result[name] = []
        for case, found in cases.items():
            records = [dict(zip(('level', 'text'), line.split(' ', 1))) for line in found['answer']]
            row = {'case': case, 'command': found.get('command', case), 'records': records}
            if found.get('box'):
                row |= {'box': found['box'], 'blocks': found['blocks']}
            result[name].append(row)
    rows = [f'{json.dumps(name)}: ' + (json.dumps(rows) if isinstance(rows, str) else
            '[\n' + ',\n'.join('  ' + json.dumps(row) for row in rows) + '\n]') for name, rows in result.items()]
    FIXTURE.write_text('{\n' + ',\n'.join(rows) + '\n}\n', encoding='utf-8', newline='\n')


def main() -> int:
    out = Path(sys.argv[1])
    if sys.argv[2:] == ['fixture']:
        fixture(out)
        return 0
    out.mkdir(parents=True, exist_ok=True)
    for asked in sys.argv[2:] or RUNS:
        name, _, seed = asked.partition(':')
        run(out, name, seed or '12345')
    return 0


if __name__ == '__main__':
    sys.exit(main())
