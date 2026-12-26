"""The `outposts` group (M13): `MODE=outpost | outpost2 | hut`, `TAKE=1` to take away what comes after five seconds, so that the caps stay open (`--label outposts_outpost --timeout 900`).

Generated structures of the world of seed 12345, whose places and boxes are in `measured/structure_records.json`."""

import os

# Where the box of the structure begins, by `structure_records.py`.
PLACES = {'outpost': [544, 63, 112], 'outpost2': [528, 63, 544], 'hut': [1104, 64, -3872]}


def extras() -> dict:
    mode = os.environ.get('MODE', 'outpost')
    return {'players': ['BDSSweep'], 'shared': {'mode': mode, 'at': PLACES[mode], 'take': os.environ.get('TAKE') == '1'},
            'properties': {'level_type': 'DEFAULT', 'level_seed': '12345', 'view_distance': 10, 'tick_distance': 8}}
