"""The actors /summon makes, for the groups that take each in turn."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[3] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# /summon knows these by an older name than a script.
NOW = {'villager': 'villager_v2', 'zombie_villager': 'zombie_villager_v2'}
# They tear the place down, or are only a picture of one.
ALONE = {'ender_dragon', 'lightning_bolt', 'elder_guardian_ghost'}
# Not alive.
THINGS = {'arrow', 'egg', 'ender_crystal', 'evocation_fang', 'fireworks_rocket', 'leash_knot', 'snowball', 'splash_potion', 'tnt', 'wind_charge_projectile', 'xp_bottle', 'xp_orb',
          'npc', 'cushion'}
# /summon refuses them; a script may make them.
SHOT = {'thrown_trident', 'dragon_fireball', 'ender_pearl', 'fireball', 'fishing_hook', 'lingering_potion', 'llama_spit', 'small_fireball', 'wither_skull',
        'wither_skull_dangerous', 'breeze_wind_charge_projectile', 'eye_of_ender_signal'}
VEHICLES = {'boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart', 'command_block_minecart', 'tnt_minecart'}


def kinds(*left_out: set[str]) -> list[str]:
    """All but the given sets, by the names a script uses; `ONLY=cow,zombie` in the environment plays those."""
    if only := os.environ.get('ONLY'):
        return only.split(',')
    without = set().union(*left_out)
    return [NOW.get(name, name) for name in sorted({path.stem for path in SUMMONS.glob('*.bin')} - without)]
