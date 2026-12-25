"""Counts of what BDS spawns by itself in the Nether, from a run of
`dimensions.py spawning` and the untouched terrain of `dimensions.py terrain`:

    python tools/bds-sweep/spawning_fixture.py SPAWNING_CAPTURE TERRAIN_CAPTURE

writes `crates/unastar/src/entity/spawning/testdata/bds-nether-spawns.json`. An
actor counts once, at its first `AddActor` to one of the five players, by the
biome of that column (columns outside the saved terrain are left out). Two
stretches: `left_alone`, the first minutes with nothing removed, and `removed`,
the 17 s pieces between removals, without magma cubes: a killed one splits a
second later, and the last halves came after the last kill. `groups`: how many of one kind appeared
within 70 ms and 14 blocks of the first. `distance`: horizontal, from the
player that saw it, the least and the greatest; an enderman may have teleported
before.
"""

from __future__ import annotations

import collections
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dimensions  # noqa: E402
import saved_world  # noqa: E402

OUT = (Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'src' / 'entity' / 'spawning' / 'testdata'
       / 'bds-nether-spawns.json')
BIOMES = {8: 'hell', 178: 'soulsand_valley', 179: 'crimson_forest', 180: 'warped_forest', 181: 'basalt_deltas'}
STRETCH = {'left-alone': 'left_alone', 'spawn': 'removed'}
PLACE = re.compile(r'position: Vec3 \{ x: ([^,]+), y: ([^,]+), z: ([^ ]+) \}')


def main() -> int:
    capture, terrain = map(Path, sys.argv[1:3])
    world = saved_world.SavedWorld(terrain / 'world')

    def biome(x: float, z: float) -> str | None:
        x, z = int(x // 1), int(z // 1)
        sections = world.biomes(1, x >> 4, z >> 4)
        return BIOMES[sections[0][(x & 15) << 8 | (z & 15) << 4]] if sections else None

    seen: set[str] = set()
    counts = {stretch: collections.defaultdict(collections.Counter) for stretch in STRETCH.values()}
    seconds: collections.Counter[str] = collections.Counter()
    distance: dict[str, list[float]] = {}
    groups: dict[str, list[list]] = collections.defaultdict(list)
    for number, (name, (px, _, pz)) in enumerate(dimensions.WATCHTOWERS.items()):
        mark, start = None, 0
        for _, ms, _, packet, fields in dimensions.packets(capture / name, '--name', 'Text,AddActor'):
            if packet == 'Text':
                if match := dimensions.MARK.search(fields):
                    if number == 0 and mark in STRETCH:
                        seconds[STRETCH[mark]] += (ms - start) / 1000
                    mark, start = match[1], ms
                continue
            unique = re.search(r'actor_unique_id: (-?\d+)', fields)[1]
            if mark not in STRETCH or unique in seen:
                continue
            seen.add(unique)
            kind = re.search(r'actor_type: "minecraft:([^"]+)"', fields)[1]
            if kind == 'magma_cube' and mark == 'spawn':
                continue
            x, _, z = (float(v) for v in PLACE.search(fields).groups())
            if (where := biome(x, z)) is None:
                continue
            counts[STRETCH[mark]][where][kind] += 1
            far = ((x - px) ** 2 + (z - pz) ** 2) ** 0.5
            low, high = distance.get(kind, (far, far))
            distance[kind] = [min(low, far), max(high, far)]
            for group in groups[kind]:
                at, gx, gz, who, _ = group
                if who == name and 0 <= ms - at < 70 and abs(gx - x) < 14 and abs(gz - z) < 14:
                    group[4] += 1
                    break
            else:
                groups[kind].append([ms, x, z, name, 1])
    fixture = {
        'source': 'BDS 1.26.51, tools/bds-sweep/dimensions.py spawning: normal difficulty, a creative player in a glass cell in each biome',
        'players': {name: list(place) for name, place in dimensions.WATCHTOWERS.items()},
        'seconds': {stretch: round(value) for stretch, value in seconds.items()},
        **{stretch: {where: dict(kinds.most_common()) for where, kinds in sorted(found.items())} for stretch, found in counts.items()},
        'groups': {kind: dict(sorted(collections.Counter(str(group[4]) for group in found).items(), key=lambda item: int(item[0])))
                   for kind, found in sorted(groups.items())},
        'distance': {kind: [round(v, 1) for v in ends] for kind, ends in sorted(distance.items())},
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text('{\n' + ',\n'.join(f'{json.dumps(k)}: {json.dumps(v)}' for k, v in fixture.items()) + '\n}\n', encoding='utf-8', newline='\n')
    print(OUT.read_text(encoding='utf-8'))
    return 0


if __name__ == '__main__':
    sys.exit(main())
