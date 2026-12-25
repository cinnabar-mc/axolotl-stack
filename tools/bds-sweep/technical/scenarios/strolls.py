"""The `strolls` group (backlog M6): ten of every mob, each alone. `ONLY=cow,zombie` plays those."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    # These fly or fight over the walls; the armor stand has no mind.
    far = {'wither', 'warden', 'ghast', 'happy_ghast', 'phantom', 'vex', 'bee', 'allay', 'parrot', 'bat', 'armor_stand', 'blaze'}
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES, far), 'copies': int(os.environ.get('COPIES', '10'))}}
