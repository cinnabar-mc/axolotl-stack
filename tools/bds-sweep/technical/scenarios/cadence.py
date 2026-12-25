"""The `cadence` group (backlog M2): every actor of the vanilla pack a script can make."""

import os
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
PACK = REPO / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
SUMMONS = REPO / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# Files whose name is not the actor's; and those that take the place apart.
THROWN = ['dragon_fireball', 'ender_pearl', 'eye_of_ender_signal', 'fireball', 'fishing_hook', 'lingering_potion', 'llama_spit', 'shulker_bullet', 'small_fireball', 'thrown_trident',
          'wither_skull', 'wither_skull_dangerous', 'breeze_wind_charge_projectile', 'area_effect_cloud', 'item', 'ominous_item_spawner', 'player', 'tripod_camera', 'wither']
ALONE = {'ender_dragon', 'lightning_bolt'}


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted(({path.stem for path in SUMMONS.glob('*.bin')} | set(THROWN)) - ALONE)
    return {'players': ['BDSSweep'], 'shared': {'kinds': kinds}, 'actors': {kind: kind for kind in THROWN if kind in kinds}, 'properties': {'view_distance': 10, 'tick_distance': 10}}
