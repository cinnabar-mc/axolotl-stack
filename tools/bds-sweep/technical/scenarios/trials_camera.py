"""The `trials_camera` group: four players, each looking at a creaking through every fourth block of the game."""

import json
from pathlib import Path

NAMES = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/measured/block_name_keys.json'


def extras() -> dict:
    blocks = [name.removeprefix('minecraft:') for name in json.loads(NAMES.read_text(encoding='utf-8'))['keys']]
    return {'players': ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'], 'shared': {'blocks': blocks}}
