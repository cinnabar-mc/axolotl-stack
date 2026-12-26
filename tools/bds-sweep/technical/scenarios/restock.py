"""The `restock` group: `MODE=day | standing` (`--label restock_day --timeout 900`); then `technical_wire.py trading`."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from village_life import villages  # noqa: E402


def extras() -> dict:
    return {'players': ['BDSSweep'], 'after': villages, 'shared': {'mode': os.environ.get('MODE', 'day')}}
