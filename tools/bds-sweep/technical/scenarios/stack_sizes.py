"""The `stack_sizes` group (backlog B1): 65 of every item /give knows."""

import json
from pathlib import Path

GIVEN = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/measured/give_items.json'


def extras() -> dict:
    return {'players': ['BDSSweep'], 'shared': {'items': sorted(json.loads(GIVEN.read_text(encoding='utf-8'))['given'])}}
