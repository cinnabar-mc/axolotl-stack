"""The `floors` group: `HUNT=zombie|golem|wolf` is who hunts whom over the odd row."""

import os


def extras() -> dict:
    return {'shared': {'hunt': os.environ.get('HUNT', 'zombie')}}
