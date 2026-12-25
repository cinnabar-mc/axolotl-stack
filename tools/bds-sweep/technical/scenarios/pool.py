"""The `pool` group (backlog M7): water mobs alone; with `PLAYER=1` beside a scripted player, one after the other."""

import os


def extras() -> dict:
    if os.environ.get('PLAYER'):
        return {'players': ['BDSSweep'], 'shared': {'player': True}}
    return {'shared': {}}
