"""The `shape` group: which chunks tick around a player; run once per simulation distance
(`--property tick_distance=6 --label shape_6`)."""


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 16}}
