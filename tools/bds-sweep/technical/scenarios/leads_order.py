"""The `leads_order` group (backlog T2, B9): the order things move in within a tick. `PLAYER=1` with a player, else in a ticking area."""

import os


def extras() -> dict:
    players = ['BDSSweep'] if os.environ.get('PLAYER') else []
    return {'players': players, 'shared': {'players': players}}
