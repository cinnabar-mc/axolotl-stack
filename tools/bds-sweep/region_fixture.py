#!/usr/bin/env python3
"""Generated chunks of a saved BDS world as a fixture for the generators:

    region_fixture.py WORLD DIMENSION OUT --seed 12345 --area NAME:X0,Z0,X1,Z1 [--area ...]
                      [--without FIXTURE] [--holding TEXT] [--source TEXT] [--note TEXT]

DIMENSION is `nether` or `the_end`, an area a rectangle of chunks, both ends in;
`--without` leaves out the chunks another fixture already holds, `--holding` those
without a block whose name has TEXT in it. The file:

* `palette`: block states as `name|key=<b|i|s>value,...`, keys sorted;
* `chunks`: `x`, `z` and `blocks`, base64 of the zlib stream of one palette
  index per block (a byte, or two little-endian with `wide`), ordered x, then
  z, then y from the bottom, `height` blocks per column; `block_entities`, where
  a chunk has any, as BDS saved them;
* `biomes`: per chunk, base64 of the zlib stream of one index into `biome_ids`
  per block column, x then z. BDS stores the same biome at every height here
  (checked), but not per 4 x 4 blocks: the borders are ragged to the block.
"""

from __future__ import annotations

import argparse
import base64
import json
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import saved_world  # noqa: E402
import subchunk_fixture  # noqa: E402

DIMENSIONS = {'nether': 1, 'the_end': 2}
Area = tuple[int, int, int, int]


def packed(data: bytes) -> str:
    return base64.b64encode(zlib.compress(data, 9)).decode()


def chunk_cells(world: saved_world.SavedWorld, dimension: int, cx: int, cz: int, palette: dict[str, int]) -> list[int]:
    """One palette index per block, x then z then y; new states join the palette
    in the order they are met."""
    height = saved_world.HEIGHT[dimension]
    if any(len(world.layers(dimension, cx, cz, cy)) > 1 for cy in range(height // 16)):
        raise ValueError(f'chunk {cx},{cz} has a second block layer')
    return [palette.setdefault(subchunk_fixture.cell(world.block(dimension, cx * 16 + x, y, cz * 16 + z)), len(palette))
            for x in range(16) for z in range(16) for y in range(height)]


def holds(world: saved_world.SavedWorld, dimension: int, cx: int, cz: int, text: str) -> bool:
    """Whether a chunk has a block with this in its name (every chunk for '')."""
    for cy in range(saved_world.HEIGHT[dimension] // 16 if text else 0):
        for palette, indices in world.layers(dimension, cx, cz, cy)[:1]:
            wanted = {i for i, block in enumerate(palette) if text in block[0]}
            if wanted and any(index in wanted for index in indices):
                return True
    return not text


def export(world: saved_world.SavedWorld, name: str, areas: dict[str, Area], out: Path, *, seed: int | str, source: str,
           biome_areas: list[Area] | None = None, without: frozenset[tuple[int, int]] = frozenset(), holding: str = '',
           note: str | None = None) -> None:
    """Writes the fixture; `biome_areas` are the rectangles whose biomes are kept
    (the chunks' own when left out)."""
    dimension = DIMENSIONS[name]
    palette: dict[str, int] = {}
    kept = []
    for area, (x0, z0, x1, z1) in areas.items():
        kept += [(area, cx, cz, chunk_cells(world, dimension, cx, cz, palette))
                 for cx in range(x0, x1 + 1) for cz in range(z0, z1 + 1)
                 if (cx, cz) not in without and holds(world, dimension, cx, cz, holding)]
    wide = len(palette) > 256
    chunks = []
    for area, cx, cz, cells in kept:
        chunks.append({'area': area, 'x': cx, 'z': cz, 'blocks': packed(b''.join(c.to_bytes(2 if wide else 1, 'little') for c in cells))})
        if entities := world.block_actors(dimension, cx, cz):
            chunks[-1]['block_entities'] = sorted(entities, key=lambda entity: (entity['x'], entity['y'], entity['z']))
    if biome_areas is None:
        wanted = [(cx, cz) for _, cx, cz, _ in kept]
    else:
        wanted = [(cx, cz) for x0, z0, x1, z1 in biome_areas for cx in range(x0, x1 + 1) for cz in range(z0, z1 + 1)]
    biomes, biome_ids = [], []
    for cx, cz in wanted:
        sections = world.biomes(dimension, cx, cz)
        if sections is None:
            continue
        ids = [sections[0][x << 8 | z << 4] for x in range(16) for z in range(16)]
        if any(section[i] != ids[i >> 4] for section in sections for i in range(4096)):
            raise ValueError(f'{name} chunk {cx},{cz}: biomes differ with the height')
        biome_ids += [biome for biome in dict.fromkeys(ids) if biome not in biome_ids]
        biomes.append({'x': cx, 'z': cz, 'ids': packed(bytes(biome_ids.index(biome) for biome in ids))})
    fixture = {'source': source, **({'note': note} if note else {}), 'seed': seed, 'dimension': name, 'height': saved_world.HEIGHT[dimension],
               'wide': wide, 'palette': list(palette), 'chunks': chunks, 'biome_ids': biome_ids, 'biomes': biomes}
    lines = [f'{json.dumps(key)}: ' + (json.dumps(value) if key not in ('chunks', 'biomes') else
             '[\n' + ',\n'.join(json.dumps(item, separators=(',', ':')) for item in value) + '\n]')
             for key, value in fixture.items()]
    out.write_text('{\n' + ',\n'.join(lines) + '\n}\n', encoding='utf-8', newline='\n')
    entities = sum(len(chunk.get('block_entities', ())) for chunk in chunks)
    print(out.name, len(chunks), 'chunks', len(palette), 'states', entities, 'block entities', len(biomes), 'biome chunks',
          out.stat().st_size, 'bytes')


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('world', type=Path)
    parser.add_argument('dimension', choices=DIMENSIONS)
    parser.add_argument('out', type=Path)
    parser.add_argument('--seed', required=True)
    parser.add_argument('--area', action='append', required=True, help='NAME:X0,Z0,X1,Z1 in chunks')
    parser.add_argument('--without', type=Path, help='a fixture whose chunks are left out')
    parser.add_argument('--holding', default='', help='only chunks with a block of this name')
    parser.add_argument('--source', default='BDS 1.26.51, tools/bds-sweep/dimensions.py terrain')
    parser.add_argument('--note')
    args = parser.parse_args()
    areas = {name: tuple(map(int, corners.split(','))) for name, corners in (area.split(':') for area in args.area)}
    without = frozenset((chunk['x'], chunk['z']) for chunk in json.loads(args.without.read_text('utf-8'))['chunks']) if args.without else frozenset()
    seed = int(args.seed) if args.seed.lstrip('-').isdigit() else args.seed
    export(saved_world.SavedWorld(args.world), args.dimension, areas, args.out, seed=seed, source=args.source, without=without,
           holding=args.holding, note=args.note)
    return 0


if __name__ == '__main__':
    sys.exit(main())
