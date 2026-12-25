"""The `gilded` group (backlog M8) needs eight players. `TIMES=2` of each scene, `ONLY=1` those about a player without gold."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'times': int(os.environ.get('TIMES', '2')), 'only': bool(os.environ.get('ONLY'))}}
