"""The `village_player` group: villages at several distances from a player, in chunks that all tick.
`VILLAGES=0`, `1`, `2` choose which (`--label village_player_0`)."""

import os

AT = [[16, -80, 144, 260], [-48, 64, 176, -190], [-16, 112, -128, 280]]

def extras() -> dict:
    return {'shared': {'at': AT[int(os.environ.get('VILLAGES', '0'))]}, 'players': ['BDSSweep'], 'properties': {'view_distance': 32, 'tick_distance': 12}}
