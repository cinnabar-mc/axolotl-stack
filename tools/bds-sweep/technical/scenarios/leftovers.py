"""The `leftovers` group (backlog M2). `DIFFICULTY=hard` for the wither's health there."""

import os


def extras() -> dict:
    return {'properties': {'difficulty': os.environ.get('DIFFICULTY', 'normal')}}
