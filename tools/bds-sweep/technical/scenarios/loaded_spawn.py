"""The `loaded_spawn` group (backlog T2, C15): what a spawn point keeps loaded."""


def extras() -> dict:
    players = ['BDSSweep', 'Placer1']
    return {'players': players, 'shared': {'players': players}, 'properties': {'view_distance': 6, 'tick_distance': 4}}
