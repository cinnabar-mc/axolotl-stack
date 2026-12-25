"""The `structure_record` group: the structures BDS saves with a chunk (tag 119), moved between two sessions of one world of seed 12345.

`EDIT=none` leaves the world as BDS saved it. `EDIT=swap` gives every chunk of the plain floor a record that names a fortress, as BDS writes
one, and deletes those of the real fortress. `EDIT=floor` and `EDIT=fortress` do one half each. `EDIT=seed` gives the world another seed,
under which no fortress belongs there, and `EDIT=seed-fortress` deletes the fortress's records too. `EDIT=seed-empty` changes the
seed and gives every saved chunk near the floor that has no record one that names nothing. `EDIT=seed-kinds` gives those chunks
in turn nothing, a record that names nothing, one that names a fortress without a box and one with a box that is inside out (as BDS has a few), and
plays a third session. `FLOOR=X,Y,Z` moves the floor, onto a place where the other seed has a fortress. `EDIT=quarters` lays netherrack in the
floor's south half and leaves the piece out of the records of its east half. `TICKS=6200` is the second session's
length.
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
FLOOR, FORT = tuple(map(int, os.environ.get('FLOOR', '-1040,70,240').split(','))), (41, 70, 826)
HALF, REACH = 48, 8
SEED, OTHER_SEED = 12345, 987654321


# A record that names nothing: the version and four counts of zero.
EMPTY = struct.pack('<5i', 1, 0, 0, 0, 0)
FORTRESS = b'minecraft:fortress'
# One that names a fortress and has no box, and one whose only box is inside out.
NAMED = struct.pack('<iiiH', 1, 1, 0, len(FORTRESS)) + FORTRESS + struct.pack('<3i', 0, 0, 0)
INSIDE_OUT = (struct.pack('<iiiH', 1, 1, 0, len(FORTRESS)) + FORTRESS + struct.pack('<i', 1) + struct.pack('<7i', 0, 1, 1, 1, 0, 0, 0)
              + struct.pack('<ii', 0, 1) + struct.pack('<4i', 0, 0, 0, 1))
KINDS = {'nothing': None, 'empty': EMPTY, 'a name': NAMED, 'inside out': INSIDE_OUT}
GIVEN: dict[tuple, str] = {}
# The records taken away, to see whether BDS writes them again; and what every saved chunk had when the server started again.
TAKEN: dict[bytes, bytes] = {}
BEFORE: dict[str, dict] = {}


def key(cx: int, cz: int) -> bytes:
    return struct.pack('<iiiB', cx, cz, NETHER, TAG)


def record(cx: int, cz: int, low: int, high: int, piece: bool = True) -> bytes:
    """A fortress whose box and whose one piece fill the chunk from `low` to `high`, laid out as BDS does."""
    name = b'minecraft:fortress'
    box = struct.pack('<6i', cx * 16, low, cz * 16, cx * 16 + 15, high, cz * 16 + 15)
    boxes = [struct.pack('<i', n) + box for n in range(1 + piece)]
    parts = [struct.pack('<4i', n, 0, 0, n == 0) for n in range(1 + piece)]
    return b''.join([struct.pack('<iiiH', 1, 1, 0, len(name)), name, struct.pack('<i', len(boxes)), *boxes, struct.pack('<ii', 0, len(parts)), *parts])


def around(at: tuple, reach: int) -> list[tuple[int, int]]:
    cx, cz = at[0] >> 4, at[2] >> 4
    return [(x, z) for x in range(cx - reach, cx + reach + 1) for z in range(cz - reach, cz + reach + 1)]


def records(world: Path) -> dict:
    """How many chunks near either player have a record, and how many of them name a fortress."""
    db = leveldb_read.read_db(world / 'db')
    found = {name: [db[key(*chunk)] for chunk in around(at, REACH) if key(*chunk) in db] for name, at in (('floor', FLOOR), ('fortress', FORT))}
    return {name: [len(some), sum(b'minecraft:fortress' in one for one in some)] for name, some in found.items()}


def saved(db: dict, at: tuple) -> dict:
    """The record of every chunk near `at` that has blocks saved; `None` for one without."""
    there = {one[:12] for one in db if len(one) == 14 and one[12] == 0x2F}
    return {chunk: db.get(key(*chunk)) for chunk in around(at, REACH) if key(*chunk)[:12] in there}


def told(record: bytes | None) -> str:
    return 'none' if record is None else 'empty' if record == EMPTY else 'fortress' if b'minecraft:fortress' in record else 'other'


def compared(db: dict) -> dict:
    """What became of the record of each chunk, by whether the chunk was saved before the second session."""
    out = {}
    for name, at in (('floor', FLOOR), ('fortress', FORT)):
        counts: dict[str, int] = {}
        for chunk, now in saved(db, at).items():
            if chunk in BEFORE[name]:
                was = BEFORE[name][chunk]
                what = f'{told(was)}, kept' if now == was else f'{told(was)}, now {told(now)}' + (' with other bytes' if told(now) == told(was) else '')
            else:
                what = f'new chunk, {told(now)}'
            counts[what] = counts.get(what, 0) + 1
        out[name] = dict(sorted(counts.items()))
    return out


def rewritten(db: dict) -> list:
    """Records BDS saved again with other bytes: `[chunk, before, after]`."""
    return [[f'{cx},{cz}', was.hex(), now.hex()] for name in BEFORE for (cx, cz), was in BEFORE[name].items()
            if was is not None and (now := db.get(key(cx, cz))) is not None and now != was]


def between(world: Path) -> dict:
    """What happens while the server is down."""
    edit = os.environ.get('EDIT', 'none')
    before, db = records(world), leveldb_read.read_db(world / 'db')
    changes = {}
    if edit in ('swap', 'floor', 'quarters'):
        changes |= {key(*chunk): record(*chunk, FLOOR[1] - 8, FLOOR[1] + 8, piece=edit != 'quarters' or chunk[0] < FLOOR[0] >> 4)
                    for chunk in around(FLOOR, HALF // 16)}
    if edit in ('swap', 'fortress', 'seed-fortress'):
        TAKEN.update({key(*chunk): db[key(*chunk)] for chunk in around(FORT, REACH) if key(*chunk) in db})
        changes |= dict.fromkeys(TAKEN)
    if edit == 'seed-empty':
        changes |= {key(*chunk): EMPTY for chunk, had in saved(db, FLOOR).items() if had is None}
    if edit == 'seed-kinds':
        for chunk, had in saved(db, FLOOR).items():
            if had is None:
                GIVEN[chunk] = list(KINDS)[(chunk[0] + 2 * chunk[1]) % 4]
        changes |= {key(*chunk): KINDS[kind] for chunk, kind in GIVEN.items() if KINDS[kind]}
    if changes:
        leveldb_append.write(world / 'db', changes)
    now = leveldb_read.read_db(world / 'db')
    BEFORE.update({name: saved(now, at) for name, at in (('floor', FLOOR), ('fortress', FORT))})
    if edit.startswith('seed'):
        level, name = (world / 'level.dat').read_bytes(), b'\x04\x0a\x00RandomSeed'
        at = level.index(name) + len(name)
        if struct.unpack_from('<q', level, at)[0] != SEED:
            raise ValueError('the seed is not where it was looked for')
        (world / 'level.dat').write_bytes(level[:at] + struct.pack('<q', OTHER_SEED) + level[at + 8:])
    return {'edit': edit, 'records saved': before, 'records after the edit': records(world)}


def has_box(record: bytes) -> bool:
    """Whether a record that names one structure has a box that is not inside out."""
    at = 14 + struct.unpack_from('<H', record, 12)[0]
    boxes = [struct.unpack_from('<7i', record, at + 4 + 28 * n) for n in range(struct.unpack_from('<i', record, at)[0])]
    return any(all(low <= high for low, high in zip(box[1:4], box[4:])) for box in boxes)


def became(db: dict) -> dict:
    """For `seed-kinds`: what the chunks that got each kind of record have now."""
    out: dict[str, dict] = {}
    for chunk, kind in GIVEN.items():
        now = db.get(key(*chunk))
        what = 'as given' if now is not None and now == KINDS[kind] else 'a real fortress' if now and told(now) == 'fortress' and has_box(now) else told(now)
        counts = out.setdefault(kind, {})
        counts[what] = counts.get(what, 0) + 1
    return out


def after(world: Path) -> dict:
    db = leveldb_read.read_db(world / 'db')
    return {'records at the end': records(world), 'chunk by chunk': compared(db), 'saved with other bytes': rewritten(db), **({'given and now': became(db)} if GIVEN else {}),
            'of those taken away': {'deleted': len(TAKEN), 'there again': sum(one in db for one in TAKEN), 'the same bytes': sum(db.get(one) == was for one, was in TAKEN.items())}}


def extras() -> dict:
    return {'players': ['OnFloor', 'InFortress'], 'sessions': 3 if os.environ.get('EDIT') == 'seed-kinds' else 2, 'restart': True, 'back': True, 'between': between, 'after': after,
            'properties': {'level_type': 'DEFAULT', 'level_seed': str(SEED), 'gamemode': 'creative', 'tick_distance': 6, 'view_distance': 8},
            'shared': {'quarters': os.environ.get('EDIT') == 'quarters', 'floor': FLOOR, 'fort': FORT, 'ticks': int(os.environ.get('TICKS', '6200'))}}
