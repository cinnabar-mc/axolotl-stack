"""The `living` group (backlog M6): every mob alone. `ONLY=cow,zombie`, `TIME=noon|midnight`."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# No mobs, or none for a pen beside others.
LEFT_OUT = {'ender_dragon', 'wither', 'lightning_bolt', 'elder_guardian_ghost', 'arrow', 'egg', 'ender_crystal', 'evocation_fang', 'fireworks_rocket', 'leash_knot', 'snowball',
            'splash_potion', 'tnt', 'wind_charge_projectile', 'xp_bottle', 'xp_orb', 'npc', 'boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart',
            'command_block_minecart', 'tnt_minecart', 'cushion', 'armor_stand', 'ghast', 'warden'}


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted({path.stem for path in SUMMONS.glob('*.bin')} - LEFT_OUT)
    return {'shared': {'kinds': kinds, 'time': os.environ.get('TIME', 'midnight')}}
