"""The End fight's fixed parts on BDS 1.26.51, as a fixture:

    python tools/bds-sweep/end_fixture.py END_CAPTURE CRYSTALS_CAPTURE PILLARS_CAPTURE...

from a run of `dimensions.py end` (seed 12345, its saved world and the
console log) and the saved worlds of `dimensions.py pillars` (named by
seed) writes `crates/unastar/tests/fixtures/bds_1_26_51_end_fight.json`:

* `pillars`: per seed, for the ten places in order, the y of the top obsidian
  and whether iron bars stand on it (read before a player was there);
* `crystals`: where the crystals stand, at the same seed, asked from the console in a run of `dimensions.py crystals`;
* `exit_portal`: the blocks other than air and end stone within 4 of x 0, z 0
  after the dragon died, as x, y, z, `name|states`;
* `record_hex`: the world database's `TheEnd` value then;
* `gateways`: the gateways' block actors then, the first one and its partner.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dimensions  # noqa: E402
import saved_world  # noqa: E402
import subchunk_fixture  # noqa: E402

OUT = Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'tests' / 'fixtures' / 'bds_1_26_51_end_fight.json'
PLACES = [(42, 0), (33, 24), (12, 39), (-12, 39), (-33, 24), (-42, 0), (-33, -24), (-12, -39), (12, -39), (33, -24)]


def pillars(world: saved_world.SavedWorld) -> list[list]:
    out = []
    for x, z in PLACES:
        top = max(y for y in range(60, 130) if world.name(2, x, y, z) == 'obsidian')
        bars = any(world.name(2, x + a, y, z + b) == 'iron_bars'
                   for a in range(-4, 5) for b in range(-4, 5) for y in range(top - 2, top + 5))
        out.append([top, bars])
    return out


def crystals(log: Path) -> list[list[float]]:
    """The answer to /querytarget @e[type=ender_crystal]: the first of the log
    that lists ten targets."""
    for answer in log.read_text(encoding='utf-8', errors='replace').split('Target data: ')[1:]:
        places = re.findall(r'"x" : ([^,]+),\s*"y" : ([^,]+),\s*"z" : (\S+)', answer.split('\n]', 1)[0])
        if len(places) == 10:
            return sorted([float(v) for v in place] for place in places)
    return []


def main() -> int:
    end, crystal_run, *others = map(Path, sys.argv[1:])
    world = saved_world.SavedWorld(end / 'world')
    portal = [[x, y, z, subchunk_fixture.cell(world.block(2, x, y, z))]
              for y in range(55, 80) for x in range(-4, 5) for z in range(-4, 5)
              if world.name(2, x, y, z) not in ('air', 'end_stone')]
    gateways = [{k: actor[k] for k in ('x', 'y', 'z', 'ExitPortal', 'Age')} for cx, cz in world.chunks(2)
                for actor in world.block_actors(2, cx, cz) if actor.get('id') == 'EndGateway']
    seeds = {}
    for path in others:
        name = re.search(r'pillars(-?\d+)-|terrain', path.name)
        seeds[name[1] or str(dimensions.SEED)] = pillars(saved_world.SavedWorld(path / 'world'))
    fixture = {'source': 'BDS 1.26.51, tools/bds-sweep/dimensions.py end, pillars and terrain', 'seed': dimensions.SEED,
               'pillar_places': PLACES, 'pillars': seeds, 'crystals': crystals(crystal_run / 'bds.log'),
               'exit_portal': portal, 'record_key': 'TheEnd', 'record_hex': world.db[b'TheEnd'].hex(), 'gateways': gateways}
    lines = [f'{json.dumps(key)}: {json.dumps(value)}' for key, value in fixture.items()]
    OUT.write_text('{\n' + ',\n'.join(lines) + '\n}\n', encoding='utf-8', newline='\n')
    print(OUT.name, OUT.stat().st_size, 'bytes', {k: len(v) for k, v in fixture.items() if isinstance(v, (list, dict))})
    return 0


if __name__ == '__main__':
    sys.exit(main())
