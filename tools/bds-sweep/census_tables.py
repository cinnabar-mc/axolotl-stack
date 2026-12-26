"""Tables of the census of the mobs (docs/research/verification-backlog.md, M2) that need more than the script pack's own rows.

    python tools/bds-sweep/census_tables.py cadence | records | drawn | touches | hands | despawns | biomes | rates | spoils | crossbows | barter | witches | clutches | shuns | captains | gilded | flyers | golems | volleys

`cadence` reads the packets of the last two `cadence` runs, `records` and `drawn` the saved actors of the last two `records` runs (labels
`records` and `records_many`; `technical/scenarios/records.py`). Each writes one file of `crates/unastar-data/data/measured/mobs/`.
"""

from __future__ import annotations

import json
import math
import re
import struct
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


def lambs(source: Path) -> dict[str, Counter]:
    """The colours of the lambs of a `touch_lambs` run by their parents' dyes. A script sees no colour on a lamb: they are in
    each player's `AddActor` packets, whose scenes of 130 ticks follow each other from its first sheep on."""
    found: dict[str, Counter] = defaultdict(Counter)
    run = json.loads(source.read_text(encoding='utf-8'))
    for i, case in enumerate(run.values()):
        name = 'BDSSweep' if i == 0 else f'Placer{i}'
        scenes = [what for _, what, _ in case['rows']]
        began = None
        for line in (source.with_suffix('') / name / 'packets.jsonl').read_text(encoding='utf-8').splitlines():
            record = json.loads(line)
            packet = bytes.fromhex(record['hex']) if record['dir'] == 's2c' and record['id'] == 13 else b''
            if b'minecraft:sheep' not in packet:
                continue
            reader = Reader(packet)
            reader.varint(), reader.zigzag(), reader.varint(), reader.string()
            x, _, z = (reader.f32() for _ in range(3))
            # Beside its own player only.
            if abs(x - (8 + 20 * (i % 4))) > 6 or abs(z - (10 + 20 * (i // 4))) > 6:
                continue
            began = began or record['t_ms']
            # Actor data: 2 the variant (int), 3 the colour (byte), 38 the scale (float).
            colour = re.search(rb'\x02\x02\x02.\x03\x00\x00(.)', packet, re.S)
            scale = re.search(rb'\x26\x03\x03(....)', packet, re.S)
            n = int((record['t_ms'] - began) / 6500)
            if colour and scale and struct.unpack('<f', scale[1])[0] < 0.9 and n < len(scenes):
                found[scenes[n].rsplit(', ', 1)[0]][str(colour[1][0])] += 1
    return found


def touches() -> None:
    """What a click did to each kind (the `touch` group), and what the two sessions of each part share."""
    sources, tables, unsure = [], [], []

    # /summon and a script know these by an old name and make the new one: that is what came, not a baby. A trader brings its llamas.
    aliases = ('villager', 'zombie_villager', 'wandering_trader')

    def part(name: str, read, times: int = 2) -> None:
        pair = runs(f'touch_{name}', times)
        sources.extend(pair)
        answers = [{key: read(rows) for key, rows in notes(source).items() if name not in ('eggs', 'names') or key not in aliases} for source in pair]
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
    for name in ('pairs',):
        pair = runs(f'touch_{name}')
        sources.extend(pair)
        born: dict[str, Counter] = {}
        for source in pair:
            for key, rows in notes(source).items():
                what = born.setdefault(key.rsplit(', ', 1)[0], Counter())
                young = last_of(rows, 'born') or []
                what['nothing' if not young else ' and '.join(sorted(f'{kind} {age}' for kind, age, *_ in young))] += 1
        tables.append(lines(name, {key: dict(what.most_common()) for key, what in born.items()}))
    pair = runs('touch_lambs')
    sources.extend(pair)
    colours: dict[str, Counter] = defaultdict(Counter)
    for source in pair:
        for dyes, counts in lambs(source).items():
            colours[dyes].update(counts)
    tables.append(lines('lambs', {dyes: dict(counts.most_common()) for dyes, counts in colours.items()}))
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
                came = [tick for tick, what, value in case['rows'] if what == 'here' and value]
                changes.setdefault(name, {'from': was, 'into': [one.split(' | ') for one in become], 'after': []})['after'].append(came[1] - came[0] if len(came) > 1 else None)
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
    # A script tames no horse; and one zombie in ten picks a thing up at all.
    kept = {key: value for key, value in notes(runs('kept', 1)[0]).items() if not key.startswith(('horse', 'zombie, picked'))}
    sources.extend(runs('kept', 1))
    tables.append(lines('kept', kept))
    built = both('wither_build', notes)
    tables.append(lines('withers', {key: {'at': value[0][0] if value[0] else None, 'last skull': value[2]} for key, value in built.items()}))
    peace = notes(runs('wither_peaceful', 1)[0])
    sources.extend(runs('wither_peaceful', 1))
    tables.append(lines('withers on peaceful', {key: {'at': value[0][0] if value[0] else None, 'last skull': value[2]} for key, value in peace.items() if key.startswith('standing, skull') and 'dispenser' in key}))
    foxes = json.loads(runs('pounce', 1)[0].read_text(encoding='utf-8'))
    sources.extend(runs('pounce', 1))
    leaps = [leap for case in foxes.values() for _, what, value in case['rows'] if what == 'leaps' for leap in value]
    hurt = [one for case in foxes.values() for _, what, value in case['rows'] if what == 'hurt' for one in value or []]
    tables.append(lines('pounces', {'highest': max(leaps), 'least': min(leaps), 'leaps': len(leaps), 'hurt': hurt}))
    pair = runs('hands')
    sources.extend(pair)
    meals: list[dict] = []
    for source in pair:
        table: dict[str, dict] = {}
        for name, rows in notes(source).items():
            if not (found := re.fullmatch(r'(\w+), (grown and hurt|young), fed (\w+) (?:three times|twice)', name)):
                continue
            kind, age, food = found.groups()
            at = lambda what, tick: next((value for when, name, value in reversed(rows) if name == what and when <= tick), None)  # noqa: E731
            mob = f'{kind} 0'
            # Before the first click and well after each: its health, and what is left in the hand.
            ticks = [5, 13, 23, 34][:4 if age != 'young' else 3]
            health = [value['health'] if isinstance(value := at(mob, tick), dict) else None for tick in ticks]
            left = [(at('carried', tick) or {}).get('0', 'nothing') for tick in ticks]
            table.setdefault(kind, {'food': food})[age] = {'health': health, 'left': left}
        meals.append(table)
    tables.append(lines('fed', {kind: {**{'food': one['food']}, **{age: one[age] for age in ('grown and hurt', 'young') if one.get(age) == meals[1].get(kind, {}).get(age)}} for kind, one in meals[0].items()}))
    collars = {}
    for name, rows in notes(pair[0]).items():
        if re.fullmatch(r"(its own|another's) (wolf|cat), dyed", name):
            collars[name.removesuffix(', dyed')] = any(isinstance(value, dict) and value.get('color') == 11 for _, _, value in rows)
    tables.append(lines('collars', collars))
    bones = tamed = 0
    for source in pair:
        for name, rows in notes(source).items():
            if name.startswith('taming a wolf'):
                left = [value.get('0', 'bone*0') for _, what, value in rows if what == 'carried']
                bones += 16 - min(int(one.split('*')[1]) for one in left)
                tamed += any(value.get('tamed') for _, what, value in rows if what.startswith('wolf') and isinstance(value, dict))
    tables.append(lines('taming', {'wolf, bone': {'fed': bones, 'tamed': tamed}}))
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_hands', 'mobs/hands.json', text, text.count('\n') - 8, sources,
           'reach: whether a click or a blow counted, by the distance from the eye to the box, or (its place) to the feet; conversions: [kind, name, command tags, worn helmet and sword] before and after a mob '
           'turns into another; leftovers: what lies there 30 ticks after one that carries a thing died, both sessions; kept: the ticks until a mob 60 to 134 blocks from the only player was gone, or stays (2,400 ticks); pounces: how high foxes rose at chickens and what hurt them; withers: where one came after the last skull, from the corner of the foot of the T, and what is then in the cell of that skull; fed: the health of a mob before and after two or three meals ten ticks apart, and what is left of eight; collars: whether a blue dye coloured the collar of the pet of the player and of another one; taming: bones fed to wild wolves')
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
                # These teleport, fly or hop out of their pens: where they were is not known. An endermite dies of its age.
                if kind in ('enderman', 'vex', 'ghast', 'happy_ghast', 'blaze', 'magma_cube', 'slime', 'endermite') and ring in ('20 to 30.5', '37 to 43.3', '56 to 100'):
                    continue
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
           'every kind with `minecraft:despawn` (those that leave a pen far off only), spawned by a script in glass pens around a still creative player: by ring of distance in blocks, the tick each was gone, null for one still there after 2,600')


def biomes() -> None:
    """What comes by itself in each biome, by day and by night (M5)."""
    sources, table = [], defaultdict(lambda: defaultdict(list))
    for first in (0, 9, 18, 26):
        source = runs(f'biomes_{first}', 1)[0]
        sources.append(source)
        batches: dict[tuple, int] = Counter()
        for tick, what, away in json.loads(source.read_text(encoding='utf-8'))['biomes']['rows']:
            biome, time, kind, on, cause = what.split(', ')
            # Riders and what splits or is laid are no spawns of their own.
            if cause == 'Spawned' and biome != '?':
                batches[f'{biome}, {on}, {time}', kind, tick] += len(away)
        for (where, kind, _), many in batches.items():
            table[where][kind].append(many)
    out = {where: {kind: sorted(groups, reverse=True) for kind, groups in sorted(kinds.items())} for where, kinds in table.items() if sum(map(len, kinds.values())) >= 8}
    text = '{\n' + lines('places', out) + '\n}\n'
    commit('mob_biomes', 'mobs/biomes.json', text, len(out), sources,
           'a still creative player on a floor of 113 x 113 blocks at y 150 over the place /locate names, 900 ticks at midnight and 900 at noon; everything that came by itself on the floor, by the biome it '
           'stood in, the block under it and the time: how many of a kind in each tick any came; taken away at once')
    print(len(out), 'places,', sum(len(groups) for kinds in out.values() for groups in kinds.values()), 'groups')


def every_run(name: str, count: int = 2):
    """(run, scene, its rows) of the last runs of `name`."""
    for source in runs(name, count):
        for scene, case in json.loads(source.read_text(encoding='utf-8')).items():
            # A command that found nothing to do is no failure.
            if errors := [one for one in case.get('errors') or [] if 'air' not in one.split('no effect: setblock')[-1]]:
                raise SystemExit(f'{source.name}, {scene}: {errors[:3]}')
            yield source, scene, case['rows']


def crossbows() -> None:
    """When a pillager and a piglin that stand shoot, and what an arrow costs (M8)."""
    table: dict[str, dict] = {}
    for _, scene, rows in every_run('crossbows'):
        shots = [tick for tick, what, _ in rows if what == 'arrow']
        hits = Counter(value[0] for _, what, value in rows if what == 'hurt')
        born = next(tick for tick, what, _ in rows if what == 'stands') - 1
        row = table.setdefault(scene, {'first': [], 'shots': [], 'between': [], 'hits': Counter()})
        row['first'] += [shots[0] - born] if shots else []
        row['shots'].append(len(shots))
        row['between'] = sorted({*row['between'], *(b - a for a, b in zip(shots, shots[1:]))})
        row['hits'] += hits
    for row in table.values():
        row['hits'] = dict(sorted(row['hits'].items()))
    text = '{\n' + lines('crossbows', table) + '\n}\n'
    commit('mob_crossbows', 'mobs/crossbows.json', text, len(table), runs('crossbows'),
           'a pillager 3 to 12 blocks from an iron golem and a piglin (in the Nether) from a wither skeleton, none of which can walk, for 1,300 ticks with a plain or an enchanted crossbow: the tick of the first shot '
           'after it appeared, how many shots, the ticks there were between two, and what the arrows cost; an arrow over 3 blocks is gone before a script sees it')
    for scene, row in table.items():
        print(scene, row)


def barter() -> None:
    """What piglins do with gold and what they give for it (M8)."""
    goods: dict[str, Counter] = defaultdict(Counter)
    after: Counter = Counter()
    struck: dict[str, Counter] = defaultdict(Counter)
    other: dict[str, set] = defaultdict(set)
    for label in ('barter', 'barter_struck'):
        for _, scene, rows in every_run(label):
            name, *rest = scene.split(', ')
            told = [(what, value) for _, what, value in rows if what in ('gives', 'end', 'holds')]
            if name == 'gold ingot' and (not rest or rest[0].isdigit()):
                for what, value in told:
                    if what == 'gives':
                        after[value[0]] += 1
                        for stack in value[1]:
                            item, many = stack.split('*')
                            goods[item][int(many)] += 1
            elif name == 'gold ingot':
                gave = [what for what, _ in told if what != 'holds']
                for i, (what, value) in enumerate((w, v) for w, v in told if w != 'holds'):
                    if what == 'end':
                        struck[rest[0]]['gives' if i and gave[i - 1] == 'gives' else 'keeps' if value[0] == 'taken' else 'leaves it'] += 1
            else:
                other[scene] |= {('in the off hand' if 'slot.weapon.offhand' in value else 'in no hand') if what == 'holds' else value[0] for what, value in told if what != 'gives'}
    text = '{\n' + ',\n'.join([
        ' "ticks": ' + json.dumps(dict(after)),
        lines('goods', {item: dict(sorted(counts.items())) for item, counts in goods.items()}),
        lines('hurt', {name: dict(sorted(row.items())) for name, row in struck.items()}),
        lines('other', {name: sorted(row) for name, row in other.items()})]) + '\n}\n'
    commit('mob_barter', 'mobs/barter.json', text, sum(after.values()), [*runs('barter'), *runs('barter_struck')],
           'grown piglins in glass cells in the Nether, each given an ingot on the floor every 200 ticks: the ticks from the taking to the goods, how often how many of each item came, what one hurt by nobody or by a cow '
           '(before, as it takes the ingot, 60 ticks later) does, and whether it takes other things and holds them')
    print(sum(after.values()), 'trades', dict(after))
    for name, row in struck.items():
        print(name, dict(row))


def witches() -> None:
    """When a witch throws and drinks (M8)."""
    table: dict[str, dict] = {}
    for _, _, rows in every_run('witches'):
        for _, name, told in rows:
            scene = name.rsplit(', ', 1)[0]
            row = table.setdefault(scene, {'throws': [], 'player': Counter(), 'drinks': [], 'got': Counter(), 'left': Counter()})
            row['throws'].append([tick for tick, what, _ in told if what == 'throws'])
            has: set = set()
            since = None
            for tick, what, value in told:
                if what == 'player has':
                    now = {one.split()[0] for one in value}
                    row['player'].update(now - has)
                    has = now
                elif what == 'holds a potion':
                    if value:
                        since = tick
                    elif since:
                        row['drinks'].append([since, tick - since])
                        since = None
                elif what == 'witch' and isinstance(value, dict):
                    row['got'].update(set(value['effects']) - {'poison'} - row.setdefault('_', set()))
                    row['_'] = set(value['effects'])
                elif what == 'lies there' and tick > 1:
                    row['left'].update(value)
            row.pop('_', None)
    text = '{\n' + lines('witches', {scene: {key: dict(sorted(value.items())) if isinstance(value, Counter) else value for key, value in row.items()} for scene, row in table.items()}) + '\n}\n'
    commit('mob_witches', 'mobs/witches.json', text, len(table), runs('witches'),
           'a witch that cannot walk 3 to 10 blocks from a still survival player for 254 ticks: the ticks its potions appeared at, what the player got from them, the ticks it held a potion of its own from and for how long, '
           'what that gave it, and what potions lay there afterwards; set alight, hurt to 8 health, or killed as it drinks')
    for scene, row in table.items():
        print(scene, {key: value if key != 'throws' else value[:3] for key, value in row.items()})


def clutches() -> None:
    """How long eggs are stomped, how slimes float and how far a blow throws (M8)."""
    eggs, floats, blows = defaultdict(list), {}, {}
    for _, scene, rows in every_run('clutches'):
        if ' and eggs' in scene:
            broken = [tick for tick, what, value in rows if what == 'eggs' and value == 'air']
            # The tick it was within its goal's 1.14 blocks (told in fifths of a block).
            near = [tick for tick, what, value in rows if what == 'far off' and value <= 1.2]
            left = [value.split('turtle_egg_count=')[1].split('_')[0] for _, what, value in rows if what == 'eggs' and value != 'air']
            eggs[scene.split(' and ')[0]].append([broken[0] - near[0] if broken and near else None, left])
        elif ' in ' in scene:
            floats[scene] = [value[0] for _, what, value in rows if what == 'at'][::10]
        elif ' hits' in scene:
            row = blows.setdefault(scene.split(' hits')[0], {'hits': 0, 'up': Counter()})
            for _, what, value in rows:
                if what == 'hit':
                    row['hits'] += 1
                    row['up'][json.dumps([up for _, up in value[1][:6]])] += 1
    for row in blows.values():
        assert len(row['up']) == 1, row
        row['up'] = json.loads(next(iter(row['up'])))
    text = '{\n' + ',\n'.join([lines('eggs', eggs), lines('floats', floats), lines('blows', blows)]) + '\n}\n'
    commit('mob_clutches', 'mobs/clutches.json', text, len(eggs) + len(floats) + len(blows), runs('clutches'),
           'mobs in glass pens at night: `eggs` the ticks from within 1.2 blocks of a clutch of four to its end and the counts it had before, for each mob; `floats` how high above the floor a middle slime put a block up '
           'in a pool of four is, every tenth tick; `blows` how high a villager is above the floor on the tick a blow of the mob hurts it and the five after')
    print(dict(eggs), floats, blows, sep='\n')


def shuns() -> None:
    """Which blocks hoglins, piglins and brutes keep away from (M8)."""
    near = defaultdict(lambda: defaultdict(list))
    for _, scene, rows in every_run('hoglins_apart', 4):
        kind, block = scene.split(', ')
        far = [value for _, what, value in rows if what == 'at' and value is not None]
        # What the first runs called a pot with a fungus was an empty one.
        near[kind][{'a pot with warped fungus': 'an empty flower pot'}.get(block, block)].append(round(sum(one < 8 for one in far) / len(far), 2))
    table = {kind: {block: sorted(shares) for block, shares in blocks.items()} for kind, blocks in near.items()}
    text = '{\n' + lines('near', table) + '\n}\n'
    commit('mob_shuns', 'mobs/shuns.json', text, sum(map(len, table.values())), runs('hoglins_apart', 4),
           'one of each two blocks from a block at the end of a lane of 20 in the Nether, for 600 ticks: the share of the time it was less than 8 blocks from it, in each of four sessions')
    for kind, blocks in table.items():
        print(kind, blocks)


def captains() -> None:
    """What a captain wears and what illagers leave (M8)."""
    table: dict[str, dict] = {}
    for _, scene, rows in every_run('captains'):
        row = table.setdefault(scene.replace('minecraft:', ''), {'captain': None, 'banner': None, 'killed': 0, 'left': Counter()})
        row['captain'], row['banner'] = last_of(rows, 'captain'), last_of(rows, 'banner in')
        for _, what, value in rows:
            if what == 'leaves':
                row['killed'] += 1
                row['left'].update({one.split('*')[0] for one in value})
    for row in table.values():
        row['left'] = dict(sorted(row['left'].items()))
    text = '{\n' + lines('captains', table) + '\n}\n'
    commit('mob_captains', 'mobs/captains.json', text, len(table), runs('captains'),
           'illagers brought by an event of their definition and killed by a script, by nobody: whether they are captains, where they wear a banner, how many were killed and how many of those left each item')
    for scene, row in table.items():
        print(scene, row)


def gilded() -> None:
    """What turns a piglin on a player (M8)."""
    table = defaultdict(list)
    for label in ('gilded_touch', 'gilded_gold', 'gilded_broken'):
        for _, _, rows in every_run(label):
            for _, scene, told in rows:
                if scene != '-' and 'pushed by a piston' not in scene:
                    table[scene.rsplit(', ', 1)[0]].append(next((tick for tick, what, _ in told if what == 'hurts' and tick > 31), None))
    text = '{\n' + lines('first_blow', table) + '\n}\n'
    commit('mob_gilded', 'mobs/gilded.json', text, len(table), [*runs('gilded_touch'), *runs('gilded_gold'), *runs('gilded_broken')],
           'a grown piglin (or what the name says) four blocks from a survival player who wears a golden helmet unless the name says otherwise, who does what the name says at tick 30: the tick of the first blow after that, null for none in 174')
    for scene, row in table.items():
        print(scene.ljust(40), row)


def rates() -> None:
    """When chance took each of some ninety of every kind (M5)."""
    sources, gone = runs('gone_rates', 5), defaultdict(list)
    for source in sources:
        for _, kind, value in json.loads(source.read_text(encoding='utf-8'))['gone']['rows']:
            if kind != 'places not loaded' and len(value) == 3:
                gone[kind].append(value[2])
    text = '{\n' + lines('gone', {kind: sorted(ticks, key=lambda tick: (tick is None, tick)) for kind, ticks in gone.items()}) + '\n}\n'
    commit('mob_despawn_rates', 'mobs/despawn_rates.json', text, len(gone), sources,
           'every kind with `minecraft:despawn`, 18 a session in glass pens 56 to 100 blocks from a still creative player at simulation distance 12: the tick each was gone, null for one still there after 2,600')
    print(len(gone), 'kinds', {kind: (len(ticks), sum(tick is not None for tick in ticks)) for kind, ticks in gone.items()})


def spoils() -> None:
    """What a player's kill leaves and pays (M2)."""
    drops: dict[str, dict] = {}
    for source in runs('drops_kinds'):
        for case in json.loads(source.read_text(encoding='utf-8')).values():
            for _, kind, said in case['rows']:
                # What did not die on every try (the vex and the creaking have their ways) is no kill.
                if said['lived']:
                    print(kind, 'lived', said['lived'])
                row = drops.setdefault(kind, {'killed': 0, 'items': defaultdict(Counter)})
                row['killed'] += said['killed']
                for item, counts in said['items'].items():
                    row['items'][item].update({int(many): times for many, times in counts.items()})
    paid = defaultdict(list)
    for source in runs('spoils_orbs'):
        for case in json.loads(source.read_text(encoding='utf-8')).values():
            for _, kind, (total, _, left) in case['rows']:
                if left:
                    print(kind, 'orbs left', left)
                elif ' young' not in kind and kind in drops:
                    paid[kind].append(total)
    out = {kind: {'killed': row['killed'], 'items': {item: dict(sorted(counts.items())) for item, counts in sorted(row['items'].items())}} for kind, row in drops.items() if row['killed']}
    text = '{\n' + lines('drops', out) + ',\n' + lines('experience', {kind: sorted(each) for kind, each in paid.items()}) + '\n}\n'
    commit('mob_spoils', 'mobs/spoils.json', text, len(out), [*runs('drops_kinds'), *runs('spoils_orbs')],
           'every mob with health that /summon makes, killed by a player\'s blow: how many of each item lay there after how many of the kills, and what each of 24 more kills paid once every orb was taken')
    print(len(out), 'kinds,', len(paid), 'paid')


def flyers() -> None:
    """How fast flyers cruise, what bees do with hives and plants, and what allays do (M12)."""
    speeds: dict[str, list] = defaultdict(list)
    for label in ('flying', 'flying_effects'):
        for _, scene, rows in every_run(label):
            at = [value for _, what, value in rows if what == 'at']
            steps = sorted(math.hypot(b[0] - a[0], b[2] - a[2]) for a, b in zip(at, at[1:]))
            kind, how = scene.split(', ')
            if steps:
                speeds[kind if how.isdigit() else f'{kind}, {how}'].append([round(steps[int(0.9 * (len(steps) - 1))], 4), round(steps[-1], 4)])
    hives, grown = defaultdict(list), defaultdict(list)
    for _, scene, rows in every_run('hives'):
        if scene == 'over cocoa':
            # It fell off at once: there was no log beside it.
            continue
        if scene.startswith('over '):
            told = [value for _, what, value in rows if what == 'grew']
            grown[scene[5:]].append([len(told), sum(bool(above) for *_, above in told)])
        else:
            hives[re.sub(r', \d$', '', scene)].append([[tick, what, value] for tick, what, value in rows if tick < 3590])
    stings = defaultdict(list)
    for _, _, rows in every_run('stings'):
        for _, scene, told in rows:
            if scene == '-':
                continue
            # Only where all three were in when it happened does the hive answer for them.
            inside = min((tick for tick, what, value in told if what == 'bees outside' and value == 0 and tick < 110), default=None)
            later = [value for tick, what, value in told if what == 'bees outside' and inside and tick > inside]
            hurt = next((tick - 110 for tick, what, _ in told if what == 'hurt' and tick > 110), None)
            stings[scene.rsplit(', ', 1)[0]].append({'all in': inside is not None, 'most outside after': max(later, default=0), 'first sting': hurt})
    dancing, healing = defaultdict(list), defaultdict(list)
    for _, _, rows in every_run('allays'):
        for _, scene, told in rows:
            name = scene.rsplit(', ', 1)[0]
            if 'jukebox' in name:
                dancing[name].append(max(value for _, what, value in told if what == 'allays'))
            elif name.startswith('healing'):
                healing[name].append([[tick, value] for tick, what, value in told if what == 'health'][:6])
    text = '{\n' + ',\n'.join([lines('speeds', speeds), lines('hives', hives), lines('pollinated', grown), lines('robbed', stings), lines('allays', dancing), lines('healing', healing)]) + '\n}\n'
    commit('mob_flyers', 'mobs/flyers.json', text, sum(map(len, (speeds, hives, grown, stings, dancing, healing))), [*runs('flying'), *runs('flying_effects'), *runs('hives'), *runs('stings'), *runs('allays')],
           '`speeds`: the nine-tenths and the greatest horizontal step of a flight of 600 ticks in a glass hall, with Speed V and Slowness IV too; `hives`: how many bees are outside and how much honey there is, from tick 10 on (gone at '
           'tick 500); `pollinated`: how often a plant under three bees with nectar grew in 1,200 ticks, and how often a bee was right above it; `robbed`: a hive with three bees with nectar beside a survival player at tick 110; `allays`: how '
           'many there are after an amethyst shard with a jukebox playing so far above; `healing`: the health of a hurt one')
    print(dict(speeds), dict(grown), dict(dancing), sep='\n')
    for scene, row in stings.items():
        print(scene, row)


def golems() -> None:
    """What golems are built of and where they come (M14)."""
    said = [{x[1]: x[2] for case in json.loads(source.read_text(encoding='utf-8')).values() for x in case['rows']} for source in runs('golems')]
    assert said[0] == said[1]
    text = '{\n' + lines('built', said[0]) + '\n}\n'
    commit('mob_golems', 'mobs/golems.json', text, len(said[0]), runs('golems'),
           'a body with the pumpkin put on it last, by a player unless the name says otherwise: which golem came, its place from the corner of the block below the head (the copper block, the middle of the iron T, the upper snow) '
           'and its yaw; then what stands in that block\'s place and in the head\'s')
    print(len(said[0]), 'builds')


def uint(data: bytes, at: int) -> tuple[int, int]:
    """A variable-length number and where the next field is."""
    number = shift = 0
    while True:
        byte = data[at]
        at += 1
        number |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return number, at


def volleys() -> None:
    """When blazes, ghasts and snow golems shoot and show their charge (M14)."""
    table: dict[str, dict] = {}
    for source, scene, rows in every_run('volleys'):
        shots = [[tick, *value] for tick, what, value in rows if what == 'shot']
        row = table.setdefault(scene.split(',')[0], {'shots': 0, 'between': Counter(), 'from': [], 'shown': set()})
        row['shots'] += len(shots)
        row['between'].update(b[0] - a[0] for a, b in zip(shots, shots[1:]))
        row['from'] = sorted({*map(tuple, row['from']), *(tuple(one[2:5]) for one in shots)})
    for source in runs('volleys'):
        # The flag of a charge that shows (27) and the shots, by the server's packets, 50 ms a tick.
        kind = rid = on = start = None
        for line in (source.with_suffix('') / 'BDSSweep' / 'packets.jsonl').read_text(encoding='utf-8').splitlines():
            record = json.loads(line)
            if record['dir'] != 's2c' or record['id'] not in (13, 39):
                continue
            data = bytes.fromhex(record['hex'])
            _, at = uint(data, 0)
            now = round(record['t_ms'] / 50)
            if record['id'] == 13:
                _, at = uint(data, at)
                came, at = uint(data, at)
                size, at = uint(data, at)
                name = data[at:at + size].decode()[10:]
                if name in ('blaze', 'ghast'):
                    kind, rid, on, start = name, came, False, None
                elif 'fireball' in name and start is not None and not on:
                    table[kind]['shown'].add((start[1] - start[0], now - start[1]))
                    start = None
                continue
            of, at = uint(data, at)
            entries, at = uint(data, at)
            # Flags alone or first: key 0, the type twice, a number.
            if of != rid or entries > 9 or data[at:at + 3] != b'\x00\x07\x07':
                continue
            flags, _ = uint(data, at + 3)
            shows = bool(flags >> 1 >> 27 & 1) if not flags & 1 else not bool(flags >> 1 >> 27 & 1)
            if shows and not on:
                start = [now, None]
            elif on and not shows and start:
                start[1] = now
            on = shows
    out = {kind: {'shots': row['shots'], 'between': dict(sorted(row['between'].items())), 'from': row['from'], 'shown': sorted(row['shown'])} for kind, row in table.items()}
    text = '{\n' + lines('volleys', out) + '\n}\n'
    commit('mob_volleys', 'mobs/volleys.json', text, len(out), runs('volleys'),
           'one that cannot walk over a still survival player 8 to 50 blocks off (the snow golem: a zombie 4 blocks off): how many shots, the ticks between two, where they start from its feet (towards the player is -z) and, '
           'by the packets, for how many ticks its charge shows and how many later the first shot comes')
    for kind, row in out.items():
        print(kind, row)


if __name__ == '__main__':
    {'volleys': volleys, 'golems': golems, 'flyers': flyers, 'rates': rates, 'spoils': spoils, 'shuns': shuns, 'captains': captains, 'gilded': gilded, 'clutches': clutches, 'crossbows': crossbows, 'barter': barter, 'witches': witches, 'touches': touches, 'hands': hands, 'despawns': despawns, 'biomes': biomes, 'cadence': cadence, 'records': records, 'drawn': drawn}[sys.argv[1]]()
