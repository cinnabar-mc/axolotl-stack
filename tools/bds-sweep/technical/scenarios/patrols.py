"""The `patrols` group (M13): `DIFFICULTY=normal | hard | easy | peaceful` (`--label patrols_normal --timeout 700`).

A patrol tries once in 600 to 660 seconds. The pack of this group is the spawn rule of the game with 5 seconds instead and no age to wait for; nothing else of it is changed."""

import json
import os
import re
from pathlib import Path

RULES = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/spawn_rules/pillager_patrol.json'


def extras() -> dict:
    text = re.sub(r'("(?:[^"\\]|\\.)*")|//[^\n]*|/\*.*?\*/', lambda match: match[1] or '', RULES.read_text(encoding='utf-8-sig'), flags=re.S)
    rules = json.loads(text)
    for condition in rules['minecraft:spawn_rules']['conditions']:
        condition['minecraft:delay_filter'] |= {'min': 5, 'max': 5}
        condition['minecraft:world_age_filter'] = {'min': 0}
    return {'players': ['BDSSweep'], 'files': {'spawn_rules/pillager_patrol.json': json.dumps(rules)},
            'properties': {'difficulty': os.environ.get('DIFFICULTY', 'normal'), 'view_distance': 10, 'tick_distance': 8}}
