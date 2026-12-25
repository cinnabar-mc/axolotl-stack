"""Tables of the census of the mobs (docs/research/verification-backlog.md, M2) that need more than the script pack's own rows.

    python tools/bds-sweep/census_tables.py cadence | records | drawn | touches | hands | despawns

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


def notes(source: Path) -> dict:
    """The rows of a run by name, whichever player played them."""
    return {what: value for case in json.loads(source.read_text(encoding='utf-8')).values() for _, what, value in case['rows']}


def last_of(rows: list, what: str) -> object:
    return next((value for _, name, value in reversed(rows) if name == what), None)


def touches() -> None:
    """What a click did to each kind (the `touch` group), and what the two sessions of each part share."""
    sources, tables, unsure = [], [], []

    def part(name: str, read, times: int = 2) -> None:
        pair = runs(f'touch_{name}', times)
        sources.extend(pair)
        answers = [{key: read(rows) for key, rows in notes(source).items()} for source in pair]
        table = {}
        for key, value in answers[0].items():
            if any(other.get(key) != value for other in answers[1:]):
                unsure.append(f'{name}: {key} {[one.get(key) for one in answers]}')
            else:
                table[key] = value
        tables.append(lines(name, table))
        print(name, len(table))

    part('names', lambda rows: last_of(rows, 'name') == 'Tagged')
    part('leads', lambda rows: last_of(rows, 'held by') == 'player')
    part('ties', lambda rows: last_of(rows, 'the cow is held by') not in ('player', 'nothing', None))
    part('eggs', lambda rows: [one[:2] for one in last_of(rows, 'born') or []] or None)
    pair = runs('touch_breaks')
    sources.extend(pair)
    held: dict[str, dict] = {}
    for source in pair:
        for key, rows in notes(source).items():
            kind, far = key.split(', ')
            if last_of([row for row in rows if row[0] < 6], 'held by') == 'player' or any(row[2] == 'player' for row in rows if row[1] == 'held by'):
                held.setdefault(kind, {}).setdefault(far, []).append(last_of(rows, 'held by') == 'player')
    tables.append(lines('breaks', {kind: {far: answers[0] for far, answers in fars.items() if len(set(answers)) == 1} for kind, fars in held.items()}))
    unsure.extend(f'breaks: {kind} {far}' for kind, fars in held.items() for far, answers in fars.items() if len(set(answers)) > 1)
    for name in ('pairs', 'lambs'):
        pair = runs(f'touch_{name}')
        sources.extend(pair)
        born: dict[str, Counter] = {}
        for source in pair:
            for key, rows in notes(source).items():
                what = born.setdefault(key.rsplit(', ', 1)[0], Counter())
                young = last_of(rows, 'born') or []
                what['nothing' if not young else ' and '.join(sorted(f'{kind} {age}' if name == 'pairs' else str(colour) for kind, age, colour, *_ in young))] += 1
        tables.append(lines(name, {key: dict(what.most_common()) for key, what in born.items()}))
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_touches', 'mobs/touches.json', text, text.count('\n') - 14, sources,
           'one click of a survival player on a grown mob of each kind that has the rule: names, a renamed name tag (whether it took the name); leads, a lead (whether the player leads it then); ties, an empty '
           'hand, sneaking, with a led cow (whether the cow hangs on it then); eggs, its own spawn egg (what came); breaks, the player put so far from the feet of a mob it leads (whether the lead holds); '
           'pairs, two of a kind fed one after the other, 120 ticks (what was there then, in how many trials); lambs, the same of sheep whose colours the player dyed (the colour of the lamb)')
    print('not the same twice:', *unsure, sep='\n  ')


def hands() -> None:
    """How far a click reaches, what mobs keep when they turn into others, what keeps them and what the dead leave (M4)."""
    sources, tables = [], []

    def both(group: str, read) -> dict:
        pair = runs(group)
        sources.extend(pair)
        first, second = (read(source) for source in pair)
        return {key: value for key, value in first.items() if second.get(key) == value}

    tables.append(lines('reach', {key: value for key, value in both('reach', notes).items() if isinstance(value, bool)}))
    changes = {}
    for source in runs('conversions'):
        for name, case in json.loads(source.read_text(encoding='utf-8')).items():
            before, *after = [value for _, what, value in case['rows'] if what == 'here' and value]
            was = before[0].split(' | ')
            become = sorted({one for state in after for one in state if not one.startswith(('zombie |  |  | ',)) and one != before[0]})
            if become:
                changes[name] = {'from': was, 'into': [one.split(' | ') for one in become]}
    sources.extend(runs('conversions'))
    tables.append(lines('conversions', changes))
    left = {}
    for source in runs('leftovers'):
        for name, case in json.loads(source.read_text(encoding='utf-8')).items():
            if (what := last_of(case['rows'], 'left')) is not None and not case.get('errors'):
                left.setdefault(name, []).append(what)
    sources.extend(runs('leftovers'))
    # Leather and the like are drawn: what every session shows.
    tables.append(lines('leftovers', {name: sorted(set(ways[0]).intersection(*ways[1:])) for name, ways in left.items()}))
    kept = notes(runs('kept', 1)[0])
    sources.extend(runs('kept', 1))
    tables.append(lines('kept', kept))
    foxes = json.loads(runs('pounce', 1)[0].read_text(encoding='utf-8'))
    sources.extend(runs('pounce', 1))
    leaps = [leap for case in foxes.values() for _, what, value in case['rows'] if what == 'leaps' for leap in value]
    hurt = [one for case in foxes.values() for _, what, value in case['rows'] if what == 'hurt' for one in value or []]
    tables.append(lines('pounces', {'highest': max(leaps), 'least': min(leaps), 'leaps': len(leaps), 'hurt': hurt}))
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_hands', 'mobs/hands.json', text, text.count('\n') - 8, sources,
           'reach: whether a click or a blow counted, by the distance from the eye to the box, or (its place) to the feet; conversions: [kind, name, command tags, worn helmet and sword] before and after a mob '
           'turns into another; leftovers: what lies there 30 ticks after one that carries a thing died, both sessions; kept: the ticks until a mob 60 to 134 blocks from the only player was gone, or stays (2,400 ticks); pounces: how high foxes rose at chickens and what hurt them')
    print(len(changes), 'changes;', len(kept), 'kept')


def despawns() -> None:
    """When mobs of each kind were taken away, by their distance from the only player (M5)."""
    sources, tables = [], []
    for label, name in (('gone_4', 'simulation distance 4'), ('gone_12', 'simulation distance 12')):
        pair = runs(label)
        sources.extend(pair)
        table: dict[str, dict[str, list]] = {}
        for source in pair:
            for _, kind, value in json.loads(source.read_text(encoding='utf-8'))['gone']['rows']:
                if kind == 'places not loaded':
                    continue
                ring, _, gone, *how = value
                # One that died or turned into another was not taken away.
                if not how:
                    table.setdefault(kind, {}).setdefault(ring, []).append(gone)
        for rings in table.values():
            for ring, ticks in rings.items():
                rings[ring] = sorted(ticks, key=lambda tick: (tick is None, tick))
        tables.append(lines(name, table))
        print(name, len(table), 'kinds')
        for ring in sorted({ring for rings in table.values() for ring in rings}):
            every = [tick for rings in table.values() for tick in rings.get(ring, [])]
            print('  ', ring, len(every), 'gone', sum(tick is not None for tick in every), 'first', min((tick for tick in every if tick is not None), default=None))
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_despawns', 'mobs/despawns.json', text, text.count('\n') - 5, sources,
           'every kind with `minecraft:despawn`, spawned by a script in glass pens around a still creative player: by ring of distance in blocks, the tick each was gone, null for one still there after 2,600')


if __name__ == '__main__':
    {'touches': touches, 'hands': hands, 'despawns': despawns, 'cadence': cadence, 'records': records, 'drawn': drawn}[sys.argv[1]]()
