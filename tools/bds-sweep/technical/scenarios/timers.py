"""The `timers` group: what becomes of a mob's `minecraft:timer` in a structure. Play it once, then `MODE=young --label timers_young`, which takes the structure the first one kept.

`OUT` is `player-world` in the working folder unless set. The world of the first is kept as `OUT/worlds/timers`, the structure as `OUT/timers.mcstructure`. `once` goes off after 60 s, `loop` every 20 s, `some` every 15 to 45 s."""

import json
import os
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import leveldb_read  # noqa: E402

OUT = Path(os.environ.get('OUT', 'player-world'))
TIMERS = {'once': {'looping': False, 'time': 60}, 'loop': {'looping': True, 'time': 20}, 'some': {'looping': True, 'time': [15, 45], 'randomInterval': True}}


def mob(kind: str) -> str:
    return json.dumps({'format_version': '1.21.0', 'minecraft:entity': {
        'description': {'identifier': f'sweep:{kind}', 'is_spawnable': False, 'is_summonable': True},
        'components': {'minecraft:type_family': {'family': ['sweep']}, 'minecraft:collision_box': {'width': 0.6, 'height': 0.6}, 'minecraft:health': {'value': 10, 'max': 10},
                       'minecraft:physics': {}, 'minecraft:persistent': {},
                       'minecraft:timer': {**TIMERS[kind], 'time_down_event': {'event': 'sweep:up', 'target': 'self'}}},
        'events': {'sweep:up': {}}}})


def keep(world: Path) -> dict:
    to = OUT / 'worlds' / 'timers'
    shutil.rmtree(to, ignore_errors=True)
    shutil.copytree(world, to)
    saved = leveldb_read.read_db(to / 'db')[b'structuretemplate_tech:half']
    (OUT / 'timers.mcstructure').write_bytes(saved)
    return {'kept': to.name}


def extras() -> dict:
    young = os.environ.get('MODE') == 'young'
    files = {f'entities/{kind}.json': mob(kind) for kind in TIMERS}
    if young:
        files['structures/tech/half.mcstructure'] = (OUT / 'timers.mcstructure').read_bytes()
    return {'files': files, 'shared': {'mode': 'young' if young else 'first'}, **({} if young else {'after': keep})}
