"""The `spawning` group (backlog M5): `BLOCK=grass_block`, `TIME=noon|midnight`, `ROOF=1`, `KEEP=1`, `TICKS=6000`."""

import os


def extras() -> dict:
    env = os.environ
    return {'players': ['BDSSweep'], 'shared': {'block': env.get('BLOCK', 'grass_block'), 'time': env.get('TIME', 'midnight'), 'roof': bool(env.get('ROOF')),
                                                'keep': bool(env.get('KEEP')), 'ticks': int(env.get('TICKS', '6000'))}}
