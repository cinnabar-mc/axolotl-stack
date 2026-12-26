"""The `touch` group (backlog M4) needs eight players: `PART=names|leads|ties|eggs|breaks|pairs|lambs`, `TIMES=4` for what is drawn by lot. The kinds come
out of the vanilla pack."""

import json
import os
import re
from pathlib import Path

PACK = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
GIVEN = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/measured/give_items.json'
# What a pair is fed, where the first food of its definition is not enough.
FOOD = {'cow': 'wheat', 'mooshroom': 'wheat', 'sheep': 'wheat', 'goat': 'wheat', 'pig': 'carrot', 'chicken': 'wheat_seeds', 'rabbit': 'carrot', 'turtle': 'seagrass', 'hoglin': 'crimson_fungus',
        'strider': 'warped_fungus', 'camel': 'cactus', 'fox': 'sweet_berries', 'bee': 'poppy', 'axolotl': 'tropical_fish_bucket', 'frog': 'slime_ball', 'sniffer': 'torchflower_seeds',
        'armadillo': 'spider_eye', 'wolf': 'beef', 'cat': 'cod', 'ocelot': 'cod', 'llama': 'hay_block', 'horse': 'golden_carrot', 'donkey': 'golden_carrot', 'panda': 'bamboo', 'nautilus': 'pufferfish_bucket'}
TAME = {'llama': 'minecraft:spawn_tame_adult', 'horse': 'minecraft:spawn_tame_adult', 'donkey': 'minecraft:spawn_tame_adult', 'nautilus': 'minecraft:spawn_tame_adult'}


def extras() -> dict:
    env = os.environ
    kinds: dict[str, set] = {}
    for file in sorted(PACK.glob('*.json')):
        body = json.loads(re.sub(r'("(?:\\.|[^"\\])*")|//[^\n]*|/\*.*?\*/', lambda m: m[1] or '', file.read_text(encoding='utf-8-sig'), flags=re.S))['minecraft:entity']
        if body['description'].get('is_summonable') and body['description']['identifier'] != 'minecraft:player':
            kinds[body['description']['identifier'].split(':')[1]] = {name for part in [body['components'], *(body.get('component_groups') or {}).values()] for name in part}
    items = GIVEN.read_text(encoding='utf-8')
    has = lambda name: [kind for kind, parts in kinds.items() if f'minecraft:{name}' in parts and kind not in ('ender_dragon', 'wither')]  # noqa: E731
    named = {'evocation_illager': 'evoker', 'zombie_pigman': 'zombie_pigman', 'villager_v2': 'villager', 'zombie_villager_v2': 'zombie_villager', 'tropicalfish': 'tropical_fish'}
    eggs = [[kind, f'{named.get(kind, kind)}_spawn_egg'] for kind in kinds if f'"minecraft:{named.get(kind, kind)}_spawn_egg"' in items or f'"{named.get(kind, kind)}_spawn_egg"' in items]
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))],
            'shared': {'part': env.get('PART', 'names'), 'times': int(env.get('TIMES', '4')), 'nameable': has('nameable'), 'leashable': has('leashable'), 'leashableTo': has('leashable_to'), 'eggs': eggs,
                       'pairs': [[kind, food, TAME.get(kind)] for kind, food in FOOD.items() if kind in kinds]}}
