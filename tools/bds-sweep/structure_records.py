"""The records BDS 1.26.51 saves with a chunk for its structures (tag 119), kind by kind.

    python tools/bds-sweep/structure_records.py [--seed 12345] [--out FILE] [KIND ...]
    python tools/bds-sweep/structure_records.py fixture FILE ...

One start of BDS on a fresh world: the console asks `/locate structure` for each kind, a ticking area makes it generate the chunks around
the answer, and after the stop the records are read out of the saved world, raw. A kind none of whose chunks has a record is listed with
none, together with the blocks that show the structure really stands there.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import struct
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import leveldb_read  # noqa: E402

LEVEL, TAG = 'bds-sweep-structures', 119
RADIUS = 4
KINDS = {
    'overworld': ['village', 'monument', 'pillager_outpost', 'mansion', 'ruins', 'shipwreck', 'mineshaft', 'stronghold', 'ancient_city',
                  'trail_ruins', 'trial_chambers', 'buried_treasure', 'ruined_portal', 'swamp_hut', 'desert_pyramid', 'jungle_pyramid', 'igloo'],
    'nether': ['fortress', 'bastion_remnant', 'ruined_portal'],
    'the_end': ['end_city'],
}
# `/locate` knows these four as `temple`: it is asked from a biome that has only the one.
TEMPLES = {'swamp_hut': 'swampland', 'desert_pyramid': 'desert', 'jungle_pyramid': 'jungle', 'igloo': 'ice_plains'}
NUMBER = {'overworld': 0, 'nether': 1, 'the_end': 2}
# Where `/locate` is asked from, one after the other, until it finds one.
FROM = [(0, 0), *((x * reach, z * reach) for reach in (3000, 8000) for x, z in ((1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)))]
# What no terrain has: proof that the structure stands in the chunks read.
SIGNS = {'village': (b'minecraft:bell', b'minecraft:composter', b'minecraft:bed'), 'monument': (b'minecraft:prismarine', b'minecraft:sea_lantern'),
         'swamp_hut': (b'minecraft:cauldron', b'minecraft:crafting_table', b'minecraft:spruce_planks'), 'mansion': (b'minecraft:dark_oak_planks', b'minecraft:birch_planks'),
         'ruins': (b'minecraft:suspicious_', b'minecraft:chest', b'stone_bricks'), 'shipwreck': (b'_planks', b'minecraft:chest'), 'mineshaft': (b'minecraft:rail', b'minecraft:web'),
         'stronghold': (b'minecraft:end_portal_frame', b'minecraft:stone_bricks', b'minecraft:iron_bars'), 'ancient_city': (b'minecraft:reinforced_deepslate', b'minecraft:soul_lantern'),
         'desert_pyramid': (b'minecraft:tnt', b'minecraft:orange_terracotta'), 'jungle_pyramid': (b'minecraft:mossy_cobblestone', b'minecraft:trip_wire'),
         'igloo': (b'minecraft:snow', b'minecraft:white_carpet'), 'buried_treasure': (b'minecraft:chest',), 'ruined_portal': (b'minecraft:crying_obsidian',),
         'fortress': (b'minecraft:nether_brick',), 'bastion_remnant': (b'minecraft:gilded_blackstone', b'minecraft:polished_blackstone_bricks'), 'end_city': (b'minecraft:purpur_block',)}


def ask(bds: bds_runtime.Bds, line: str, answer: str, timeout: float = 60) -> re.Match:
    """A console command and its answer: only lines printed after it count."""
    while not bds.lines.empty():
        bds.history.append(bds.lines.get_nowait())
    seen, bds.history = bds.history, []
    try:
        bds.command(line)
        return bds.wait_for(answer, timeout)
    finally:
        bds.history = seen + bds.history


def find(bds: bds_runtime.Bds, dimension: str, kind: str, skip: int = 0) -> tuple[tuple[int, int] | None, str]:
    """Where `/locate` finds a kind, and its last words."""
    at = r'is at block (-?\d+), \(?[^,]*\)?, (-?\d+)'
    answer = ''
    for x, z in FROM[skip:]:
        if biome := TEMPLES.get(kind):
            there = ask(bds, f'execute in {dimension} positioned {x} 64 {z} run locate biome minecraft:{biome}', at + '|ould not find|Syntax error')
            answer = there[0]
            if there[1] is None:
                continue
            x, z = int(there[1]), int(there[2])
        found = ask(bds, f'execute in {dimension} positioned {x} 64 {z} run locate structure {"temple" if biome else kind}', at + '|No valid structure|Syntax error|ould not')
        answer = found[0]
        # A temple far from the biome asked for is another kind.
        if found[1] is not None and (not biome or max(abs(int(found[1]) - x), abs(int(found[2]) - z)) < 400):
            return (int(found[1]), int(found[2])), answer
        if 'Syntax' in answer:
            break
    return None, answer


def chunk_of(key: bytes) -> tuple[int, int, int] | None:
    """(dimension, x, z) of a key with this tag."""
    if len(key) == 9 and key[8] == TAG:
        return 0, *struct.unpack_from('<ii', key)
    if len(key) == 13 and key[12] == TAG:
        x, z, dimension = struct.unpack_from('<iii', key)
        return dimension, x, z
    return None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('kinds', nargs='*')
    parser.add_argument('--seed', type=int, default=12345)
    parser.add_argument('--skip', type=int, default=0, help='start with a later one of the places `/locate` is asked from')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    shutil.rmtree(world, ignore_errors=True)
    out = bds_runtime.RUNTIME / 'captures' / f'structure-records-{time.strftime("%Y%m%dT%H%M%S")}'
    out.mkdir(parents=True)
    places: dict[str, dict] = {}
    try:
        values = bds_runtime.base_properties(LEVEL, level_type='DEFAULT', level_seed=str(args.seed))
        with bds_runtime.Bds(values, out / 'bds.log', endstone=False) as bds:
            for dimension, kinds in KINDS.items():
                for kind in kinds:
                    if args.kinds and kind not in args.kinds:
                        continue
                    place, answer = find(bds, dimension, kind, args.skip)
                    if place is None:
                        places[f'{dimension}/{kind}'] = {'answer': answer}
                        continue
                    x, z = place
                    places[f'{dimension}/{kind}'] = {'at': [x, z]}
                    area = f's{len(places)}'
                    bds.command(f'execute in {dimension} run tickingarea add circle {x} 64 {z} {RADIUS} {area} true')
                    # Ten areas at most: each goes once its chunks are there.
                    time.sleep(6)
                    bds.command(f'execute in {dimension} run tickingarea remove {area}')
            time.sleep(3)
        db = leveldb_read.read_db(world / 'db')
        blocks = {}
        for name, place in places.items():
            if 'at' not in place:
                continue
            dimension, kind = name.split('/')
            near = {(NUMBER[dimension], (place['at'][0] >> 4) + dx, (place['at'][1] >> 4) + dz) for dx in range(-RADIUS, RADIUS + 1) for dz in range(-RADIUS, RADIUS + 1)}
            place['records'] = {f'{at[1]},{at[2]}': value.hex() for key, value in db.items() if (at := chunk_of(key)) in near}
            place['names'] = sorted({text.decode() for value in db_values(db, near) for text in re.findall(rb'minecraft:[a-z_]+', value)})
            size = 14 if NUMBER[dimension] else 10
            sub = {key: value for key, value in db.items() if len(key) == size and key[size - 2] == 0x2F and (size == 10 or key[8:12] == struct.pack('<i', NUMBER[dimension]))
                   and (NUMBER[dimension], *struct.unpack_from('<ii', key)) in near}
            place['chunks saved'] = len({key[:8] for key in sub})
            place['blocks seen'] = sorted(sign.decode() for sign in SIGNS.get(kind, ()) if any(sign in value for value in sub.values()))
            blocks[name] = len(place['records'])
            print(name, place['at'], len(place['records']), 'records in', place['chunks saved'], 'chunks', place['names'], place['blocks seen'])
    finally:
        shutil.rmtree(world, ignore_errors=True)
    text = json.dumps({'source': f'BDS 1.26.51, tools/bds-sweep/structure_records.py, seed {args.seed}', 'structures': places}, indent=1) + '\n'
    (args.out or out / 'records.json').write_text(text, encoding='utf-8', newline='\n')
    print('output', args.out or out / 'records.json')


def db_values(db: dict, near: set) -> list[bytes]:
    return [value for key, value in db.items() if chunk_of(key) in near]


def parts(record: bytes) -> dict:
    """A record taken apart: names, boxes `[id, least corner, greatest corner]`, `[box, name, whole]` of the packs' structures, `[box, name, kind, whole]` of those built in code."""
    at = 0

    def ints(count: int) -> list[int]:
        nonlocal at
        out = list(struct.unpack_from(f'<{count}i', record, at))
        at += 4 * count
        return out

    version, count = ints(2)
    names = {}
    for _ in range(count):
        number, = ints(1)
        length, = struct.unpack_from('<H', record, at)
        names[number] = record[at + 2:at + 2 + length].decode()
        at += 2 + length
    out = {'names': names, 'boxes': [ints(7) for _ in range(ints(1)[0])], 'packs': [ints(3) for _ in range(ints(1)[0])], 'code': [ints(4) for _ in range(ints(1)[0])]}
    if version != 1 or at != len(record):
        raise ValueError('another layout')
    return out


def fixture(files: list[Path], most: int = 4) -> None:
    """`structure_records.json`: up to `most` raw records of every kind found in the runs, the ones with most boxes first, and the kinds that had none."""
    import hashlib

    import summarize

    kinds: dict[str, dict] = {}
    for file in files:
        for name, place in json.loads(file.read_text(encoding='utf-8'))['structures'].items():
            if 'at' not in place:
                continue
            dimension, kind = name.split('/')
            # Another structure may reach into the same chunks.
            own = {at: record for at, record in place['records'].items() if f'minecraft:{kind}'.encode().hex() in record}
            row = kinds.setdefault(name, {'dimension': NUMBER[dimension], 'at': place['at'], 'chunks with it': f"{len(own)} of {place['chunks saved']} read", 'records': {}})
            row.setdefault('blocks seen', place['blocks seen'])
            if not row['records']:
                row['records'] = dict(sorted(own.items(), key=lambda one: -len(one[1]))[:most])
    lines = ',\n'.join(f'  {json.dumps(name)}: {json.dumps(row)}' for name, row in sorted(kinds.items(), key=lambda one: (not one[1]['records'], one[0])))
    text = f'{{\n "structures": {{\n{lines}\n }}\n}}\n'
    path = 'structure_records.json'
    (summarize.MEASURED / path).write_bytes(text.encode())
    summarize.update_manifest('structure_records', {
        'source': 'bds_sweep', 'bds_version': summarize.BDS_VERSION, 'harness': f'tools/bds-sweep (structure_records.py) at {summarize.harness_revision()}',
        'sweeps': [{'dir': file.stem, 'items': len(kinds)} for file in files], 'files': [{'path': path, 'rows': len(kinds), 'sha256': hashlib.sha256(text.encode()).hexdigest()}],
        'method': 'plain worlds of seed 12345: /locate of every kind, its chunks made by a ticking area, the records of tag 119 of the saved chunks as hex, by chunk',
    })
    for name, row in kinds.items():
        for record in list(row['records'].values())[:1]:
            print(name, row['chunks with it'], parts(bytes.fromhex(record)))
        if not row['records']:
            print(name, 'none,', row['chunks with it'], row['blocks seen'])


if __name__ == '__main__':
    if sys.argv[1:2] == ['fixture']:
        fixture([Path(one) for one in sys.argv[2:]])
    else:
        main()
