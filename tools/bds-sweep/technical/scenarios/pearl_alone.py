"""The `pearl_alone` group (backlog T2, C17): how long a stasis chamber may be left alone. `SPAWN=1`: on land kept for a spawn point."""

import os

CASES = [{'name': 'somebody stays, thrower 5,000 away, 1,620 ticks', 'away': 5000, 'leaves': 600, 'comes': 2220, 'kept': True},
         {'name': 'alone 200 ticks, thrower 700 away', 'away': 700, 'leaves': 600, 'comes': 800}, {'name': 'alone 200 ticks, thrower 5,000 away', 'away': 5000, 'leaves': 710, 'comes': 910},
         {'name': 'alone 600 ticks, thrower 5,000 away', 'away': 5000, 'leaves': 600, 'comes': 1200},
         {'name': 'alone 1,400 ticks, thrower 700 away', 'away': 700, 'leaves': 600, 'comes': 2000}, {'name': 'alone 1,400 ticks, thrower 5,000 away', 'away': 5000, 'leaves': 710, 'comes': 2110}]

KEPT = [{'name': "the thrower's own spawn point at the chamber", 'point': 0}, {'name': "another player's spawn point at the chamber", 'point': 0, 'whose': 'another'},
        {'name': "the thrower's own spawn point 7 chunks away", 'point': 7}, {'name': "the thrower's own spawn point 9 chunks away", 'point': 9},
        {'name': "its own spawn point there, the thrower leaves the game and is back", 'point': 0, 'goes': 'quit'},
        {'name': "its own spawn point there, the thrower in the Nether and back", 'point': 0, 'goes': 'nether'}]


def extras() -> dict:
    cases = [{**case, 'away': 5000, 'leaves': 600, 'comes': 2000 + 110 * i} for i, case in enumerate(KEPT)] if os.environ.get('SPAWN') else CASES
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, len(cases) + 2))]
    return {'players': players, 'shared': {'players': players, 'cases': cases}, 'properties': {'view_distance': 6, 'tick_distance': 4}}
