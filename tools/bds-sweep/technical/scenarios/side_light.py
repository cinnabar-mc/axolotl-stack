"""The `side_light` group: `TIME=noon|sunset|midnight`."""

import os


def extras() -> dict:
    return {'shared': {'time': os.environ.get('TIME', 'noon')}}
