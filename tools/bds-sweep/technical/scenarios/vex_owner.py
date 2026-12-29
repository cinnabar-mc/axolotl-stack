"""The `vex_owner` group: two sessions, and the records of the evokers and vexes between them."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402


def records(world: Path) -> dict:
    """The unique id of each evoker, and of each vex every field that holds one of those ids or names an owner."""
    out: dict = {}
    found = [le_nbt.flat(le_nbt.read(value)[1]) for key, value in leveldb_read.read_db(world / 'db').items() if key.startswith(b'actorprefix')]
    kind = lambda lines: next((line.split("'")[1] for line in lines if line.startswith('identifier:')), '')  # noqa: E731
    ids = [line.split(' = ')[1] for lines in found if kind(lines) == 'minecraft:evocation_illager' for line in lines if line.startswith('UniqueID:')]
    out['evokers'] = sorted(ids)
    vexes = [lines for lines in found if kind(lines) == 'minecraft:vex']
    for n, lines in enumerate(vexes):
        out[f'vex {n}'] = [line for line in lines if any(line.endswith(f' = {own}') for own in ids) or 'wner' in line or 'arget' in line or line.startswith('UniqueID')]
    if vexes:
        out['every field of a vex'] = sorted({line.split(':')[0] for line in vexes[0]})
    return out


def extras() -> dict:
    return {'players': ['BDSSweep'], 'restart': True, 'back': True, 'shared': {'stop': 230}, 'between': records, 'after': records,
            'properties': {'gamemode': 'creative', 'view_distance': 4, 'tick_distance': 8}}
