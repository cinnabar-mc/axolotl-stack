"""Tables of the census of the mobs (docs/research/verification-backlog.md, M2) that need more than the script pack's own rows.

    python tools/bds-sweep/census_tables.py cadence | records | drawn

`cadence` reads the packets of the last two `cadence` runs, `records` and `drawn` the saved actors of the last two `records` runs (labels
`records` and `records_many`; `technical/scenarios/records.py`). Each writes one file of `crates/unastar-data/data/measured/mobs/`.
"""

from __future__ import annotations

import json
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from backlog_tables import commit, runs  # noqa: E402
from replication_fixture import Reader, packets  # noqa: E402

def lines(name: str, table: dict) -> str:
    """A JSON object, one entry a line."""
    body = ',\n'.join(f'  {json.dumps(key)}: {json.dumps(value, separators=(",", ":"))}' for key, value in sorted(table.items()))
    return f' {json.dumps(name)}: {{\n{body}\n }}'


EYE = (0.5, -60 + 1.62, 0.5)


def marked(capture: Path):
    """The actor packets, each with the tick of the mark before it."""
    ticks = []
    for line in capture.read_text(encoding='utf-8').splitlines():
        record = json.loads(line)
        if record['dir'] == 's2c' and record['id'] == 9 and (found := re.search(rb'mark tick (\d+) ', bytes.fromhex(record['hex']))):
            ticks.append((record['t_ms'], int(found[1])))
        elif record['dir'] == 's2c' and record['id'] in (13, 111):
            ticks.append((record['t_ms'], None))
    now = -1
    of = []
    for _, tick in ticks:
        if tick is None:
            of.append(now)
        else:
            now = tick
    actors = [(t, one) for t, one in packets(capture) if one['kind'] in ('add', 'delta')]
    assert len(actors) == len(of)
    return zip(of, (one for _, one in actors))


def cadence() -> None:
    sources = runs('cadence')
    seen: dict[str, dict[int, list[float]]] = defaultdict(lambda: defaultdict(list))
    odd: Counter = Counter()
    for source in sources:
        where: dict[int, tuple[str, list]] = {}
        last: dict[int, tuple[int, bool]] = {}
        for tick, one in marked(source.with_suffix('') / 'BDSSweep' / 'packets.jsonl'):
            if one['kind'] == 'add':
                # The herds of a new world are not the run's.
                if abs(one['pos'][1] + 20) > 1.5:
                    continue
                where[one['rid']] = (one['type'].removeprefix('minecraft:'), list(one['pos']))
                last.pop(one['rid'], None)
                continue
            if one['rid'] not in where:
                continue
            kind, place = where[one['rid']]
            for axis, value in enumerate(one['pos']):
                if value is not None:
                    place[axis] = value
            before = last.get(one['rid'])
            last[one['rid']] = (tick, one['ground'])
            # The first update, and one that changes the ground contact, wait for nothing.
            if before is None or before[1] != one['ground'] or all(value is None for value in one['pos']):
                continue
            seen[kind][one['ticks']].append(math.dist(place, EYE))
            if tick - before[0] < one['ticks']:
                odd[kind] += 1
    table = {}
    for kind, bands in seen.items():
        # A minecart and a boat are told of 20 ticks once, before they move.
        table[kind] = {str(band): [round(min(far), 2), round(max(far), 2), len(far)] for band, far in sorted(bands.items())}
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_cadence', 'mobs/cadence.json', text, len(table), sources,
           'every actor let go 40 blocks up, 20, 40 and 60 blocks from a still creative player, and pushed a little every tick; of its position updates but the first and those that '
           'change its ground contact: the ticks each says it stands for, with the least and the greatest distance from the eye to the place it tells, and how many there were')
    print(len(table), 'kinds; updates that came earlier than they say:', dict(odd))


# What a record says of the place and the moment, not of the mob.
MOMENT = {'Pos', 'Rotation', 'Motion', 'UniqueID', 'Tags', 'internalComponents', 'OnGround', 'FallDistance'}


def world_of(source: Path) -> dict[str, list[dict]]:
    return {what: value for _, what, value in json.loads(source.read_text(encoding='utf-8'))['world']['rows']}


FIELDS = ['Base', 'Current', 'DefaultMax', 'DefaultMin', 'Max', 'Min']


def short(record: dict) -> dict:
    """The attributes as {name: [their six numbers]}, those with modifiers with their list behind."""
    if 'Attributes' not in record:
        return record
    out = {}
    for one in record['Attributes'][1][1]:
        more = {name: value for name, value in one.items() if name not in (*FIELDS, 'Name')}
        out[one['Name'][1]] = [float(f'{one[field][1]:.9g}') for field in FIELDS] + ([more] if more else [])
    return {**record, 'Attributes': out}


def differs(one: dict, two: dict | None) -> set[str]:
    return {name for name in one.keys() | (two or {}).keys() if one.get(name) != (two or {}).get(name)}


def records() -> None:
    sources = runs('records')
    first, second = (world_of(source) for source in sources)
    named = {name: short(record[0]) for name, record in first.items() if ':' not in name and name != 'block actors'
             and (not name.endswith(', named') or name.split(',')[0] in ('cow', 'zombie', 'villager', 'armor_stand', 'npc'))}
    # The tags nine in ten living records share, and their values.
    living = [record for record in named.values() if 'DeathTime' in record]
    common = {}
    for name in sorted({name for record in living for name in record} - MOMENT):
        value, count = Counter(json.dumps(record.get(name)) for record in living).most_common(1)[0]
        if value != 'null' and count > len(living) * 0.6:
            common[name] = json.loads(value)
    table = {}
    for name, record in named.items():
        other = short(second.get(name, [{}])[0])
        entry = {'is': {tag: value for tag, value in record.items() if tag not in MOMENT and common.get(tag) != value}}
        if lacks := sorted(common.keys() - record.keys()):
            entry['lacks'] = lacks
        # Drawn, or a clock.
        if varies := sorted(differs(record, other) - MOMENT):
            entry['varies'] = varies
        table[name] = entry
    text = '{\n "common": ' + json.dumps(common, separators=(',', ':')) + ',\n' + lines('records', table) + '\n}\n'
    commit('mob_records', 'mobs/records.json', text, len(table), sources,
           'the actor records BDS saved, tag by tag with its NBT type: every actor /summon makes, as it comes, by its birth event and named, 158 ticks old, and some that hold, wear or remember '
           'something, 40 to 60 ticks old. `Attributes` is {name: [Base, Current, DefaultMax, DefaultMin, Max, Min, the rest]}, all floats. `common` is what most living ones share; `is` differs from it, `lacks` is not there, `varies` was another in the second session')
    print(len(table), 'records,', len(text) // 1024, 'KB')


def quantiles(values: list[float]) -> list[float]:
    """The least, each tenth and the greatest."""
    values = sorted(values)
    return [round(values[round(part * (len(values) - 1) / 10)], 5) for part in range(11)]


def drawn() -> None:
    """What spawns draw: of each kind, how many of all came with each value of what is not always the same."""
    sources = runs('records_many')
    counts: dict[str, dict[str, Counter]] = defaultdict(lambda: defaultdict(Counter))
    scales: dict[str, dict[str, list]] = defaultdict(lambda: defaultdict(list))
    many: Counter = Counter()
    for source in sources:
        for _, actors in world_of(source).items():
            for one in actors:
                if ['many'] != one.get('Tags', [0, [0, []]])[1][1]:
                    continue
                kind = one['identifier'][1].removeprefix('minecraft:')
                many[kind] += 1
                here = counts[kind]
                for tag in ('IsBaby', 'Variant', 'MarkVariant', 'Color', 'Color2', 'SkinID', 'Strength', 'Size', 'IsIllagerCaptain', 'Chested', 'IsTamed'):
                    if tag in one:
                        here[tag][str(one[tag][1])] += 1
                for name, (_, value) in one.get('properties', {}).items():
                    here[name][str(value)] += 1
                for name in one.get('definitions', [0, [0, []]])[1][1][1:]:
                    here['definitions'][name] += 1
                for slot, tag in [('Mainhand', 'Mainhand'), ('Offhand', 'Offhand'), *(((f'Armor {n}'), 'Armor') for n in range(5))]:
                    items = one.get(tag, [0, [0, []]])[1][1]
                    at = int(slot[-1]) if tag == 'Armor' else 0
                    if at < len(items):
                        item = items[at]
                        here[slot][(item['Name'][1].removeprefix('minecraft:') or 'nothing') + (' enchanted' if 'ench' in item.get('tag', {}) else '')] += 1
                for attribute in one.get('Attributes', [0, [0, []]])[1][1]:
                    scales[kind][attribute['Name'][1].removeprefix('minecraft:')].append(attribute['Base'][1])
    table = {}
    for kind, tags in counts.items():
        entry: dict = {'many': many[kind]}
        for tag, values in tags.items():
            if len(values) > 1 or sum(values.values()) < many[kind] or tag == 'definitions' and set(values.values()) != {many[kind]}:
                entry[tag] = dict(values.most_common())
        for name, values in scales[kind].items():
            different = Counter(values)
            if 1 < len(different) <= 30:
                entry[name] = {f'{value:g}': n for value, n in sorted(different.items())}
            elif len(different) > 30:
                entry[f'{name}, tenths'] = quantiles(values)
        if len(entry) > 1:
            table[kind] = entry
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_draws', 'mobs/draws.json', text, len(table), sources,
           'each kind whose spawn draws something, 250 a session, saved within 80 ticks: how many came with each value of a tag that was not the same for all, with each word of `definitions` '
           '(added and taken groups), each item in a slot; of an attribute the counts by base value, or where there are more than 30 the least, each tenth and the greatest')
    print(len(table), 'kinds,', len(text) // 1024, 'KB; spawned', dict(many))


if __name__ == '__main__':
    {'cadence': cadence, 'records': records, 'drawn': drawn}[sys.argv[1]]()
