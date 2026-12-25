"""The `villages` group: villagers, beds and job sites at known distances. Twenty cells fit into ten ticking
areas: `VILLAGES_PART=0` and `1` play the two halves (`--label villages_0`)."""

import os


def extras() -> dict:
    first = 20 * int(os.environ.get('VILLAGES_PART', '0'))
    return {'shared': {'part': [first, first + 20]}}
