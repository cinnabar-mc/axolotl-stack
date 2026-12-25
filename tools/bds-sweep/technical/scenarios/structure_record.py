"""The `structure_record` group: the structures BDS saves with a chunk (tag 119), moved between two sessions of one world of seed 12345.

`EDIT=none` leaves the world as BDS saved it. `EDIT=swap` gives every chunk of the plain floor a record that names a fortress, as BDS writes
one, and deletes those of the real fortress. `EDIT=floor` and `EDIT=fortress` do one half each. `TICKS=6200` is the second session's length.
"""

import os
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import leveldb_append  # noqa: E402
import leveldb_read  # noqa: E402

NETHER, TAG = 1, 119
# The block the player stands in: on the plain floor, and on the bricks of a fortress of the seed.
FLOOR, FORT = (-1040, 70, 240), (41, 70, 826)
HALF, REACH = 48, 8


def key(cx: int, cz: int) -> bytes:
    return struct.pack('<iiiB', cx, cz, NETHER, TAG)


def record(cx: int, cz: int, low: int, high: int) -> bytes:
    """A fortress whose box and whose one piece fill the chunk from `low` to `high`, laid out as BDS does."""
    name = b'minecraft:fortress'
    box = struct.pack('<6i', cx * 16, low, cz * 16, cx * 16 + 15, high, cz * 16 + 15)
    return (struct.pack('<iiiH', 1, 1, 0, len(name)) + name + struct.pack('<i', 2) + struct.pack('<i', 0) + box + struct.pack('<i', 1) + box
            + struct.pack('<i', 0) + struct.pack('<i', 2) + struct.pack('<4i', 0, 0, 0, 1) + struct.pack('<4i', 1, 0, 0, 0))


def around(at: tuple, reach: int) -> list[tuple[int, int]]:
    cx, cz = at[0] >> 4, at[2] >> 4
    return [(x, z) for x in range(cx - reach, cx + reach + 1) for z in range(cz - reach, cz + reach + 1)]


def records(world: Path) -> dict:
    """How many chunks near either player have a record, and how many of them name a fortress."""
    db = leveldb_read.read_db(world / 'db')
    found = {name: [db[key(*chunk)] for chunk in around(at, REACH) if key(*chunk) in db] for name, at in (('floor', FLOOR), ('fortress', FORT))}
    return {name: [len(some), sum(b'minecraft:fortress' in one for one in some)] for name, some in found.items()}


def between(world: Path) -> dict:
    """What happens while the server is down."""
    edit = os.environ.get('EDIT', 'none')
    before, db = records(world), leveldb_read.read_db(world / 'db')
    changes = {}
    if edit in ('swap', 'floor'):
        changes |= {key(*chunk): record(*chunk, FLOOR[1] - 8, FLOOR[1] + 8) for chunk in around(FLOOR, HALF // 16)}
    if edit in ('swap', 'fortress'):
        changes |= {key(*chunk): None for chunk in around(FORT, REACH) if key(*chunk) in db}
    if changes:
        leveldb_append.write(world / 'db', changes)
    return {'edit': edit, 'records saved': before, 'records after the edit': records(world)}


def after(world: Path) -> dict:
    return {'records at the end': records(world)}


def extras() -> dict:
    return {'players': ['OnFloor', 'InFortress'], 'restart': True, 'back': True, 'between': between, 'after': after,
            'properties': {'level_type': 'DEFAULT', 'level_seed': '12345', 'gamemode': 'creative', 'tick_distance': 6, 'view_distance': 8},
            'shared': {'floor': FLOOR, 'fort': FORT, 'ticks': int(os.environ.get('TICKS', '6200'))}}
