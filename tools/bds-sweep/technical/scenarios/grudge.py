"""The `grudge` group: the wardens' records between two sessions, and their anger in the second."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from records import records  # noqa: E402


def wardens(world: Path) -> dict:
    found = records(world)
    return {name: {key: value for key, value in record.items() if key in ('Nuisances', 'UniqueID', 'Tags', 'TargetID', 'HasSetTarget')} | {'names': sorted(record)}
            for name, rows in found.items() for record in rows if record['identifier'][1] == 'minecraft:warden'}


def extras() -> dict:
    return {'players': ['BDSSweep'], 'restart': True, 'back': True, 'between': wardens, 'after': wardens, 'properties': {'view_distance': 5}}
