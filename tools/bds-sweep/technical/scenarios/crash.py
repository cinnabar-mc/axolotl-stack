"""The `crash` group (D8): `AFTER=20` is the ticks between the move and the kill."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', 'Placer1'], 'restart': True, 'back': True, 'kill': os.environ.get('HOW', 'kill') == 'kill',
            'shared': {'after': int(os.environ.get('AFTER', '20'))}}
