"""What BDS keeps of a player and of its pets, from the worlds `technical.py run player_record` leaves behind.

    python tools/bds-sweep/player_records.py FOLDER            prints the table
    python tools/bds-sweep/player_records.py FOLDER --commit   writes crates/unastar-data/data/measured/technical/player_records.json

FOLDER holds the two saved worlds `player-stopped` (the server was stopped with everybody in it) and `player-left` (the main player had left before).
Of `player-stopped` the whole records, but empty item slots, fields that are 0, and the names of the recipes left out (their number is kept);
of `player-left` only the fields that hold something else.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import le_nbt
import leveldb_read

SLOTS = ('Inventory', 'EnderChestInventory', 'PlayerUIItems', 'Armor', 'Offhand', 'Mainhand')
ACTORS = ('Rex', 'Boosted')
OF_ACTORS = ('identifier', 'UniqueID', 'OwnerNew', 'IsTamed', 'Attributes', 'ActiveEffects', 'definitions')


def who(record: dict) -> str:
    """The three players by what sets them apart: the main one has levels, the second a leather boot, the third nothing."""
    return 'main' if record['PlayerLevel'] else 'second' if any(item['Name'] for item in record['Armor']) else 'third'


def shown(record: dict) -> dict:
    out = {}
    for name, value in sorted(record.items()):
        if name == 'internalComponents' or value in (0, []):
            continue
        if name in SLOTS:
            value = [item for item in value if item.get('Name')]
        if name == 'recipe_unlocking':
            name, value = 'recipes unlocked', len(value['unlocked_recipes'])
        out[name] = value
    return out


def world(folder: Path) -> dict:
    out = {}
    for key, value in leveldb_read.read_db(folder / 'db').items():
        if key.startswith((b'player_server_', b'actorprefix')):
            record = le_nbt.plain(le_nbt.read(value)[1])
            if key.startswith(b'player'):
                out[who(record)] = shown(record)
            elif record.get('CustomName') in ACTORS:
                out[record['CustomName']] = {name: record[name] for name in OF_ACTORS if name in record}
    return dict(sorted(out.items()))


def main() -> None:
    folder = Path(sys.argv[1]).resolve()
    stopped, left = (world(folder / f'player-{name}') for name in ('stopped', 'left'))
    other = {name: {field: record.get(field) for field in sorted({*record, *stopped[name]}) if record.get(field) != stopped[name].get(field)}
             for name, record in left.items()}
    text = ('{\n "stopped": {\n' + ',\n'.join(f'  {json.dumps(name)}: {json.dumps(record)}' for name, record in stopped.items()) + '\n },\n'
            ' "left": {\n' + ',\n'.join(f'  {json.dumps(name)}: {json.dumps(record)}' for name, record in other.items()) + '\n }\n}\n')
    if '--commit' in sys.argv:
        import backlog_tables
        backlog_tables.commit('technical_player_records', 'technical/player_records.json', text, len(stopped), [folder / f'player-{name}' for name in ('stopped', 'left')],
                              'tools/bds-sweep/player_records.py: the saved records of three players, a tamed wolf and a cow with a health boost after the group `player_record`; '
                              '`stopped`: the server was stopped with all of them in it, `left`: the main player had left before (only what is different). '
                              'Fields that are 0 or empty and empty item slots are left out')
    print(text if '--commit' not in sys.argv else f'{len(text) // 1024} KB')


if __name__ == '__main__':
    main()
