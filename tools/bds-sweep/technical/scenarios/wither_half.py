"""The `wither_half` group: the set `SET` of `wither_cases.js` on `DIFFICULTY`, for `TICKS`, `GRIEFING` on or off."""

import os
import re
from pathlib import Path


def extras() -> dict:
    wanted = os.environ['SET']
    source = (Path(__file__).resolve().parents[1] / 'wither_cases.js').read_text(encoding='utf-8')
    count = int(re.search(rf'^// {wanted}: (\d+)', source, re.M)[1])
    difficulty = os.environ.get('DIFFICULTY', 'normal')
    return {
        'players': ['BDSSweep', *(f'Wither{n}' for n in range(1, count))],
        'shared': {'set': wanted, 'difficulty': difficulty, 'ticks': int(os.environ.get('TICKS', '900')),
                   'griefing': os.environ.get('GRIEFING', 'true'), 'rules': [r for r in os.environ.get('RULES', '').split(',') if r]},
        'properties': {'difficulty': difficulty, 'max_players': 12},
    }
