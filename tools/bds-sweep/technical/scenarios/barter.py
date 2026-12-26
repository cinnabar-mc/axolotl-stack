"""The `barter` group (backlog M8): `TRADERS=40 ROUNDS=6` piglins and ingots each."""

import os


def extras() -> dict:
    # A ticking area in the Nether by command: the scenes wait until it is there.
    return {'shared': {'traders': int(os.environ.get('TRADERS', '40')), 'rounds': int(os.environ.get('ROUNDS', '6'))},
            'console': [(0, 'execute in nether run tickingarea add 0 0 0 112 0 48 barter true')]}
