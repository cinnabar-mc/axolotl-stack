"""`tools/bds-gametest/harness.py` with a copper golem whose stages of oxidation last 30 to 40 seconds instead of 25,200 to 27,600: clock_run.py
<arguments of harness.py>. All else of its definition is the vanilla pack's of this repository."""
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tools' / 'bds-gametest'))
import harness  # noqa: E402
import slot  # noqa: E402

found = Path(__file__).resolve().parents[3] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities/copper_golem.json'
entity = json.loads(re.sub(r'^\s*//.*$', '', found.read_text(encoding='utf-8'), flags=re.M))
timer = entity['minecraft:entity']['component_groups']['minecraft:copper_oxidizing']['minecraft:timer']
assert timer['time'] == [25200, 27600], timer
timer['time'] = [30, 40]
plan, manifest = harness.plan, slot.manifest


def with_golem(*args):
    return {**plan(*args), 'entities/copper_golem.json': json.dumps(entity)}


def with_data(name, modules):
    made = manifest(name, modules)
    made['modules'].append({'type': 'data', 'uuid': '6f0b9a53-5a0d-4b5a-9d3e-2d6f5b1c7a10', 'version': [1, 0, 0]})
    return made


harness.plan, slot.manifest = with_golem, with_data
raise SystemExit(harness.main())
