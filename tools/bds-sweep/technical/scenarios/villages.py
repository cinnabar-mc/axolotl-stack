"""The `villages` group: how far away a villager takes a job site (by day) and a bed (by night). Four cells
around the player a session: `VILLAGES=job0` .. `job4`, `bed0` .. `bed3`, and `claim0` .. `claim3`, `bell0` .. `bell7` and `pool0`, which read the places taken out of the saved village records (`--label villages_job0`)."""

import os
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402


def claims(world: Path) -> dict:
    """Every bed (its head), bell and table a villager has taken, and where the villager stood when the world was saved."""
    places, people, members = {'beds': [], 'bells': [], 'work': []}, {}, []
    for key, value in leveldb_read.read_db(world / 'db').items():
        if key.startswith(b'actorprefix'):
            actor = le_nbt.plain(le_nbt.read(value)[1])
            people[actor['UniqueID']] = [round(at, 2) for at in actor['Pos']]
        elif key.startswith(b'VILLAGE_') and key.endswith(b'_DWELLERS'):
            members += [one['ID'] for one in le_nbt.plain(le_nbt.read(value)[1])['Dwellers'][0]['actors']]
        elif key.startswith(b'VILLAGE_') and key.endswith(b'_POI'):
            for owner in le_nbt.plain(le_nbt.read(value)[1])['POI']:
                for one, kind in zip(owner['instances'], places):
                    if not one.get('Skip'):
                        places[kind].append((owner['VillagerID'], [one['X'], one['Y'], one['Z']]))
    # Who belongs to a village at all, with a bed or without.
    listed = sorted((people.get(who, 'gone') for who in members), key=str)
    taken = {f'{kind} taken: villager at, {"head at" if kind == "beds" else "bell at"}': sorted([people.get(who, 'gone'), at] for who, at in found) for kind, found in places.items()}
    return {**taken, 'members at': listed, 'actors at': sorted(at for at in people.values())}


def extras() -> dict:
    what, part = re.fullmatch(r'([a-z]+)(\d)', os.environ.get('VILLAGES', 'job0')).groups()
    return {'shared': {'what': what, 'part': int(part)}, 'players': ['BDSSweep'], 'properties': {'view_distance': 14, 'tick_distance': 12}, **({'after': claims} if what in ('claim', 'bell', 'pool') else {})}
