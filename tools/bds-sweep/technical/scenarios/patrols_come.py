"""The `patrols_come` group: the vanilla patrol rule with a clock of 4 to 5 seconds that always strikes. `AGE` is the least age of the world in seconds
(0 without it), `PHASES` the difficulties, 500 ticks each (`hard,normal,easy,peaceful`), `KEEP=delay` leaves the clock's identifier alone."""

import json
import os
from pathlib import Path

RULE = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/spawn_rules/pillager_patrol.json'


def extras() -> dict:
    rule = json.loads(RULE.read_text(encoding='utf-8'))
    for entry in rule['minecraft:spawn_rules']['conditions']:
        entry['minecraft:delay_filter'] |= {'min': 4, 'max': 5, 'spawn_chance': 100}
        entry['minecraft:world_age_filter'] = {'min': int(os.environ.get('AGE', '0'))}
    levels = os.environ.get('PHASES', 'hard,normal,peaceful').split(',')
    return {'shared': {'phases': [[500 * i, level] for i, level in enumerate(levels)]}, 'players': ['BDSSweep'], 'properties': {'view_distance': 4, 'tick_distance': 6},
            'files': {'spawn_rules/pillager_patrol.json': json.dumps(rule)}}
