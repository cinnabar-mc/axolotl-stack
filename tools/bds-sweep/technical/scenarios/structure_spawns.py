"""The `structure_spawns` group: `TIME=noon|midnight`, `KEEP=1` leaves what comes alive, `TICKS=12000` (ten minutes)."""

import os

# Seed 12345: a player some 30 blocks from the middle of each structure, and one beside it whose mobs cannot reach its box.
PLACES = {
    'swamp hut': [1137, 74, -3868], 'swamp hut, outside': [1260, 74, -3868],
    'ocean monument': [345, 70, 1800], 'ocean monument, outside': [500, 70, 1800],
    'pillager outpost': [584, 90, 136], 'pillager outpost, outside': [710, 90, 136],
}


def extras() -> dict:
    env = os.environ
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, len(PLACES)))]
    return {'players': players, 'properties': {'level_type': 'DEFAULT', 'level_seed': 12345, 'view_distance': 8, 'tick_distance': 5},
            'shared': {'places': [[player, name, at] for player, (name, at) in zip(players, PLACES.items())], 'time': env.get('TIME', 'midnight'),
                       'keep': bool(env.get('KEEP')), 'ticks': int(env.get('TICKS', '12000'))}}
