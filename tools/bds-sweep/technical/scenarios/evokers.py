"""The `evokers` group (M13): evokers and their victims at fixed distances, behind doors and on steps; vexes; lone fangs; a golem and its poppy; zombie villager children and chickens.

What the world saved of the vexes and fangs is read in the end; the golem's flower is an `ActorEvent` in the client's capture. `GRIEFING=false` plays the two sheep rooms alone, without `mobGriefing`."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402


def saved(world: Path) -> dict:
    """The records of the vexes, and the owners' ids beside them."""
    found: dict = {}
    for key, value in leveldb_read.read_db(world / 'db').items():
        if key.startswith(b'actorprefix'):
            record = le_nbt.plain(le_nbt.read(value)[1])
            kind = record.get('identifier', '')[10:]
            if kind == 'vex':
                found.setdefault('vexes', []).append({name: value for name, value in record.items() if name not in ('Armor', 'Mainhand', 'Offhand', 'Attributes')})
            elif kind == 'evocation_illager':
                found.setdefault('evokers', []).append(record.get('UniqueID'))
    return found


def extras() -> dict:
    return {'players': ['BDSSweep'], 'after': saved, 'shared': {'griefing': os.environ.get('GRIEFING', 'true')}, 'properties': {'view_distance': 12, 'tick_distance': 10}}
