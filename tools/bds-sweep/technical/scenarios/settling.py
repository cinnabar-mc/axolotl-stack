"""The `settling` group: `PLACES=x,z;x,z`, `LOW` and `HIGH` the heights read, `SEED`."""

import os


def extras() -> dict:
    env = os.environ
    places = [list(map(int, place.split(','))) for place in env.get('PLACES', '1000,1000;-1500,700;2200,-900;-800,-2400').split(';')]
    return {'players': ['BDSSweep'], 'properties': {'level_type': 'DEFAULT', 'level_seed': int(env.get('SEED', '12345')), 'view_distance': 6, 'tick_distance': 4},
            'shared': {'places': places, 'low': int(env.get('LOW', '-60')), 'high': int(env.get('HIGH', '50'))}}
