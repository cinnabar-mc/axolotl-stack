"""The `breath` group (backlog M1): where every mob breathes and in what. The mobs get a copy of their definition with no
air at all, so that they are hurt in the tick they cannot breathe."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import technical  # noqa: E402
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def airless(entity: dict) -> None:
    for part in (entity['components'], *entity.get('component_groups', {}).values()):
        if 'minecraft:breathable' in part:
            part['minecraft:breathable'] |= {'total_supply': 0, 'suffocate_time': 0}


def extras() -> dict:
    mobs = [kind for kind in kinds(ALONE, THINGS, VEHICLES, {'armor_stand'}) if 'minecraft:breathable' in str(technical.vanilla(kind))]
    way = {}
    for kind in mobs:
        breath = technical.vanilla(kind)['minecraft:entity']['components'].get('minecraft:breathable', {})
        way[kind] = [breath.get('breathes_air', breath.get('breathesAir', True)), breath.get('breathes_water', breath.get('breathesWater', False))]
    return {'changed': {kind: airless for kind in mobs}, 'shared': {'kinds': mobs, 'way': way}}
