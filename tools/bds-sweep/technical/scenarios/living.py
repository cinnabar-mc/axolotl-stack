"""The `living` group (backlog M6): every mob alone. `ONLY=cow,zombie`, `TIME=noon|midnight`."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    # The wither, the warden and the ghast do not live beside others.
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES, {'wither', 'warden', 'ghast', 'armor_stand'}), 'time': os.environ.get('TIME', 'midnight')}}
