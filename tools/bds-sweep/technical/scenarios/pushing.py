"""The `pushing` group (backlog M3): every actor /summon makes, an item, and what only a script can make. `ONLY=cow,arrow` plays those."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, SHOT, kinds  # noqa: E402


def extras() -> dict:
    every = 'ONLY' not in os.environ
    return {'summonable': sorted(SHOT) if every else [], 'shared': {'kinds': [*kinds(ALONE), *(['item'] if every else [])], 'shot': sorted(SHOT) if every else []}}
