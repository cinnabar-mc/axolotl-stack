"""The Nether and the End BDS 1.26.51 generates at seed 12345, as a fixture for
the Bedrock-style generator:

    python tools/bds-sweep/dimensions.py terrain            # saves the world
    python tools/bds-sweep/terrain_fixture.py CAPTURE/world

writes `crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_{nether,end}.json`,
in the format of `region_fixture.py`, with the biomes of the whole saved region.

The world was made by ticking areas with nobody online, random ticks at 0 and
fire not ticking; lava may have flowed. Each saved chunk had its top layer set
to glass and back.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import region_fixture  # noqa: E402
import saved_world  # noqa: E402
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
    for name in ('nether', 'the_end'):
        region_fixture.export(world, name, KEEP[name], FIXTURES / f"bds_1_26_51_seed_{SEED}_{name.removeprefix('the_')}.json",
                              seed=SEED, source='BDS 1.26.51, tools/bds-sweep/dimensions.py terrain', biome_areas=TERRAIN[name])
    return 0


if __name__ == '__main__':
    sys.exit(main())
