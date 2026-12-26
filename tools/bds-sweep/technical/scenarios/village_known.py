"""The `village_known` group: which free beds a village knows. The beds taken are read out of the saved village records, as in `villages.py`."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from villages import claims  # noqa: E402


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 14, 'tick_distance': 12}, 'after': claims}
