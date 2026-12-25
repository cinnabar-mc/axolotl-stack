"""The `fire_ages` group: `SPEED=1` is the random tick speed, `TICKS=900` how long it burns."""

import os


def extras() -> dict:
    return {'shared': {'speed': int(os.environ.get('SPEED', '1')), 'ticks': int(os.environ.get('TICKS', '900'))}}
