"""The `melting` group: `SPEED=1` is the random tick speed, `TIME=noon|midnight`, `TICKS=2400`."""

import os


def extras() -> dict:
    env = os.environ
    return {'shared': {'speed': int(env.get('SPEED', '1')), 'time': env.get('TIME', 'noon'), 'ticks': int(env.get('TICKS', '2400'))}}
