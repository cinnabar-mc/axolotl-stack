"""The `spoils` group (backlog M2): every mob killed `TIMES` times (12) by a player, twice by a fall and twice by /kill.
`ORBS=1`: by a player only, for the whole of the experience."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# No living bodies, or too much for a place shared by eight.
LEFT_OUT = {'ender_dragon', 'lightning_bolt', 'elder_guardian_ghost', 'arrow', 'egg', 'ender_crystal', 'evocation_fang', 'fireworks_rocket', 'leash_knot', 'snowball',
            'splash_potion', 'tnt', 'wind_charge_projectile', 'xp_bottle', 'xp_orb', 'npc'}
YOUNG = ('cow', 'pig', 'sheep', 'chicken', 'zombie', 'husk', 'drowned', 'villager', 'hoglin', 'piglin', 'wolf', 'horse', 'turtle', 'goat', 'zombie_villager', 'zombie_pigman')


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted({path.stem for path in SUMMONS.glob('*.bin')} - LEFT_OUT)
    times = int(os.environ.get('TIMES', '12'))
    orbs = bool(os.environ.get('ORBS'))
    rounds = [[kind, way, ''] for kind in kinds for way in ['player'] * times + ([] if orbs else ['fall', 'fall', 'kill', 'kill'])]
    rounds += [[kind, 'player', 'minecraft:entity_born'] for kind in YOUNG if kind in kinds for _ in range(4)]
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'rounds': rounds, 'orbs': orbs}}
