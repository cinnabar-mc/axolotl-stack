"""The `border` group: machines that run out of the chunks that tick, beside a player and beside a ticking
area alone."""


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 10, 'tick_distance': 4}}
