"""What redstone dust, repeaters, comparators, scaffolding, fire and chorus plants show of their neighbours.

    BDS_RUNTIME=... BDS_PORT=... BDS_VERSION=1.26.71 python tools/bds-sweep/connections.py OUT.json [--runs 2]

Their states tell it since 1.26.60. Every case is built with `/setblock` from the console on a fresh flat
world, in a place of its own; its second step changes a neighbour two seconds later. Then BDS stops, and the
states are read from the world it saved. Only what every run answers alike is written.

With `--client bds-sweep-client.exe` a player clicks the blocks into place instead (`CLICKED`), standing two
blocks south of them and looking north.

A case is a list of steps, a step a list of `(dx, dy, dz, block)`. North is -z, east +x.
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import saved_world  # noqa: E402

GROUND = -60
LEVEL = 'connections'
DUST = 'redstone_wire'


def facing(block: str, side: str) -> str:
    return f'{block} ["minecraft:cardinal_direction"="{side}"]'


CASES: dict[str, list[list[tuple[int, int, int, str]]]] = {
    # Dust.
    'dust alone': [[(0, 0, 0, DUST)]],
    'dust, dust east': [[(0, 0, 0, DUST), (1, 0, 0, DUST)]],
    'dust, dust north': [[(0, 0, 0, DUST), (0, 0, -1, DUST)]],
    'dust corner east and south': [[(0, 0, 0, DUST), (1, 0, 0, DUST), (0, 0, 1, DUST)]],
    'dust three sides': [[(0, 0, 0, DUST), (1, 0, 0, DUST), (-1, 0, 0, DUST), (0, 0, 1, DUST)]],
    'dust cross': [[(0, 0, 0, DUST), (1, 0, 0, DUST), (-1, 0, 0, DUST), (0, 0, 1, DUST), (0, 0, -1, DUST)]],
    'dust, dust east then gone': [[(0, 0, 0, DUST), (1, 0, 0, DUST)], [(1, 0, 0, 'air')]],
    'dust, dust east then stone': [[(0, 0, 0, DUST), (1, 0, 0, DUST)], [(1, 0, 0, 'stone')]],
    'dust alone then dust east': [[(0, 0, 0, DUST)], [(1, 0, 0, DUST)]],
    'dust, dust up on stone east': [[(1, 0, 0, 'stone'), (0, 0, 0, DUST), (1, 1, 0, DUST)]],
    'dust, dust up on stone east then roofed': [[(1, 0, 0, 'stone'), (0, 0, 0, DUST), (1, 1, 0, DUST)], [(0, 1, 0, 'stone')]],
    'dust, dust up on stone east then dust gone': [[(1, 0, 0, 'stone'), (0, 0, 0, DUST), (1, 1, 0, DUST)], [(1, 1, 0, 'air')]],
    'dust, dust up on glass east': [[(1, 0, 0, 'glass'), (0, 0, 0, DUST), (1, 1, 0, DUST)]],
    'dust, dust up on glowstone east': [[(1, 0, 0, 'glowstone'), (0, 0, 0, DUST), (1, 1, 0, DUST)]],
    'dust alone then stone east': [[(0, 0, 0, DUST)], [(1, 0, 0, 'stone')]],
    'dust, dust east then stone north': [[(0, 0, 0, DUST), (1, 0, 0, DUST)], [(0, 0, -1, 'stone')]],
    'dust, dust up on stone east then stone beside the upper': [[(1, 0, 0, 'stone'), (0, 0, 0, DUST), (1, 1, 0, DUST)], [(2, 1, 0, 'stone')]],
    'dust, dust up on stone east, the upper first': [[(1, 0, 0, 'stone'), (1, 1, 0, DUST), (0, 0, 0, DUST)]],
    'dust, dust up on stone east, the upper first, then stone beside the upper': [[(1, 0, 0, 'stone'), (1, 1, 0, DUST), (0, 0, 0, DUST)], [(2, 1, 0, 'stone')]],
    'dust, stone east': [[(1, 0, 0, 'stone'), (0, 0, 0, DUST)]],
    **{f'dust, {name} east': [[(0, 0, 0, DUST), (1, 0, 0, block)]] for name, block in {
        'torch': 'redstone_torch', 'lever': 'lever ["lever_direction"="up_east_west"]', 'redstone block': 'redstone_block',
        'lamp': 'redstone_lamp', 'target': 'target', 'daylight detector': 'daylight_detector', 'plate': 'stone_pressure_plate',
        'chest': 'chest', 'piston': 'piston', 'dispenser': 'dispenser', 'rail': 'golden_rail', 'trapdoor': 'trapdoor',
        'repeater facing east': facing('unpowered_repeater', 'east'), 'repeater facing north': facing('unpowered_repeater', 'north'),
        'comparator facing east': facing('unpowered_comparator', 'east'), 'comparator facing north': facing('unpowered_comparator', 'north'),
        'observer facing east': 'observer ["minecraft:facing_direction"="east"]',
        'observer facing west': 'observer ["minecraft:facing_direction"="west"]',
        'observer facing north': 'observer ["minecraft:facing_direction"="north"]'}.items()},
    # Repeaters and comparators.
    'repeater alone': [[(0, 0, 0, facing('unpowered_repeater', 'north'))]],
    'repeaters side by side': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'north'))]],
    'repeater, unpowered repeater into its side': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'east'))]],
    'repeater, powered repeater facing east at its side': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'east')), (2, 0, 0, 'redstone_block')]],
    'repeater, powered repeater facing west at its side': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'west')), (2, 0, 0, 'redstone_block')]],
    'repeater, powered repeater at its side then its power gone': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'east')), (2, 0, 0, 'redstone_block')], [(2, 0, 0, 'air')]],
    'repeater, powered repeater facing west at its side then its power gone': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_repeater', 'west')), (2, 0, 0, 'redstone_block')], [(2, 0, 0, 'air')]],
    'repeater, comparator powered at its side': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (1, 0, 0, facing('unpowered_comparator', 'east')), (2, 0, 0, 'redstone_block')]],
    'repeater powered from the south': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (0, 0, 1, 'redstone_block')]],
    'repeater powered from the north': [[(0, 0, 0, facing('unpowered_repeater', 'north')), (0, 0, -1, 'redstone_block')]],
    # Scaffolding.
    'scaffolding alone': [[(0, 0, 0, 'scaffolding')]],
    'scaffolding two high': [[(0, 0, 0, 'scaffolding'), (0, 1, 0, 'scaffolding')]],
    'scaffolding beside': [[(0, 0, 0, 'scaffolding'), (1, 0, 0, 'scaffolding')]],
    'scaffolding bridge': [[(0, 0, 0, 'scaffolding'), (0, 1, 0, 'scaffolding'), *((x, 1, 0, 'scaffolding') for x in range(1, 7))]],
    'scaffolding bridge then post put under it': [[(0, 0, 0, 'scaffolding'), (0, 1, 0, 'scaffolding'), (1, 1, 0, 'scaffolding')], [(1, 0, 0, 'stone')]],
    'scaffolding bridge then post gone': [[(0, 0, 0, 'scaffolding'), (0, 1, 0, 'scaffolding'), (1, 1, 0, 'scaffolding'), (1, 0, 0, 'stone')], [(1, 0, 0, 'air')]],
    # Fire.
    'fire on netherrack': [[(0, -1, 0, 'netherrack'), (0, 0, 0, 'fire')]],
    'fire, planks east': [[(0, -1, 0, 'netherrack'), (1, 0, 0, 'crimson_planks'), (0, 0, 0, 'fire')]],
    'fire in the air, wool east': [[(1, 1, 0, 'white_wool'), (0, 1, 0, 'fire')]],
    # Chorus.
    'chorus alone on end stone': [[(0, 0, 0, 'end_stone'), (0, 1, 0, 'chorus_plant')]],
    'chorus two high with a flower': [[(0, 0, 0, 'end_stone'), (0, 1, 0, 'chorus_plant'), (0, 2, 0, 'chorus_plant'), (0, 3, 0, 'chorus_flower')]],
    'chorus with an arm east': [[(0, 0, 0, 'end_stone'), (0, 1, 0, 'chorus_plant'), (0, 2, 0, 'chorus_plant'), (1, 2, 0, 'chorus_plant')]],
    'chorus, end stone east': [[(0, 0, 0, 'end_stone'), (0, 1, 0, 'chorus_plant'), (1, 1, 0, 'end_stone')]],
    'chorus with an arm east then gone': [[(0, 0, 0, 'end_stone'), (0, 1, 0, 'chorus_plant'), (0, 2, 0, 'chorus_plant'), (1, 2, 0, 'chorus_plant')], [(1, 2, 0, 'air')]],
}


# What a player clicks: `(item, x, y, z, face)`, the block clicked relative to the case and its face (1 top,
# 5 east); no item: with an empty hand. A string is a command, `{east} {y} {z}` the block east of the case.
CLICKED: dict[str, list] = {
    'dust alone': [('redstone', 0, -1, 0, 1)],
    'dust, dust east': [('redstone', 0, -1, 0, 1), ('redstone', 1, -1, 0, 1)],
    'dust, dust north': [('redstone', 0, -1, 0, 1), ('redstone', 0, -1, -1, 1)],
    'dust alone, then clicked': [('redstone', 0, -1, 0, 1), (None, 0, 0, 0, 1)],
    'dust alone, then clicked twice': [('redstone', 0, -1, 0, 1), (None, 0, 0, 0, 1), (None, 0, 0, 0, 1)],
    'dust, dust east then broken': [('redstone', 0, -1, 0, 1), ('redstone', 1, -1, 0, 1), 'setblock {east} {y} {z} air destroy'],
    'dust, dust east then broken, then clicked': [('redstone', 0, -1, 0, 1), ('redstone', 1, -1, 0, 1),
                                                  'setblock {east} {y} {z} air destroy', (None, 0, 0, 0, 1)],
    'dust, dust up on stone east': ['setblock {east} {y} {z} stone', ('redstone', 0, -1, 0, 1), ('redstone', 1, 0, 0, 1)],
    'repeater alone': [('repeater', 0, -1, 0, 1)],
    'repeaters side by side': [('repeater', 0, -1, 0, 1), ('repeater', 1, -1, 0, 1)],
    'scaffolding alone': [('scaffolding', 0, -1, 0, 1)],
    'fire on grass by flint and steel': [('flint_and_steel', 0, -1, 0, 1)],
}


def place(index: int) -> tuple[int, int, int]:
    """Where case `index` stands: 12 blocks apart, away from the world spawn."""
    return 16 + index % 8 * 12, GROUND, 16 + index // 8 * 12


def run(out: Path) -> dict[str, dict[str, dict]]:
    """Builds every case once; per case and offset the block and its states as saved."""
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    if world.exists():
        shutil.rmtree(world)
    log = out.with_suffix('.log')
    log.unlink(missing_ok=True)
    properties = bds_runtime.base_properties(LEVEL, level_type='FLAT', level_seed=12345)
    with bds_runtime.Bds(properties, log, endstone=False) as bds:
        for line in ('gamerule dofiretick false', 'gamerule randomtickspeed 0', 'gamerule domobspawning false',
                     'tickingarea add 0 -60 0 127 -60 111 cases'):
            bds.command(line)
        time.sleep(4)
        for step in range(2):
            for index, steps in enumerate(CASES.values()):
                x, y, z = place(index)
                for dx, dy, dz, block in steps[step] if step < len(steps) else ():
                    bds.command(f'setblock {x + dx} {y + dy} {z + dz} {block}')
            time.sleep(4)
    refused = [line for line in log.read_text(encoding='utf-8').splitlines()
               if any(word in line for word in ('ERROR', 'Syntax', 'could not', 'outside', 'Cannot', "can't", 'unloaded'))]
    print(*refused, sep='\n')
    saved = saved_world.SavedWorld(world)
    result = {}
    for index, (name, steps) in enumerate(CASES.items()):
        x, y, z = place(index)
        result[name] = {}
        for dx, dy, dz in sorted({entry[:3] for step in steps for entry in step}):
            block, states = saved.block(0, x + dx, y + dy, z + dz)
            result[name][f'{dx} {dy} {dz}'] = {'block': block, 'states': {state[0]: state[-1] for state in states}}
    return result


def clicked(out: Path, client: Path) -> dict[str, dict[str, dict]]:
    """[`run`] with a player who clicks the cases of `CLICKED` into place."""
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    if world.exists():
        shutil.rmtree(world)
    lines, tick = ['20 /gamerule dofiretick false', '20 /gamerule randomtickspeed 0', '20 /gamerule domobspawning false'], 40
    for index, steps in enumerate(CLICKED.values()):
        x, y, z = place(index)
        lines.append(f'{tick} /tp @s {x}.5 {y} {z + 2}.5 180 45')
        tick += 30
        for step in steps:
            if isinstance(step, str):
                lines.append(f'{tick} /' + step.format(east=x + 1, y=y, z=z))
            else:
                item, dx, dy, dz, face = step
                lines.append(f'{tick} /replaceitem entity @s slot.weapon.mainhand 0 {item or "air"}')
                lines.append(f'{tick + 10} use-on {x + dx} {y + dy} {z + dz} {face}')
            tick += 20
    lines.append(f'{tick + 40} exit')
    script = out.with_suffix('.clicks.txt')
    script.write_text('\n'.join(lines) + '\n', encoding='utf-8')
    log = out.with_suffix('.log')
    log.unlink(missing_ok=True)
    properties = bds_runtime.base_properties(LEVEL, level_type='FLAT', level_seed=12345, gamemode='survival',
                                             difficulty='peaceful', default_player_permission_level='operator')
    with bds_runtime.Bds(properties, log, endstone=False), out.with_suffix('.client.log').open('w') as client_log:
        subprocess.run([str(client.resolve()), *bds_runtime.CLIENT_ADDRESS, '--name', 'BDSSweep', '--script', str(script.resolve())],
                       stdout=client_log, stderr=subprocess.STDOUT, timeout=tick / 20 + 60, check=True)
    saved = saved_world.SavedWorld(world)
    result = {}
    for index, name in enumerate(CLICKED):
        x, y, z = place(index)
        result[name] = {}
        for dx, dy, dz in ((0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 0, -1)):
            block, states = saved.block(0, x + dx, y + dy, z + dz)
            if block != 'minecraft:air':
                result[name][f'{dx} {dy} {dz}'] = {'block': block, 'states': {state[0]: state[-1] for state in states}}
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('out', type=Path)
    parser.add_argument('--runs', type=int, default=2)
    parser.add_argument('--client', type=Path, help='let a player click the blocks into place')
    args = parser.parse_args()
    cases = CLICKED if args.client else CASES
    runs = [clicked(args.out, args.client) if args.client else run(args.out) for _ in range(args.runs)]
    alike = {name: runs[0][name] for name in runs[0] if all(other[name] == runs[0][name] for other in runs)}
    print('not alike in every run:', sorted(runs[0].keys() - alike.keys()))
    args.out.write_text(json.dumps({
        'source': f'BDS {bds_runtime.VERSION}, tools/bds-sweep/connections.py: {"a player's clicks" if args.client else "/setblock"} on a flat world, {args.runs} runs alike',
        'cases': {name: {'steps': cases[name], 'saved': saved} for name, saved in alike.items()},
    }, indent=1) + '\n', encoding='utf-8', newline='\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
