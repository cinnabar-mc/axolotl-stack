"""What BDS's flat world is made of, read from a saved one (for `world/generator/flat.rs`).

    python tools/bds-sweep/flat_world.py WORLD [--without X,Z ...]            what its chunks and `level.dat` hold
    python tools/bds-sweep/flat_world.py WORLD [--without X,Z ...] --commit CAPTURES    the same as `measured/flat_world.json`

Every saved sub-chunk is read block by block: how many of each block a layer has, over all chunks but those named by `--without` (where the session built something).
CAPTURES is a folder of client logs (`technical.py`'s): where each client that joined a flat world was put, over many worlds and seeds.
"""

from __future__ import annotations

import argparse
import collections
import json
import re
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import level_data  # noqa: E402
import leveldb_read  # noqa: E402

SUB_CHUNK, DATA_3D = 47, 43
FIELDS = ('Generator', 'FlatWorldLayers', 'SpawnX', 'SpawnY', 'SpawnZ', 'BiomeOverride')


def storage(data: bytes, at: int, entry) -> tuple[list | None, int]:
    """The 4,096 values of one paletted storage in stored order (y fastest, then z, then x) and where the next one begins; None for `as the one below`."""
    bits = data[at] >> 1
    at += 1
    if bits == 127:
        return None, at
    words, per, size = (), 0, 1
    if bits:
        per = 32 // bits
        count = (4096 + per - 1) // per
        words = struct.unpack_from(f'<{count}I', data, at)
        at += 4 * count
        size = struct.unpack_from('<i', data, at)[0]
        at += 4
    palette = []
    for _ in range(size):
        value, at = entry(data, at)
        palette.append(value)
    return [palette[words[i // per] >> i % per * bits & (1 << bits) - 1] if bits else palette[0] for i in range(4096)], at


def block(data: bytes, at: int) -> tuple[str, int]:
    _, tag, end = le_nbt.read(data, at)
    return le_nbt.plain(tag)['name'].removeprefix('minecraft:'), end


def biome(data: bytes, at: int) -> tuple[int, int]:
    return struct.unpack_from('<i', data, at)[0], at + 4


def read(world: Path, without: set[tuple[int, int]]) -> dict:
    layers: dict[int, collections.Counter] = collections.defaultdict(collections.Counter)
    biomes, heights, chunks, sub_chunks = collections.Counter(), collections.Counter(), set(), collections.Counter()
    for key, value in leveldb_read.read_db(world / 'db').items():
        if len(key) not in (9, 10) or struct.unpack('<ii', key[:8]) in without:
            continue
        if key[8] == SUB_CHUNK and len(key) == 10:
            low = struct.unpack('b', key[9:])[0]
            sub_chunks[low] += 1
            cells, _ = storage(value, 3, block)
            for i, name in enumerate(cells):
                layers[16 * low + (i & 15)][name] += 1
        elif key[8] == DATA_3D and len(key) == 9:
            chunks.add(key[:8])
            heights.update(struct.unpack('<256h', value[:512]))
            at = 512
            while at < len(value):
                cells, at = storage(value, at, biome)
                biomes.update(cells or [])
    root = level_data.read_level_dat(world / 'level.dat')[1]
    return {
        'chunks': len(chunks), 'sub chunks saved, by their y': {str(y): count for y, count in sorted(sub_chunks.items())},
        'layers': {str(y): dict(names) for y, names in sorted(layers.items()) if set(names) != {'air'}},
        'biome ids': sorted(biomes), 'saved heights above the floor of the world': sorted(heights),
        'level.dat': {name: le_nbt.get(root, name)[1] for name in FIELDS},
    }


def joins(captures: Path) -> dict[str, int]:
    """Where the first respawn put each client, its feet, by how many joins; only worlds whose ground is a flat one's, and no second sessions, whose players come back to where they were."""
    places = collections.Counter()
    for log in captures.glob('*/*.log'):
        if '@2' in log.parent.name:
            continue
        if found := re.search(r'respawn position position=Vec3 \{ x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)', log.read_text(encoding='utf-8', errors='replace')):
            x, y, z = map(float, found.groups())
            if abs(y + 58.38) < 0.01:
                places[f'{x} {round(y - 1.62)} {z}'] += 1
    return dict(places.most_common())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('world', type=Path)
    parser.add_argument('--without', nargs='*', default=[])
    parser.add_argument('--commit', type=Path)
    args = parser.parse_args()
    table = read(args.world, {tuple(map(int, chunk.split(','))) for chunk in args.without})
    if args.commit:
        import backlog_tables
        table['joins'] = joins(args.commit)
        text = '{\n' + ',\n'.join(f' {json.dumps(name)}: {json.dumps(value)}' for name, value in table.items()) + '\n}\n'
        backlog_tables.commit('flat_world', 'flat_world.json', text, len(table), [args.world, args.commit],
                              'tools/bds-sweep/flat_world.py: a flat world of plain BDS (`level-type=FLAT`, nothing else set), every saved sub-chunk read block by block but one, in which a sheep had eaten a block of grass; '
                              '`joins`: where clients that joined fresh flat worlds of many seeds were put, their feet, by how many')
    print(json.dumps(table, indent=1))


if __name__ == '__main__':
    main()
