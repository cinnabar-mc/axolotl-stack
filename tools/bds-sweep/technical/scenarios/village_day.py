"""The `village_day` group: `MODE=day | rain | work` (`--label village_day --timeout 1500`). The villages BDS saved are read out of the world after the stop."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from village_life import villages  # noqa: E402


def extras() -> dict:
    return {'players': ['BDSSweep'], 'after': villages, 'properties': {'view_distance': 14, 'tick_distance': 12}, 'shared': {'mode': os.environ.get('MODE', 'day')}}
