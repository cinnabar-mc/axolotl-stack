"""The `villages` group: how far away a villager takes a job site (by day) and a bed (by night). Four cells
around the player a session: `VILLAGES=job0` .. `job3`, `bed0` .. `bed3` (`--label villages_job0`)."""

import os


def extras() -> dict:
    part = os.environ.get('VILLAGES', 'job0')
    return {'shared': {'what': part[:3], 'part': int(part[3:])}, 'players': ['BDSSweep'],
            'properties': {'view_distance': 14, 'tick_distance': 12}}
