"""The `lingering` group (backlog T2): what keeps the chunks loaded that a player has just left. `ONLY=frame` plays those."""

import os


def extras() -> dict:
    players = ['BDSSweep', 'Placer1']
    return {'players': players, 'shared': {'players': players, 'only': os.environ.get('ONLY')}, 'properties': {'view_distance': 6, 'tick_distance': 4}}
