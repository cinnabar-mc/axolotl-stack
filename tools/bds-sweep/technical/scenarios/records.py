"""The `records` group (backlog M2): what BDS saves of every actor. `MANY=drawn TIMES=250` (or `MANY=zombie,husk`) spawns that many of each instead, for what is
drawn by lot. The records are read out of the world after the stop, `[tag type, value]` by path, by the tag the script gave each actor."""

import json
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
PACK = Path(__file__).resolve().parents[4] / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
ALONE = {'ender_dragon', 'lightning_bolt', 'elder_guardian_ghost', 'tnt', 'wither', 'ender_crystal'}
KIND = {1: 'byte', 2: 'short', 3: 'int', 4: 'long', 5: 'float', 6: 'double', 7: 'bytes', 8: 'string', 9: 'list', 10: 'compound', 11: 'ints'}


def typed(tag: tuple) -> object:
    """A tag with its types: `{name: [type, value]}`; the values of a list share one."""
    kind, value = tag
    if kind == 10:
        return {name: typed(inner) if inner[0] == 10 else [KIND[inner[0]], typed(inner)] for name, inner in (value.items() if isinstance(value, dict) else value)}
    if kind == 9:
        inner, items = value
        return [KIND.get(inner, 'end'), [typed((inner, item)) for item in items]]
    return value.hex() if isinstance(value, bytes) else value


def records(world: Path) -> dict:
    found: dict[str, list] = {}
    for key, value in leveldb_read.read_db(world / 'db').items():
        if key.startswith(b'actorprefix'):
            record = typed(le_nbt.read(value)[1])
            tags = [text for text in record.get('Tags', ['list', ['string', []]])[1][1]]
            name = tags[0] if tags and tags[0] != 'many' else record['identifier'][1]
            found.setdefault(name, []).append(record)
        elif len(key) in (9, 13) and key[-1] == 0x31:
            for _, tag in le_nbt.read_all(value):
                found.setdefault('block actors', []).append(typed(tag))
    return found


def drawn() -> list[str]:
    """The actors whose spawn draws something: groups by weight, gear from a table, or (without a word in the pack) health, speed and jump."""
    kinds = []
    for file in sorted(PACK.glob('*.json')):
        body = json.loads(re.sub(r'("(?:\\\\.|[^"\\\\])*")|//[^\n]*|/\*.*?\*/', lambda m: m[1] or '', file.read_text(encoding='utf-8-sig'), flags=re.S))['minecraft:entity']
        kind = body['description']['identifier'].split(':')[1]
        spawned = json.dumps((body.get('events') or {}).get('minecraft:entity_spawned', {}))
        if kind not in ALONE | {'player'} and body['description'].get('is_summonable') and (
                'randomize' in spawned or 'trigger' in spawned or 'minecraft:equipment"' in json.dumps(body) or 'range_min' in json.dumps(body.get('components', {}).get('minecraft:health', ''))):
            kinds.append(kind)
    return kinds


def extras() -> dict:
    env = os.environ
    many = ','.join(drawn()) if env.get('MANY') == 'drawn' else env.get('MANY')
    shared = {'many': many.split(','), 'times': int(env.get('TIMES', '250'))} if many else {
        'kinds': env['ONLY'].split(',') if env.get('ONLY') else sorted({path.stem for path in SUMMONS.glob('*.bin')} - ALONE)}
    return {'shared': shared, 'after': records, 'properties': {'difficulty': env.get('DIFFICULTY', 'normal')}}
