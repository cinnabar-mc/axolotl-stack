"""The `note_blocks` group: a note block on every block, struck by power, and by a player on one block of each instrument.
`ONLY=gold_block,clay` plays those, `HAND=redstone_block` that by hand alone."""

import os
import re
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
HEADS = ['skeleton_skull', 'wither_skeleton_skull', 'zombie_head', 'player_head', 'creeper_head', 'dragon_head', 'piglin_head']
# One of each instrument our table or the schema knows, struck by a player too.
STRUCK = ['dirt', 'stone', 'sand', 'glass', 'oak_planks', 'gold_block', 'clay', 'packed_ice', 'white_wool', 'bone_block', 'iron_block', 'soul_sand', 'pumpkin', 'emerald_block',
          'hay_block', 'glowstone', 'copper_block', 'exposed_copper', 'weathered_copper', 'oxidized_copper', 'waxed_copper']
# Tried one after the other for what does not stay on the last.
FLOORS = ['stone', 'grass_block', 'farmland', 'sand', 'soul_sand', 'crimson_nylium', 'end_stone', 'mycelium', 'mud']


def extras() -> dict:
    text = (REPO / 'crates/unastar-data/output/blocks.kdl').read_text(encoding='utf-8')
    names = re.findall(r'^block "?minecraft:([^\s"]+)"?', text, re.M)
    if only := os.environ.get('ONLY'):
        names = [name for name in names if name in only.split(',')]
    hand = os.environ.get('HAND')
    if hand:
        names = ['stone']
    return {'players': ['BDSSweep', 'Placer1'], 'shared': {'blocks': names, 'heads': HEADS, 'struck': hand.split(',') if hand else STRUCK, 'tops': not hand, 'floors': FLOORS}}
