"""The `grown_trees` group (backlog B5): `SAPLING=poplar_sapling`, `TREES=48`."""

import os


def extras() -> dict:
    sapling = f"{os.environ.get('SAPLING', 'poplar_sapling')} [\"age_bit\"=true]"
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'trees': [[n, sapling] for n in range(int(os.environ.get('TREES', '48')))]}}
