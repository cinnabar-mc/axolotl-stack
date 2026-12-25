"""The `looks` group (backlog M6): where every mob's head points, with a player four blocks off and with nobody. `ONLY=cow,zombie`."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    # They leave the pen or are not to be had beside others.
    every = kinds(ALONE, THINGS, VEHICLES, {'wither', 'warden', 'ghast', 'happy_ghast', 'armor_stand', 'vex', 'elder_guardian', 'phantom'})
    copies = int(os.environ.get('COPIES', '4'))
    # Interleaved, so that a slow stretch of the machine meets every kind.
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'mobs': [kind for _ in range(copies) for kind in every]}}
