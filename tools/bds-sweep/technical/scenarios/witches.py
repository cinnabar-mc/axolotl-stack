"""The `witches` group (backlog M8) needs eight players. `TIMES=6` of each scene."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'times': int(os.environ.get('TIMES', '6'))}}
