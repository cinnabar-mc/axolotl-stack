"""The attributes BDS saves with each kind of actor, out of worlds BDS saved.

    python tools/bds-sweep/saved_attributes.py WORLD ...            prints them, a kind a line
    python tools/bds-sweep/saved_attributes.py WORLD ... --commit   writes crates/unastar-data/data/measured/technical/saved_attributes.json

Per attribute: [Base, Current, Min, Max, DefaultMin, DefaultMax] and, where it has some, its modifiers. Several actors of a kind that differ (a horse's own speed, a hurt one's health) are listed
one after the other.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import le_nbt
import leveldb_read

FIELDS = ('Base', 'Current', 'Min', 'Max', 'DefaultMin', 'DefaultMax')


def table(worlds: list[Path]) -> dict:
    out: dict[str, dict[str, list]] = {}
    for world in worlds:
        for key, value in leveldb_read.read_db(world / 'db').items():
            if key.startswith(b'actorprefix'):
                actor = le_nbt.plain(le_nbt.read(value)[1])
                for one in actor.get('Attributes', []):
                    # Six digits: what a 32 bit float holds of a number of the packs.
                    row = [float(f'{one[field]:.6g}') for field in FIELDS] + ([one['Modifiers']] if one.get('Modifiers') else [])
                    rows = out.setdefault(actor['identifier'][10:], {}).setdefault(one['Name'][10:], [])
                    if row not in rows:
                        rows.append(row)
    return {kind: {name: rows[0] if len(rows) == 1 else rows for name, rows in sorted(names.items())} for kind, names in sorted(out.items())}


def main() -> None:
    worlds = [Path(arg).resolve() for arg in sys.argv[1:] if arg != '--commit']
    found = table(worlds)
    text = '{\n' + ',\n'.join(f' {json.dumps(kind)}: {json.dumps(names)}' for kind, names in found.items()) + '\n}\n'
    if '--commit' in sys.argv:
        import backlog_tables
        backlog_tables.commit('technical_saved_attributes', 'technical/saved_attributes.json', text, len(found), worlds,
                              'tools/bds-sweep/saved_attributes.py: the `Attributes` of every kind of actor in worlds BDS 1.26.51 made and saved (`actors_world.py make bds`, `village_world.py native`): '
                              '[Base, Current, Min, Max, DefaultMin, DefaultMax] and modifiers, one row or, where actors of a kind differ, several')
        print(len(found), 'kinds,', len(text) // 1024, 'KB')
    else:
        print(text)


if __name__ == '__main__':
    main()
