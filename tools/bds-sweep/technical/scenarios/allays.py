"""The `allays` group (backlog M12) needs eight players. `TIMES=2` of each scene."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'times': int(os.environ.get('TIMES', '2'))}}
