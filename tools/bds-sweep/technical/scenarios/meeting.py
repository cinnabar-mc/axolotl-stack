"""The `meeting` group (backlog M6): every mob beside a player. `ONLY=cow,zombie`, `WAYS=standing,hit,food,sneaking`,
`TIME=noon|midnight`."""

import os
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / 'tools/bds-sweep/technical'))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402

ENTITIES = REPO / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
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
    every = kinds(ALONE, THINGS, VEHICLES, {'wither', 'armor_stand'})
    ways = os.environ.get('WAYS', 'standing,hit,food').split(',')
    rounds = []
    for way in ways:
        for kind in every:
            item = {'fish': 'cod'}.get(food(kind), food(kind)) if way == 'food' else None
            if way != 'food' or item:
                rounds.append([kind, way, LENGTH[way], item])
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'rounds': rounds, 'time': os.environ.get('TIME', 'midnight')}}


if __name__ == '__main__':
    played = extras()['shared']['rounds']
    print(len(played), 'rounds', sum(ticks + 12 for _, _, ticks, _ in played) // 8, 'ticks', [(k, f) for k, w, _, f in played if w == 'food'])
