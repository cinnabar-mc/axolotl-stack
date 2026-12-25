"""The `meeting` group (backlog M6): every mob beside a player. `ONLY=cow,zombie`, `WAYS=standing,hit,food,sneaking`,
`TIME=noon|midnight`."""

import json
import os
import re
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
ENTITIES = REPO / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
SUMMONS = REPO / 'crates/bds-extractor/captures/1.26.51/operator/summons'
LEFT_OUT = {'ender_dragon', 'wither', 'lightning_bolt', 'elder_guardian_ghost', 'arrow', 'egg', 'ender_crystal', 'evocation_fang', 'fireworks_rocket', 'leash_knot', 'snowball',
            'splash_potion', 'tnt', 'wind_charge_projectile', 'xp_bottle', 'xp_orb', 'npc', 'boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart',
            'command_block_minecart', 'tnt_minecart', 'cushion', 'armor_stand'}
LENGTH = {'standing': 400, 'hit': 300, 'food': 300, 'sneaking': 300}


def food(kind: str) -> str | None:
    """The first item of the mob's `behavior.tempt`."""
    for path in ENTITIES.glob('*.json'):
        text = re.sub(r'(?m)^\s*//.*$', '', path.read_text(encoding='utf-8-sig'))
        if f'"identifier": "minecraft:{kind}"' not in text and f'"identifier":"minecraft:{kind}"' not in text:
            continue
        found = re.search(r'"minecraft:behavior\.tempt"\s*:\s*\{.*?"items"\s*:\s*\[(.*?)\]', text, re.S)
        names = re.findall(r'"(?:minecraft:)?([a-z_]+)"', found[1]) if found else []
        return next((name for name in names if name not in ('item', 'items', 'name')), None)
    return None


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted({path.stem for path in SUMMONS.glob('*.bin')} - LEFT_OUT)
    ways = os.environ.get('WAYS', 'standing,hit,food').split(',')
    rounds = []
    for way in ways:
        for kind in kinds:
            item = {'fish': 'cod'}.get(food(kind), food(kind)) if way == 'food' else None
            if way != 'food' or item:
                rounds.append([kind, way, LENGTH[way], item])
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'rounds': rounds, 'time': os.environ.get('TIME', 'midnight')}}


if __name__ == '__main__':
    every = extras()['shared']['rounds']
    print(len(every), 'rounds', sum(ticks + 12 for _, _, ticks, _ in every) // 8, 'ticks', [(k, f) for k, w, _, f in every if w == 'food'])
