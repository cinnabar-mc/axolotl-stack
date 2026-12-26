"""The `biomes` group (backlog M5): `PLACES=FILE` (`[[biome, x, z, floor block]]`, from `locate_biomes.py`), `TICKS=2400` for each half, `FROM=0 COUNT=6` picks some."""

import json
import os
from pathlib import Path


def extras() -> dict:
    env = os.environ
    places = json.loads(Path(env['PLACES']).read_text(encoding='utf-8'))
    first = int(env.get('FROM', '0'))
    return {'players': ['BDSSweep'], 'shared': {'places': places[first:first + int(env.get('COUNT', '6'))], 'ticks': int(env.get('TICKS', '2400')), 'high': 150},
            'properties': {'level_type': 'DEFAULT', 'level_seed': '12345', 'view_distance': 8, 'tick_distance': 4}}
