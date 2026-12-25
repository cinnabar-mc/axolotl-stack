"""The `wither_build` group (backlog M5) needs eight players. `DIFFICULTY=peaceful` for a world without monsters."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'properties': {'difficulty': os.environ.get('DIFFICULTY', 'normal')}}
