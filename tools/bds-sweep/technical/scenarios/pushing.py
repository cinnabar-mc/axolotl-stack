"""The `pushing` group (backlog M3): every actor /summon makes, an item and a painting. `ONLY=cow,arrow` plays those."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summons import ALONE, kinds  # noqa: E402


def extras() -> dict:
    return {'shared': {'kinds': [*kinds(ALONE), *([] if len(kinds(ALONE)) < 90 else ['item', 'painting'])]}}
