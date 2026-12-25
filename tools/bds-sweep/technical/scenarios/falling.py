"""The `falling` group (backlog M2): every living actor. `ONLY=cow,cat` plays those."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, THINGS, VEHICLES, kinds  # noqa: E402


def extras() -> dict:
    return {'shared': {'kinds': kinds(ALONE, THINGS, VEHICLES)}}
