"""The `surroundings` group (backlog M1): every mob in each surrounding for a minute. `PART=0/6` plays every sixth
surrounding, `PLACE=in+stone,under+water` those, `ONLY=cow,cod` those mobs, `TIME=noon` for the ones that burn by day."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    part, parts = map(int, os.environ.get('PART', '0/1').split('/'))
    place = os.environ.get('PLACE')
    more = {'time': os.environ['TIME']} if 'TIME' in os.environ else {}
    # Nor those that do not go with others or into a cell of three by three.
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES, {'wither', 'ghast', 'happy_ghast', 'armor_stand'}), 'part': part, 'parts': parts,
                       'places': place.replace('+', ' ').split(',') if place else [], **more}}
