"""The `village_restart` group: which places a village knows after the server was stopped and started. The beds taken and the members are read out of the saved records at the stop and at the end."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from villages import claims  # noqa: E402


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 14, 'tick_distance': 12}, 'restart': True, 'back': True, 'between': claims, 'after': claims}
