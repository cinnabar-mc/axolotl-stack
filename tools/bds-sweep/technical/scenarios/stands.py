"""The `stands` group (M11): armor stands and cushions, eight players with a plot each. `MODE=take | give | hits | place | pose | cushion` (`--label stands_MODE`).

The pose of a stand and the colour of a cushion are read from the client's capture (`technical_wire.py seen`) and, at the end, from the saved world."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402

PLAYERS = [f'Stand{n}' for n in range(8)]


def saved(world: Path) -> dict:
    """Pose, gear and colour of every stand and cushion, by its place."""
    found = {}
    for key, value in leveldb_read.read_db(world / 'db').items():
        if key.startswith(b'actorprefix'):
            record = le_nbt.plain(le_nbt.read(value)[1])
            kind = record.get('identifier', '')[10:]
            if kind in ('armor_stand', 'cushion'):
                place = ' '.join(f'{axis:.2f}' for axis in record['Pos'])
                gear = [item.get('Name', '')[10:] for slot in ('Armor', 'Mainhand', 'Offhand') for item in record.get(slot, [])]
                found[f'{kind} at {place}'] = {'Pose': record.get('Pose'), 'Variant': record.get('Variant'), 'yaw': record['Rotation'][0], 'gear': [name for name in gear if name]}
    return found


def extras() -> dict:
    return {'players': PLAYERS, 'after': saved, 'shared': {'mode': os.environ.get('MODE', 'take')}}
