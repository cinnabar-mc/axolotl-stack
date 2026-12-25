"""The `arrivals` group (backlog T2, C15 and C16): what is loaded without ticking around spawn points and maps, told by how soon it
ticks when somebody comes. `OFF=4`: how many chunks from the middle the scout lands."""

import os

# Name, corner of the middle chunk, whose it is, whether its player goes there first.
PLACES = [['nothing, nobody was there', 4000, 4000], ['the spawn point of a player who was never there', 8000, 4000, 0], ['the world spawn, nobody was there', 12000, 4000],
          ['visited, nothing', 4000, 8000, 1, True], ['visited, the map taken along', 8000, 8000, 2, True], ['visited, the map hung in a frame', 12000, 8000, 3, True],
          ['visited, the own spawn point', 4000, 12000, 4, True], ['nothing, nobody was there, again', 8000, 12000], ['the home of the others', -6000, -6000]]


def extras() -> dict:
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, 6))]
    return {'players': players, 'shared': {'players': players, 'places': PLACES, 'off': int(os.environ.get('OFF', '8'))},
            'properties': {'level_type': 'DEFAULT', 'level_seed': 12345, 'view_distance': 5, 'tick_distance': 4}}
