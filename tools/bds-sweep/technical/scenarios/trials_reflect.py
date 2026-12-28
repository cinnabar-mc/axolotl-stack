"""The `trials_reflect` group: four players, a breeze each. Projectiles `/summon` and scripts refuse come out of structures.
`PART=hands`: what the players throw and shoot themselves, and shots from near enough to come back to them."""

import os

REFUSED = ('ender_pearl', 'thrown_trident', 'small_fireball', 'fireball', 'wither_skull', 'wither_skull_dangerous', 'dragon_fireball', 'shulker_bullet',
           'llama_spit', 'lingering_potion', 'breeze_wind_charge_projectile', 'fireworks_rocket')


def extras() -> dict:
    return {'players': ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'], 'actors': {name: name for name in REFUSED}, 'shared': {'part': os.environ.get('PART', 'all')}}
