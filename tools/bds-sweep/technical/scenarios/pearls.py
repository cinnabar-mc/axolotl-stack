"""The `pearls` group (backlog T2, C17): stasis chambers, whom they pull, and what becomes of the pearl meanwhile."""


def extras() -> dict:
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, 7))]
    return {'restart': True, 'players': players, 'shared': {'players': players}, 'properties': {'view_distance': 6, 'tick_distance': 4}}
