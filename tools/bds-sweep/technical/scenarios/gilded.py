"""The `gilded` group (backlog M8) needs eight players. `TIMES=2` of each scene, `ONLY=gold` only those about a player
without gold, `ONLY=touch` only what it does with gold on, `ONLY=broken` only the ways a block goes."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'times': int(os.environ.get('TIMES', '2')), 'only': os.environ.get('ONLY')}}
