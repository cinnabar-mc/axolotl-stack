"""The `conservation` group: `STEPS=seed-7.steps` is a list of `conservation/steps.rs` (its `Shape::both`), which
`tools/bds-sweep/technical/lists.py` writes."""

import os
from pathlib import Path

# The ids BDS 1.26.51 sends for these in `CraftingData`; the same in every world without packs.
RECIPES = {
    'minecraft:oak_planks': 715, 'minecraft:gold_block': 1343, 'minecraft:gold_ingot_from_block': 1344,
    'minecraft:gold_ingot_from_nuggets': 1345, 'minecraft:gold_nugget': 1346,
}


def read(path: Path) -> dict:
    out: dict = {'steps': []}
    for line in path.read_text(encoding='utf-8').splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        first, rest = line.split(' ', 1)
        if first == 'format' and rest != '1':
            raise SystemExit(f'{path}: not a list of format 1')
        if first == 'players':
            out['players'] = rest.split()
        elif first == 'seed':
            out['seed'] = int(rest)
        elif first != 'format':
            who, action = rest.split(' ', 1)
            out['steps'].append([int(first), who, action])
    return out


def extras() -> dict:
    played = read(Path(os.environ['STEPS']))
    return {'players': played['players'], 'shared': {**played, 'recipes': RECIPES}}
