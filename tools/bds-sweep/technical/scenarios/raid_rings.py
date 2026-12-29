"""The `raid_rings` group: four players, and the records of the villages after the stop."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402


def records(world: Path) -> dict:
    """Every record that names a village, as lines `path: type = value`; the village's own id is left out of the name."""
    out = {}
    for key, value in sorted(leveldb_read.read_db(world / 'db').items()):
        if key.startswith(b'VILLAGE_'):
            out[key.decode()] = le_nbt.flat(le_nbt.read(value)[1])
    return out


def extras() -> dict:
    return {'players': ['Rada', 'Radb', 'Radc', 'Radd'], 'properties': {'difficulty': 'hard', 'view_distance': 4, 'tick_distance': 6}, 'after': records}
