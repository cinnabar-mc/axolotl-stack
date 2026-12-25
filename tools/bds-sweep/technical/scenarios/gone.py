"""The `gone` group (backlog M5): every actor with `minecraft:despawn`. `RANGE=4` (chance from 32 blocks, gone from 44, two kinds from 54) or `RANGE=12` (gone from 128).
`EACH=18` with `RANGE=12`: so many of each kind where chance decides, for its rate.
`HURT=1`: creepers only, left alone, hurt every five seconds under full resistance, and hurt."""

import json
import os
import re
from pathlib import Path

PACK = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
FISH = ['cod', 'salmon', 'pufferfish', 'tropicalfish', 'nautilus', 'zombie_nautilus']


def kinds() -> list[str]:
    found = []
    for file in sorted(PACK.glob('*.json')):
        body = json.loads(re.sub(r'("(?:\\.|[^"\\])*")|//[^\n]*|/\*.*?\*/', lambda m: m[1] or '', file.read_text(encoding='utf-8-sig'), flags=re.S))['minecraft:entity']
        parts = [body['components'], *(body.get('component_groups') or {}).values()]
        # The trader goes by its stock and its clock.
        if any('minecraft:despawn' in part for part in parts) and body['description'].get('is_summonable') and 'wandering' not in file.stem:
            found.append(body['description']['identifier'].split(':')[1])
    return sorted(set(found))


def extras() -> dict:
    far = int(os.environ.get('RANGE', '4'))
    others = [kind for kind in kinds() if kind not in FISH]
    # [from, to, of each kind, only these]
    rings = [[20, 30.5, 1, None], [33, 36.9, 1, FISH], [37, 43.3, 1, others], [44.8, 53, 1, None], [55, 63, 1, None]] if far == 4 else [[56, 100, 3, None], [130, 175, 1, None]]
    if each := int(os.environ.get('EACH', '0')):
        rings = [[56, 100, each, None]]
    hurt = bool(os.environ.get('HURT'))
    if hurt:
        far, rings = 12, [[56, 100, 16, None]]
    return {'players': ['BDSSweep'], 'shared': {'kinds': ['creeper'] if hurt else kinds(), 'ways': ['left alone', 'hurt for nothing', 'hurt'] if hurt else [None], 'rings': rings, 'ticks': int(os.environ.get('TICKS', '2600'))},
            'properties': {'tick_distance': far, 'view_distance': 6 if far == 4 else 14}}
