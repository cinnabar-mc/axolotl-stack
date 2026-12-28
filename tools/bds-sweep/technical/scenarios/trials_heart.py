"""The `trials_heart` group: four players, a creaking heart each and more of them out of their sight."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from trials_spawner import saved  # noqa: E402


def extras() -> dict:
    return {'players': ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'], 'after': saved}
