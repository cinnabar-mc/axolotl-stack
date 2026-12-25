"""The `point_moves` group (backlog T2, C15): the land of a spawn point that moves, is cleared, is walked away from, or whose player is in
another dimension; and whether a zombie on it despawns."""


def extras() -> dict:
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, 6))]
    return {'players': players, 'shared': {'players': players}, 'properties': {'level_type': 'DEFAULT', 'level_seed': 12345, 'view_distance': 5, 'tick_distance': 4}}
