"""The `placing` group (backlog B2): every item that places a block, clicked seventeen ways. `PART=0/2` plays
every second item, `ONLY=oak_stairs,torch` those."""

import os
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]


def items() -> list[str]:
    """The items with a `block_placer`, of those /give knows; the verified ones are the control."""
    import json
    rows = tomllib.loads((REPO / 'docs/parity/items.toml').read_text(encoding='utf-8'))
    given = json.loads((REPO / 'crates/unastar-data/data/measured/give_items.json').read_text(encoding='utf-8'))['given']
    return sorted(name for row, value in rows.items() if row.endswith('/block_placer') and value['status'] != 'not_applicable' and (name := row.rsplit('/', 1)[0]) in given)


def extras() -> dict:
    part, parts = map(int, os.environ.get('PART', '0/1').split('/'))
    every = items()
    only = os.environ.get('ONLY')
    if only:
        every = [f'minecraft:{name}' for name in only.split(',')]
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'items': every[part::parts]}}
