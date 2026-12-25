"""The `kept_time` group (backlog T2, C15 and C16): how long places stay loaded after their player. `THINGS=nothing,a map in a frame`."""

import os


def extras() -> dict:
    things = os.environ.get('THINGS', 'nothing,a map taken along,a map in a frame,the own spawn point').split(',')
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, len(things)))]
    return {'players': players, 'shared': {'players': players, 'things': things, 'ticks': int(os.environ.get('TICKS', '2400')), 'click': int(os.environ.get('CLICK', '90')), 'leave': int(os.environ.get('LEAVE', '200'))}, 'properties': {'view_distance': 6, 'tick_distance': 4}}
