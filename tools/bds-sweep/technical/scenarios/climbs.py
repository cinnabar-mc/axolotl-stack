"""The `climbs` group (backlog M1): every mob pushed against ladders, vines and scaffolding."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES)}}
