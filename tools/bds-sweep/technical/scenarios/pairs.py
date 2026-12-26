"""The `pairs` group (backlog M6): every mob in a pen with each of a panel of others. `ONLY=wolf,fox` plays those against the panel."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402

# Whom definitions name as prey, enemy or scare, one of each family, and a cow, whom nobody does.
PANEL = ['cow', 'villager_v2', 'wandering_trader', 'iron_golem', 'snow_golem', 'sheep', 'chicken', 'rabbit', 'turtle', 'cod', 'fox', 'wolf', 'cat', 'llama', 'armadillo', 'skeleton', 'zombie', 'piglin',
         'wither_skeleton', 'creeper']


def extras() -> dict:
    far = {'wither', 'warden', 'ghast', 'happy_ghast', 'phantom', 'armor_stand', 'enderman', 'elder_guardian', 'shulker', 'vex'}
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES, far), 'panel': PANEL}}
