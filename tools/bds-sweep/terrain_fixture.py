"""The Nether and the End BDS 1.26.51 generates at seed 12345, as a fixture for
the Bedrock-style generator:

    python tools/bds-sweep/dimensions.py terrain            # saves the world
    python tools/bds-sweep/terrain_fixture.py CAPTURE/world

writes `crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_{nether,end}.json`:

* `palette`: block states as `name|key=<b|i|s>value,...`, keys sorted;
* `chunks`: `x`, `z` and `blocks`, base64 of the zlib stream of one palette
  index per block (a byte, or two little-endian with `wide`), ordered x, then
  z, then y from the bottom, `height` blocks per column;
* `biomes`: per chunk of the whole saved region, base64 of the zlib stream of
  one index into `biome_ids` per block column, x then z. BDS stores the same
  biome at every height here (checked), but not per 4 x 4 blocks: the borders
  are ragged to the block.

The world was made by ticking areas with nobody online, random ticks at 0 and
fire not ticking; lava may have flowed. Each saved chunk had its top layer set
to glass and back.
"""

from __future__ import annotations

import base64
import json
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import saved_world  # noqa: E402
import subchunk_fixture  # noqa: E402
from dimensions import SEED, TERRAIN  # noqa: E402

FIXTURES = Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'tests' / 'fixtures'
# Chunk rectangles kept with all their blocks.
KEEP = {
    'nether': {'crimson_forest': (-8, -8, -4, -5), 'hell': (-1, -5, 3, -2), 'soulsand_valley': (-7, 0, -3, 3),
               'basalt_deltas': (2, 1, 6, 4), 'warped_forest': (40, 41, 43, 45)},
    'the_end': {'island': (-4, -4, 3, 3), 'rim': (-1, 4, 2, 7), 'outer': (66, 0, 70, 3)},
}


def main() -> int:
    world = saved_world.SavedWorld(sys.argv[1])
    for name, dimension in (('nether', 1), ('the_end', 2)):
        height = saved_world.HEIGHT[dimension]
        palette: dict[str, int] = {}
        kept = []
        for area, (x0, z0, x1, z1) in KEEP[name].items():
            for cx in range(x0, x1 + 1):
                for cz in range(z0, z1 + 1):
                    if any(len(world.layers(dimension, cx, cz, cy)) > 1 for cy in range(height // 16)):
                        raise ValueError(f'{name} chunk {cx},{cz} has a second block layer')
                    cells = [palette.setdefault(subchunk_fixture.cell(world.block(dimension, cx * 16 + x, y, cz * 16 + z)),
                                                len(palette))
                             for x in range(16) for z in range(16) for y in range(height)]
                    kept.append((area, cx, cz, cells))
        wide = len(palette) > 256
        chunks = [{'area': area, 'x': cx, 'z': cz, 'blocks': base64.b64encode(zlib.compress(
            b''.join(c.to_bytes(2 if wide else 1, 'little') for c in cells), 9)).decode()}
            for area, cx, cz, cells in kept]
        biomes, biome_ids = [], []
        for x0, z0, x1, z1 in TERRAIN[name]:
            for cx in range(x0, x1 + 1):
                for cz in range(z0, z1 + 1):
                    sections = world.biomes(dimension, cx, cz)
                    if sections is None:
                        continue
                    ids = [sections[0][x << 8 | z << 4] for x in range(16) for z in range(16)]
                    if any(section[i] != ids[i >> 4] for section in sections for i in range(4096)):
                        raise ValueError(f'{name} chunk {cx},{cz}: biomes differ with the height')
                    biome_ids += [biome for biome in dict.fromkeys(ids) if biome not in biome_ids]
                    biomes.append({'x': cx, 'z': cz, 'ids': base64.b64encode(
                        zlib.compress(bytes(biome_ids.index(biome) for biome in ids), 9)).decode()})
        fixture = {'source': 'BDS 1.26.51, tools/bds-sweep/dimensions.py terrain', 'seed': SEED, 'dimension': name,
                   'height': height, 'wide': wide, 'palette': list(palette), 'chunks': chunks, 'biome_ids': biome_ids, 'biomes': biomes}
        out = FIXTURES / f"bds_1_26_51_seed_{SEED}_{name.removeprefix('the_')}.json"
        lines = [f'{json.dumps(key)}: ' + (json.dumps(value) if key not in ('chunks', 'biomes') else
                 '[\n' + ',\n'.join(json.dumps(item, separators=(',', ':')) for item in value) + '\n]')
                 for key, value in fixture.items()]
        out.write_text('{\n' + ',\n'.join(lines) + '\n}\n', encoding='utf-8', newline='\n')
        print(out.name, len(chunks), 'chunks', len(palette), 'states', len(biomes), 'biome chunks', out.stat().st_size, 'bytes')
    return 0


if __name__ == '__main__':
    sys.exit(main())
