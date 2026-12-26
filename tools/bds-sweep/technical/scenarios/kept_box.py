"""The `kept_box` group (backlog T2, C15 and C16): how far around a spawn point land stays. `VIEW=6` the view distance, `RING=1` once around at 7 chunks."""

import os


def extras() -> dict:
    things = ['nothing', 'the own spawn point', 'a map taken along', 'a map in a frame']
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, len(things)))]
    return {'players': players, 'shared': {'players': players, 'things': things, 'ring': bool(os.environ.get('RING')), 'after': int(os.environ.get('AFTER', '400'))},
            'properties': {'view_distance': int(os.environ.get('VIEW', '6')), 'tick_distance': 4}}
