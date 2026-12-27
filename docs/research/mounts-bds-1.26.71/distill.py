"""The committed table out of the recordings of `run.py`.

    python distill.py CAPTURES/gametest > crates/unastar/src/entity/mob/testdata/bds-1.26.71-mounts.json

Every arena of every `mounts-*.json` there is read; of an arena played again the last play counts, except where all plays add up
(rides, young, traps).
"""

import json
import sys
from collections import defaultdict
from pathlib import Path

runs = [json.loads(p.read_text(encoding='utf-8')) for p in sorted(Path(sys.argv[1]).glob('mounts-*.json'), key=lambda p: p.stat().st_mtime)]
last = {name: arena for run in runs for name, arena in run['arenas'].items() if not arena['errors']}
FAMILY = ('horse', 'donkey', 'mule', 'llama', 'trader_llama', 'zombie_horse', 'camel')


def notes(arena, *names):
    return [value for _, name, value in arena['notes'] if name in names]


def kind(entity):
    return entity['identifier'].removeprefix('minecraft:')


def stats(entity):
    base = {row['Name']: row for row in entity['Attributes']}
    get = lambda name: round(base[name]['Base'], 5) if name in base else None
    return [get('minecraft:health'), get('minecraft:movement'), get('minecraft:horse.jump_strength'), entity.get('Variant', 0), entity.get('MarkVariant', 0),
            entity.get('Strength', 0), base['minecraft:health']['DefaultMax']]


def steps(rows, axis):
    return [round(b[axis] - a[axis], 4) for a, b in zip(rows, rows[1:])]


out = defaultdict(dict)
starts, rides, ticks, throws = defaultdict(list), defaultdict(list), defaultdict(set), defaultdict(list)
fed, young, eggs = [], defaultdict(list), defaultdict(list)
thrown, bows, helmets, born = [], defaultdict(int), defaultdict(int), 0
for run in runs:
    records = run.get('records', {})
    for name, arena in run['arenas'].items():
        if arena['errors']:
            continue
        saved = notes(arena, 'saved')
        if name.startswith('temper rides '):
            mount = name.split()[2].split('@')[0]
            before = {e['UniqueID']: (e['Pos'], e['Temper']) for e in records[saved[0]] if 'Temper' in e}
            starts[mount] += [temper for _, temper in before.values()]
            # Pens of eleven blocks, in the order the riders were seated.
            order = sorted(before.values(), key=lambda one: (one[0][0] % 96 // 11, one[0][2] % 96 // 11))
            for n, all_rides in notes(arena, 'rides'):
                rides[mount].append([order[n][1], int(all_rides[0][2])])
                ticks[mount] |= {end - begin for begin, end, _ in all_rides if end < 2300}
            for one in saved[1:]:
                throws[mount] += [e['Temper'] - before[e['UniqueID']][1] for e in records[one] if e.get('UniqueID') in before and 'Temper' in e]
        if name.startswith(('wild hurt ', 'wild whole ')):
            temper = [[e['Temper'] for e in records[one] if 'Temper' in e][0] for one in saved]
            for n, (full, before, after, used, sat) in enumerate(notes(arena, 'fed')):
                fed.append([name.split(' ', 2)[2], full, before, after, temper[2 * n], temper[2 * n + 1], used, sat])
        if name.startswith('foals '):
            for one in saved:
                herd = [e for e in records[one] if 'Attributes' in e and kind(e) in FAMILY]
                small = [e for e in herd if e.get('IsBaby')]
                grown = [e for e in herd if not e.get('IsBaby')]
                if len(small) == 1 and one.startswith('born') and len(grown) == 2:
                    pair = [stats(e) for e in sorted(grown, key=kind, reverse=True)]
                    young[f'{kind(grown[0])} {kind(grown[1])}' if kind(grown[0]) >= kind(grown[1]) else f'{kind(grown[1])} {kind(grown[0])}'].append([*pair, stats(small[0])])
                if len(small) == 1 and one.startswith('egg'):
                    eggs[kind(small[0])].append([stats(grown[0]), stats(small[0])])
        if name.startswith('traps ') and (there := notes(arena, 'there')):
            thrown += [v for what, _, motion, _ in there[1] if what == 'skeleton_horse' for v in (motion[0], motion[2])]
            for e in records[saved[0]]:
                if kind(e) == 'skeleton':
                    born += 1
                    for item, tally in ((e['Mainhand'][0], bows), (e['Armor'][0], helmets)):
                        listed = item.get('tag', {}).get('ench', [])
                        if tally is bows or (item['Name'] == 'minecraft:iron_helmet' and not e['Armor'][1].get('Name')):
                            tally[f'{len(listed)} on one'] += 1
                            for one in listed:
                                tally[f'{one["id"]} {one["lvl"]}'] += 1

out['temper'] = {mount: {'starts': sorted(starts[mount]), 'first_ride': sorted(rides[mount]), 'ride_ticks': sorted(ticks[mount]), 'throw_adds': sorted(set(throws[mount]))}
                 for mount in starts}
out['fed'] = fed
out['young'], out['eggs'] = young, eggs
out['trap'] = {'skeletons': born, 'thrown': thrown, 'bows': dict(sorted(bows.items())), 'helmets': dict(sorted(helmets.items())),
               'sprung': sorted([*one[:1], one[1] is not None] for name, arena in last.items() if name.startswith('traps at ') for one in notes(arena, 'sprung'))}
for name, arena in last.items():
    speed = notes(arena, 'speed')
    if name.startswith('steer flat '):
        out['drive'][name[11:]] = {'speed': round(speed[0][0], 5), 'keys': {
            key: [[row[0], row[1], row[2]] for row in rows] for _, key, rows in arena['notes'] if key in ('F', 'B', 'L', 'FL', 'BR', 'fall F', 'fall L')}}
        tick = next(t for t, what, _ in arena['notes'] if what.startswith('F looking -60'))
        out['turn'][name[11:]] = [value[1] for t, value in arena['tracks']['mount']['rot'] if tick - 27 < t <= tick]
    if name.startswith(('steer ice', 'steer soul', 'steer water', 'steer lava')):
        out['floors'][name[6:]] = {key: steps(rows, 0 if key == 'L' else 2) for _, key, rows in arena['notes'] if key in ('F', 'B', 'L')}
    if name.startswith('steer steps '):
        out['steps'][name[12:]] = {key[5:]: rows[-1][1] for _, key, rows in arena['notes'] if key.startswith('step ')}
    if name == 'steer ghast':
        out['ghast'] |= {key: [steps(rows, axis) for axis in (0, 1, 2)] for _, key, rows in arena['notes'] if key in ('F 0', 'B 0', 'L 0', 'FL 0', 'BL 0')}
    if name == 'wire ghast up':
        out['ghast_wire'] = {key: rows for _, key, rows in arena['notes'] if isinstance(rows, list) and rows and isinstance(rows[0], list)}
    if name.startswith('wire silence'):
        out['silence'][name[13:] or 'donkey'] = {key: rows for _, key, rows in arena['notes'] if key.startswith('silent ')}
    if name.startswith('wire nods'):
        out['nods'][name[10:] or 'donkey'] = [[int(key[4:]), rows[-1][5]] for _, key, rows in arena['notes'] if key.startswith('nod ')]
    if (name.startswith('wire ') and 'jumps' in name) or name.startswith(('wire unnamed', 'wire falls')):
        out['jumps'][name[5:]] = {key: rows for _, key, rows in arena['notes'] if 'jump ' in key and isinstance(rows, list)}
    if name.startswith('camels armour '):
        out['armour'][name[14:]] = notes(arena, 'hit')
    if name.startswith('ghasts edge') or name.startswith('ghasts_rain held'):
        for height, count, seen in notes(arena, 'held'):
            out['heals'].setdefault(name.split(' ', 1)[1], []).append([height, [t for t, _ in seen[1:3]]])
    if name.startswith('llamas lost '):
        track = arena['tracks']['llama#2']['pos']
        far, _, rows = notes(arena, 'lost')[0]
        place = {t: at[2] for t, at in track}
        fastest = max((place[t + 1] - place[t] for t in place if t + 1 in place and t > 70), default=0)
        out['lost'][str(far)] = {'fastest': round(fastest, 3), 'came_back': abs(rows[-1][1] - rows[-1][2]) < 4}


def lines(value, depth):
    if depth == 0 or not isinstance(value, dict):
        return json.dumps(value, separators=(',', ':'))
    pad = ' ' * (3 - depth)
    return '{\n' + ',\n'.join(f'{pad}{json.dumps(key)}: {lines(one, depth - 1)}' for key, one in value.items()) + '}'


print(lines({'bds': '1.26.71', **{key: dict(value) if isinstance(value, defaultdict) else value for key, value in out.items()}}, 2))
