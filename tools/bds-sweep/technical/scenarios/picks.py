"""The `picks` group: the blocks whose name /give refuses, and a few it knows for comparison. `ONLY=bed,air` plays
those, `BLOCKS=all` every block, `WITHOUT=unknown` leaves one out."""

import json
import os
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
MEASURED = REPO / 'crates/unastar-data/data/measured'
KNOWN = ('stone', 'chest', 'oak_sign', 'shulker_box', 'bee_nest', 'oak_log', 'bed')


def extras() -> dict:
    rows = tomllib.loads((REPO / 'docs/parity/blocks.toml').read_text(encoding='utf-8'))
    blocks = sorted(row.removeprefix('minecraft:') for row in rows if row.startswith('minecraft:') and '/' not in row)
    given = {name.removeprefix('minecraft:') for name in json.loads((MEASURED / 'give_items.json').read_text(encoding='utf-8'))['given']}
    # The blocks behind the hidden items named `item.<block>`.
    hidden = {name.removeprefix('minecraft:item.') for name in json.loads((MEASURED / 'item_blocks.json').read_text(encoding='utf-8'))['not_given'] if name.startswith('minecraft:item.')}
    if os.environ.get('BLOCKS') != 'all':
        blocks = [name for name in blocks if name not in given or name in KNOWN or name in hidden]
    if only := os.environ.get('ONLY'):
        blocks = only.split(',')
    blocks = [name for name in blocks if name not in os.environ.get('WITHOUT', '').split(',')]
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'blocks': blocks}}


if __name__ == '__main__':
    print(len(extras()['shared']['blocks']), 'blocks')
