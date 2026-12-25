"""Who lives in the villages BDS generates: the actors and beds of each one, as BDS saves them before a player ever comes near.

    python tools/bds-sweep/village_natives.py [--seed 12345] [--out FILE]
    python tools/bds-sweep/village_natives.py --commit FILE ...     writes crates/unastar-data/data/measured/technical/village_natives.json

`/locate` finds the villages around seventeen places, a ticking area makes each of them, and the saved world is read after the stop. No player is there, so nothing spawns by
itself meanwhile, so what is there came with the village (or, animals above all, with the chunks).
"""

from __future__ import annotations

import argparse
import collections
import json
import shutil
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import structure_records as records  # noqa: E402

LEVEL = 'bds-sweep-village-natives'
AT = r'is at block (-?\d+), \(?[^,]*\)?, (-?\d+)|No valid structure'
BLOCK_ENTITIES = 0x31
FAR = 80
MOST = 10


def compounds(data: bytes) -> list[dict]:
    return [le_nbt.plain(tag) for _, tag in le_nbt.read_all(data)] if data else []


def commit(files: list[Path]) -> None:
    import backlog_tables
    found = [json.loads(file.read_text(encoding='utf-8')) for file in files]
    whole = {name: value for name, value in found[0]['one villager'].items() if name != 'internalComponents'}
    text = '{\n' + ',\n'.join(f' "seed {one["seed"]}": [\n' + ',\n'.join('  ' + json.dumps(village) for village in one['villages']) + '\n ]' for one in found) + ',\n "one villager": ' + json.dumps(whole) + '\n}\n'
    backlog_tables.commit('technical_village_natives', 'technical/village_natives.json', text, sum(len(one['villages']) for one in found), files,
                          'tools/bds-sweep/village_natives.py: ten generated villages a seed, each made by a ticking area of four chunks around it without a player ever near: its beds and bells within 80 blocks, '
                          'who lives there, and one villager as it was saved. A village larger than the area has beds whose villagers were not made')
    print(len(text) // 1024, 'KB')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--seed', default='12345')
    parser.add_argument('--out', type=Path)
    parser.add_argument('--commit', type=Path, nargs='+')
    args = parser.parse_args()
    if args.commit:
        commit(args.commit)
        return
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    out = bds_runtime.RUNTIME / 'captures' / f'village-natives-{time.strftime("%Y%m%dT%H%M%S")}'
    out.mkdir(parents=True)
    shutil.rmtree(world, ignore_errors=True)
    try:
        places: list[tuple[int, int]] = []
        with bds_runtime.Bds(bds_runtime.base_properties(LEVEL, level_type='DEFAULT', level_seed=args.seed), out / 'bds.log', endstone=False) as bds:
            for rule in ('dodaylightcycle false', 'randomtickspeed 0'):
                bds.command(f'gamerule {rule}')
            for x, z in records.FROM:
                found = records.ask(bds, f'execute in overworld positioned {x} 64 {z} run locate structure village', AT)
                if found[1] is not None and all(abs(int(found[1]) - a) + abs(int(found[2]) - b) > 2 * FAR for a, b in places):
                    places.append((int(found[1]), int(found[2])))
            del places[MOST:]
            for n, (x, z) in enumerate(places):
                bds.command(f'tickingarea add circle {x} 64 {z} 4 v{n} true')
                time.sleep(9)
                bds.command(f'tickingarea remove v{n}')
            time.sleep(3)
        db = leveldb_read.read_db(world / 'db')
        actors = [one for key, value in db.items() if key.startswith(b'actorprefix') for one in compounds(value)]
        blocks = [one for key, value in db.items() if len(key) == 9 and key[8] == BLOCK_ENTITIES for one in compounds(value)]
        table = []
        for x, z in places:
            near = lambda a, b: abs(a - x) <= FAR and abs(b - z) <= FAR  # noqa: E731, B023
            here = [one for one in actors if near(one['Pos'][0], one['Pos'][2])]
            people = [one for one in here if one['identifier'] in ('minecraft:villager_v2', 'minecraft:zombie_villager_v2')]
            table.append({
                'at': [x, z],
                'beds': sum(one.get('id') == 'Bed' and near(one['x'], one['z']) for one in blocks) / 2,
                'bells': sum(one.get('id') == 'Bell' and near(one['x'], one['z']) for one in blocks),
                'actors': dict(sorted(collections.Counter(one['identifier'].removeprefix('minecraft:') for one in here).items())),
                'villagers, by variant, skin, child': sorted([one.get('Variant'), one.get('MarkVariant'), one.get('IsBaby')] for one in people),
                'cats, by variant': sorted(one.get('Variant') for one in here if one['identifier'] == 'minecraft:cat'),
            })
            print(json.dumps(table[-1])[:400], flush=True)
        # One villager whole, to see what else is saved.
        whole = next((one for one in actors if one['identifier'] == 'minecraft:villager_v2'), None)
    finally:
        shutil.rmtree(world, ignore_errors=True)
    text = '{\n "seed": ' + json.dumps(args.seed) + ',\n "villages": [\n' + ',\n'.join('  ' + json.dumps(one) for one in table) + '\n ],\n "one villager": ' + json.dumps(whole) + '\n}\n'
    (args.out or out / 'natives.json').write_text(text, encoding='utf-8', newline='\n')
    print('output', args.out or out / 'natives.json')


if __name__ == '__main__':
    main()
