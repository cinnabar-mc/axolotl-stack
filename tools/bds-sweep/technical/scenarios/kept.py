"""The `kept` group (backlog M4): one player, everything within 12 chunks ticks."""


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'tick_distance': 12, 'view_distance': 16}}
