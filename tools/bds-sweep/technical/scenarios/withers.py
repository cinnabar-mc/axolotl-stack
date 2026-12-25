"""The `withers` group (M15): `DIFFICULTY=easy | normal | hard` (`--label withers_normal --timeout 700`). Its bar is in the capture of the two clients (`technical_wire.py seen`)."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', 'BDSWatch'], 'properties': {'difficulty': os.environ.get('DIFFICULTY', 'normal'), 'view_distance': 12, 'tick_distance': 10}}
