"""The `hands` group (backlog M4) needs eight players. `TIMES=20` repeats what is drawn by lot."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'times': int(os.environ.get('TIMES', '4'))}}
