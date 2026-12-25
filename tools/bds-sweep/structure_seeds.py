"""Does BDS add structures of its own seed to chunks another generator made, and does a record with a box inside out keep it from that?

    python tools/bds-sweep/structure_seeds.py [--out FILE] [KIND ...]

Four starts of BDS: `/locate` tells where the OTHER seed has each kind; a world of the FIRST seed generates those places; with the server down every
second chunk without a record gets one that names a fortress and has a box that is inside out (`structure_record.py`, `INSIDE_OUT`), and
`level.dat` gets the other seed; BDS plays the world twice more. A layer of blocks high up makes it save every chunk each time.
"""

from __future__ import annotations

import argparse
import collections
import json
import shutil
import struct
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE / 'technical' / 'scenarios')]
import bds_runtime  # noqa: E402
import leveldb_append  # noqa: E402
import leveldb_read  # noqa: E402
import structure_record  # noqa: E402
import structure_records as records  # noqa: E402

LEVEL = 'bds-sweep-structure-seeds'
FIRST, OTHER = structure_record.SEED, structure_record.OTHER_SEED
KINDS = {'overworld': ['monument', 'pillager_outpost', 'trail_ruins', 'trial_chambers', 'swamp_hut', 'abandoned_camp_savanna', 'abandoned_camp_forest', 'abandoned_camp_taiga'], 'nether': ['fortress']}
RADIUS = 4


def key(dimension: int, x: int, z: int) -> bytes:
    return struct.pack('<ii', x, z) + (struct.pack('<i', dimension) if dimension else b'') + bytes([records.TAG])


def saved(db: dict, dimension: int) -> set[tuple[int, int]]:
    """The chunks of a dimension that have blocks."""
    size = 14 if dimension else 10
    return {struct.unpack_from('<ii', one) for one in db if len(one) == size and one[size - 2] == 0x2F and (not dimension or one[8:12] == struct.pack('<i', dimension))}


def visit(bds: bds_runtime.Bds, places: dict, block: str) -> None:
    """Loads the chunks around every place and changes each of them."""
    for n, (name, (x, z)) in enumerate(places.items()):
        inside = f'execute in {name.split("/")[0]} run '
        bds.command(f'{inside}tickingarea add circle {x} 64 {z} {RADIUS} s{n} true')
        time.sleep(7)
        y = 250 if name.startswith('overworld') else 126
        low, high = ((x >> 4) - 3) * 16, ((x >> 4) + 4) * 16 - 1
        bds.command(f'{inside}fill {low} {y} {((z >> 4) - 3) * 16} {high} {y} {((z >> 4) + 4) * 16 - 1} {block}')
        time.sleep(1)
        bds.command(f'{inside}tickingarea remove s{n}')
    time.sleep(2)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('kinds', nargs='*')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    out = bds_runtime.RUNTIME / 'captures' / f'structure-seeds-{time.strftime("%Y%m%dT%H%M%S")}'
    out.mkdir(parents=True)

    def start(seed: int, name: str) -> bds_runtime.Bds:
        return bds_runtime.Bds(bds_runtime.base_properties(LEVEL, level_type='DEFAULT', level_seed=str(seed)), out / f'{name}.log', endstone=False)

    try:
        shutil.rmtree(world, ignore_errors=True)
        places = {}
        with start(OTHER, 'locate') as bds:
            for dimension, kinds in KINDS.items():
                for kind in kinds:
                    if args.kinds and kind not in args.kinds:
                        continue
                    if place := records.find(bds, dimension, kind)[0]:
                        places[f'{dimension}/{kind}'] = place
        shutil.rmtree(world)
        with start(FIRST, 'made') as bds:
            visit(bds, places, 'glass')
        db = leveldb_read.read_db(world / 'db')
        given: dict[bytes, tuple[str, str]] = {}
        for name, (x, z) in places.items():
            dimension = records.NUMBER[name.split('/')[0]]
            for cx, cz in saved(db, dimension):
                one = key(dimension, cx, cz)
                # Those the layer of blocks reaches.
                if -3 <= cx - (x >> 4) <= 3 and -3 <= cz - (z >> 4) <= 3 and one not in db:
                    given.setdefault(one, (name, 'inside out' if (cx + cz) % 2 else 'nothing'))
        leveldb_append.write(world / 'db', {one: structure_record.INSIDE_OUT for one, (_, what) in given.items() if what == 'inside out'})
        level, name_of = (world / 'level.dat').read_bytes(), b'\x04\x0a\x00RandomSeed'
        at = level.index(name_of) + len(name_of)
        assert struct.unpack_from('<q', level, at)[0] == FIRST
        (world / 'level.dat').write_bytes(level[:at] + struct.pack('<q', OTHER) + level[at + 8:])
        table: dict[str, dict] = {name: {'at': list(place)} for name, place in places.items()}
        for session, block in ((1, 'stone'), (2, 'glass')):
            with start(OTHER, f'played-{session}') as bds:
                visit(bds, places, block)
            db = leveldb_read.read_db(world / 'db')
            for name in places:
                counts: dict[str, collections.Counter] = {'nothing': collections.Counter(), 'inside out': collections.Counter()}
                for one, (where, what) in given.items():
                    if where != name:
                        continue
                    now = db.get(one)
                    counts[what]['as given' if now == (structure_record.INSIDE_OUT if what == 'inside out' else None) else
                                 'nothing' if now is None else ', '.join(sorted({text.decode() for text in records.re.findall(rb'minecraft:[a-z_]+', now)}))] += 1
                table[name][f'after {session}'] = {what: dict(some) for what, some in counts.items()}
                print(name, places[name], 'after', session, table[name][f'after {session}'], flush=True)
    finally:
        shutil.rmtree(world, ignore_errors=True)
    lines = ',\n'.join(f'  {json.dumps(name)}: {json.dumps(row)}' for name, row in table.items())
    text = f'{{\n "source": "BDS 1.26.51, tools/bds-sweep/structure_seeds.py: chunks of seed {FIRST} opened under seed {OTHER}",\n "places": {{\n{lines}\n }}\n}}\n'
    (args.out or out / 'seeds.json').write_text(text, encoding='utf-8', newline='\n')
    print('output', args.out or out / 'seeds.json')


if __name__ == '__main__':
    main()
