"""The `surroundings` group (backlog M1): every mob in each surrounding for a minute. `PART=0/6` plays every sixth
surrounding, `PLACE=in+stone,under+water` those, `ONLY=cow,cod` those mobs, `TIME=noon` for the ones that burn by day."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# No living bodies, or mobs that do not go with others or into a cell of three by three.
LEFT_OUT = {'ender_dragon', 'wither', 'lightning_bolt', 'elder_guardian_ghost', 'arrow', 'egg', 'ender_crystal', 'evocation_fang', 'fireworks_rocket', 'leash_knot', 'snowball',
            'splash_potion', 'tnt', 'wind_charge_projectile', 'xp_bottle', 'xp_orb', 'npc', 'boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart',
            'command_block_minecart', 'tnt_minecart', 'cushion', 'ghast', 'happy_ghast'}


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted({path.stem for path in SUMMONS.glob('*.bin')} - LEFT_OUT)
    part, parts = map(int, os.environ.get('PART', '0/1').split('/'))
    place = os.environ.get('PLACE')
    more = {'time': os.environ['TIME']} if 'TIME' in os.environ else {}
    return {'shared': {'kinds': kinds, 'part': part, 'parts': parts, 'places': place.replace('+', ' ').split(',') if place else [], **more}}
