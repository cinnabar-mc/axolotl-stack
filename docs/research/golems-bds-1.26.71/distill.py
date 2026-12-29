"""Makes `crates/unastar/src/entity/mob/testdata/bds-1.26.71-golems.json` from the recordings: distill.py CAPTURES (`<slot>/captures/1.26.71/gametest`).

The recordings, by file name: `iron-blows` (golem_iron: blows), `iron-wall` (wall), `iron-push` (push), `iron-path` (path), `village-a`, `village-b` (standing), `alarm`, `meek`, `walks` and `walks-1`,
`poppies` and `wire` (golem_wire, with the observer), `copper-reach` (take, put), `copper-chests` (carry, rest empty, late, full, changed), `copper-shared`
(player, golems), `copper-rest` (rest after), `copper-far` (far, stair), `copper-statue` (statue, door), `clock` (golem_clock, by `clock_run.py`), `snow` (floors, fillers, corners,
shots), `fall-BIOME` (fall), `snow-BIOME-fine` (from), `terrain` and `terrain-fall`.
"""
import collections
import json
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'tools' / 'bds-gametest'))
from harness import value_at  # noqa: E402

FROM = Path(sys.argv[1])
OUT = ROOT / 'crates/unastar/src/entity/mob/testdata/bds-1.26.71-golems.json'


def arenas(name, pattern=''):
    path = FROM / f'{name}.json'
    result = json.loads(path.read_text(encoding='utf-8'))
    for key, arena in result['arenas'].items():
        case = key.split(' ', 1)[1]
        if re.search(pattern, case) and arena['ticks'] is not None:
            yield case.split('@')[0], arena


def notes(arena, what):
    return [(tick, value) for tick, name, value in arena['notes'] if name == what]


def counted(values):
    return {str(k): n for k, n in sorted(collections.Counter(values).items())}


def blows():
    rises, damage, gaps, husks, walls, push, between = {}, [], [], [], collections.Counter(), [], []
    for case, arena in arenas('iron-blows'):
        kind = case.split()[1]
        foe = arena['tracks']['foe']
        hits = [(t, e['damage']) for t, what, e in arena['events'] if what == 'entityHurt' and e['who'] == 'foe' and e.get('by') == 'golem']
        # The recording of 2026-12-26 has an older scene of walls, whose golem was held and so hit nobody.
        if case.startswith('wall'):
            continue
        gaps += [b[0] - a[0] for a, b in zip(hits, hits[1:])]
        if kind == 'pillager':
            damage += [d for _, d in hits]
        for t, _ in hits:
            if value_at(foe['is'], t) != 'onground' or value_at(foe['pos'], t)[1] != 0:
                continue
            up = value_at(foe['vel'], t + 1)[1]
            x, _, z = value_at(foe['pos'], t)
            ways = [value_at(foe['pos'], t + n) for n in range(1, 9)]
            # At rest, and clear of the arena's walls to the end.
            if kind == 'pillager' and value_at(foe['vel'], t) == [0, 0, 0] and all(0.5 < v < 14.5 for p in ways for v in (p[0], p[2])):
                push.append([round(((p[0] - x) ** 2 + (p[2] - z) ** 2) ** 0.5, 4) for p in ways])
            if kind == 'husk':
                husks.append(up)
            else:
                rises.setdefault(kind, collections.Counter()).update([tuple(value_at(foe['pos'], t + n)[1] for n in range(1, 9))])
    for case, arena in arenas('iron-wall'):
        since = notes(arena, 'wall')[0][0]
        blows = [t for t, what, e in arena['events'] if what == 'entityHurt' and e.get('by') == 'golem' and t > since]
        walls[case.split()[1]] += len(blows)
        if case.endswith('none'):
            between += [b - a for a, b in zip(blows, blows[1:])]
    # Some were stopped on the way, under the lid of a pile of blows: the others all rise alike.
    return {'rise': {k: [list(v.most_common(1)[0][0]), v.most_common(1)[0][1], sum(v.values())] for k, v in rises.items()}, 'husks leave at': [min(husks), max(husks)], 'damage of a pillager': counted(damage),
            'ticks between two': {'least': min(gaps), 'at the least': gaps.count(min(gaps)), 'all': len(gaps)}, 'push': push, 'ticks between two in reach': counted(between), 'through a wall': dict(walls)}


def pushed():
    out = {}
    for case, arena in arenas('iron-push'):
        row = out.setdefault(case.split()[1], {'golems': 0, 'ticks': 0, 'targeted': 0})
        row['golems'] += 1
        row['ticks'] += arena['ticks']
        row['targeted'] += any(value for _, value in notes(arena, 'target'))
    return out


def uvarint(data, at):
    shift = value = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return value, at


def packets(name):
    """What the observer got: who each runtime id is, the actor events and the level sounds."""
    who, events, sounds = {}, [], []
    for line in (FROM / name / 'packets.jsonl').open(encoding='utf-8'):
        row = json.loads(line)
        if row['dir'] != 's2c':
            continue
        data = bytes.fromhex(row['hex'])
        _, at = uvarint(data, 0)
        if row['name'] == 'AddActorPacket':
            _, at = uvarint(data, at)
            runtime, at = uvarint(data, at)
            size, at = uvarint(data, at)
            who[runtime] = (data[at:at + size].decode(), struct.unpack('<3f', data[at + size:at + size + 12]))
        elif row['name'] == 'ActorEventPacket':
            runtime, at = uvarint(data, at)
            value, _ = uvarint(data, at + 1)
            events.append((row['t_ms'], runtime, data[at], (value >> 1) ^ -(value & 1)))
        elif row['name'] == 'LevelSoundEventPacket':
            size, at = uvarint(data, at)
            sounds.append((data[at:at + size].decode('latin1'), struct.unpack('<3f', data[at + size:at + size + 12])))
    return who, events, sounds


def poppies():
    """Offers (actor event 19, stops 20) by the quarter of the arena the golem stood in."""
    who, events, _ = packets('poppies')
    near = {(False, False): 'nobody', (True, False): 'a child', (False, True): 'a grown villager', (True, True): 'a copper golem'}
    offers = {name: [] for name in near.values()}
    running = {}
    for ms, runtime, event, data in events:
        kind, (x, _, z) = who.get(runtime, ('', (0, 0, 0)))
        if kind != 'minecraft:iron_golem' or event not in (19, 20):
            continue
        if event == 19:
            running[runtime] = (ms, [data])
            offers[near[(x > 22, z > 22)]].append(running[runtime][1])
        elif runtime in running:
            running[runtime][1].append(round((ms - running[runtime][0]) / 50))
    arena = next(arenas('poppies'))[1]
    return {'golems of each': 40, 'ticks': 2300, 'offers: ticks told, then the ticks after which a stop was told': offers,
            'copper golems that had one': len(notes(arena, 'has a flower'))}


def sounds():
    out = {}
    who, _, heard = packets('wire')
    for name in ('throw', 'shoot'):
        out[name] = len([1 for sound, _ in heard if sound == name])
    # An iron golem stands on the floor (y -60) when it hits: the sound is this far over its feet.
    out['throw over the feet'] = counted(round(at[1] + 60, 2) for sound, at in heard if sound == 'throw')
    return out


def trail():
    out = {}
    for case, arena in arenas('snow', 'floors|fillers'):
        blocks = arena['tracks']['blocks']
        row = {}
        for n, (tick, name) in enumerate(notes(arena, 'stands')):
            changes = [v for t, v in blocks[f'{n * 2 + 1} 0 2'] if tick < t <= tick + 9]
            row[name] = any('snow_layer' in v for v in changes)
        out[case] = row
    case, arena = next(arenas('snow', 'corners'))
    laid = sorted((t, [int(v) for v in at.split()]) for at, rows in arena['tracks']['blocks'].items() for t, v in rows if t > 0 and 'snow_layer' in v)
    out['corners'] = [{'at': at, 'snow': [cell for t, cell in laid if tick < t <= tick + 4]} for tick, at in notes(arena, 'at')]
    return out


def heights():
    out = []
    for name in ('snow-14-fine', 'snow-21-fine', 'snow-35-fine', 'snow-36-fine', 'terrain'):
        for case, arena in arenas(name, 'from|terrain'):
            out.append({'world': case.split()[1] if name == 'terrain' else f'flat, biome {name.split("-")[1]}', 'from': case.split()[-1] if name == 'terrain' else case,
                        **{what: notes(arena, what)[0][1] for what in ('snow at', 'melts at')}})
    return out


def falling():
    out = {}
    for biome, name in ((1, 'plains'), (12, 'ice plains')):
        arena = next(arenas(f'fall-{biome}'))[1]
        out[name] = counted(e['who'].split('#')[0] for _, what, e in arena['events'] if what == 'entityHurt' and e['cause'] == 'drowning')
    return out


def visits(arena):
    """(tick, golem, what it shows, how far its feet are from the nearest watched chest's middle and bottom)."""
    chests = [tuple(map(int, at.split())) for at in arena['tracks'].get('chests', {})]
    out = []
    for label, track in arena['tracks'].items():
        for tick, value in track.get('chest_interaction', []):
            x, y, z = value_at(track['pos'], max(tick - 1, track['pos'][0][0]))
            away = min(([round(x - c[0] - 0.5, 3), round(y - c[1], 3), round(z - c[2] - 0.5, 3)] for c in chests), key=lambda d: sum(v * v for v in d)) if chests else None
            out.append((tick, label, value, away))
    return sorted(out)


def transport():
    out = {'starts': [], 'visit ticks': [], 'chest over or under its feet': {}, 'at the end': {}}
    for name in ('copper-reach', 'copper-chests'):
        for case, arena in arenas(name):
            shown = visits(arena)
            starts = [v for v in shown if v[2] != 'none']
            out['starts'] += [v[3] for v in starts]
            if not case.startswith('changed'):
                ends = [v[0] for v in shown if v[2] == 'none' and v[0] > 2]
                out['visit ticks'] += [b - a[0] for a, b in zip(starts, ends)]
            if name == 'copper-reach':
                out['chest over or under its feet'].setdefault(case, []).append(bool(starts))
            if case.startswith('changed'):
                first = starts[0]
                end = next(v[0] for v in shown if v[2] == 'none' and v[0] > first[0])
                # The chest that was broken has nothing.
                held = {} if 'broken' in case else value_at(next(iter(arena['tracks']['chests'].values())), end)
                out['at the end'].setdefault(case, {'shows': first[2], 'ticks': [], 'left': held})['ticks'].append(end - first[0])
    out['visit ticks'] = counted(out['visit ticks'])
    # From the end of a look in vain to the next at the same chest, of golems that did not move meanwhile.
    rests = []
    for case, arena in arenas('copper-chests', 'rest empty|emptied'):
        shown = [v for v in visits(arena) if v[0] > 2]
        for end, start in zip(shown, shown[1:]):
            if end[2] == 'none' and start[3] == end[3]:
                rests.append(start[0] - end[0])
    out['rest, standing still'] = counted(rests)
    out['looks before a rest'] = {}
    for case, arena in arenas('copper-rest', 'rest after'):
        shown = [v for v in visits(arena) if v[0] > 2]
        run, looks = 0, []
        for a, b in zip(shown, shown[1:]):
            run += a[2] != 'none'
            if a[2] == 'none' and b[0] - a[0] > 140:
                looks.append(run)
                run = 0
        out['looks before a rest'][case] = looks[0]
    out['goes to a chest'] = {}
    for case, arena in arenas('copper-far', '^(far|stair) '):
        out['goes to a chest'].setdefault(case, []).append(any(v[2] == 'take' for v in visits(arena)))
    out['after the player left'] = {}
    for case, arena in arenas('copper-shared', 'player'):
        left = notes(arena, 'leaves')[0][0]
        first = next(v[0] for v in visits(arena) if v[2] == 'take')
        out['after the player left'].setdefault(case, []).append(first - left)
    waits = []
    for case, arena in arenas('copper-shared', 'golems'):
        shown = [v for v in visits(arena) if v[0] > 2]
        for v in shown:
            if v[2] != 'none' and any(w[2] == 'none' and w[1] != v[1] and w[0] == v[0] for w in shown):
                waits.append(v[0])
    out['two golems: looks that begin as another ends'] = len(waits)
    return out


def statue():
    out = {'ticks': [], 'in': {}}
    for case, arena in arenas('copper-statue', 'statue'):
        inside = case.split()[1]
        tick, gone = notes(arena, 'gone')[0]
        out['in'].setdefault(inside, []).append(gone)
        if inside == 'air':
            out['ticks'].append(tick - 2)
    return out


def doors():
    out = {'open': [], 'shut': []}
    for _, arena in arenas('copper-statue', 'door'):
        golem = arena['tracks']['golem']['pos']
        for tick, state in arena['tracks']['blocks']['7 0 3']:
            if tick > 1:
                out['open' if 'open_bit=true' in state else 'shut'].append(round(abs(value_at(golem, tick)[0] - 7.5), 3))
    return {k: [min(v), max(v), len(v)] for k, v in out.items()}


def clock():
    """Ticks after which each golem's stage of 600 to 800 ticks was over; those `away` were not loaded from 100 to 1,000."""
    return {case: sorted(notes(arena, 'turned')[0][1]) for case, arena in arenas('clock')}


def paths():
    """How far aside a golem walks to a target 13 blocks off: a path that many blocks aside (cost 0, the grass costs 1.5), and a step as wide as that
    to one side (a jump costs 5); null where it took no target."""
    out = {'path aside': {}, 'step': {}}
    for case, arena in arenas('iron-path', 'path'):
        track = arena['tracks']['golem']
        kind, by = case.split()[1:]
        taken = next((t for t, who in track.get('target', []) if who), None)
        start = {'strip': 7.5, 'step': 11.5}[kind]
        way = None if taken is None else round(max(abs(p[2] - start) for t, p in track['pos'] if taken <= t <= taken + 120), 2)
        out['path aside' if kind == 'strip' else 'step'].setdefault(by, []).append(way)
    return out


def night():
    """How near the golems the villages made came to a bed, a job site or the bell in 1,200 ticks of a night."""
    places = [(2.5 + 3 * (n % 5), 3.5 + 2 * (n // 5)) for n in range(20)] + [(20.5 + 2 * (n % 5), 4.5 + 6 * (n // 5)) for n in range(10)]
    places += [(30.5, 25.5), (40.5, 6.5), (40.5, 25.5)]
    ways = [told[0][1]['golem'] for name in ('walks-1', 'walks') for _, arena in arenas(name, 'walks') if (told := notes(arena, 'night'))]
    return [round(min(((x - px) ** 2 + (z - pz) ** 2) ** 0.5 for x, _, z in way for px, pz in places), 1) for way in ways]


def standing():
    """What golems the villages made did about players by what the village thought of them. A villager's death counts as a blow. `quiet`: ticks a player
    in bad standing (-15 and below) was near with no blow in the 300 ticks before, and how many were taken then. `alarmed`: by standing, how often such a
    player was there within 300 ticks of a blow, and how often it was taken; `delays` from the last blow to the taking."""
    quiet, alarmed, delays = [0, 0], {}, []
    for name in ('village-a', 'village-b', 'alarm'):
        for case, arena in arenas(name, 'standing Normal|alarm'):
            blow, came, who, value = -10_000, None, None, 0

            def over(tick, took):
                """A player was near from `came` to `tick`."""
                if came is None:
                    return
                if came - blow > 300:
                    if value <= -15:
                        quiet[0] += tick - came
                        quiet[1] += took
                    return
                row = alarmed.setdefault(str(value), [0, 0])
                row[0] += 1
                row[1] += took
                if took:
                    delays.append(tick - blow)

            for tick, what, told in arena['notes']:
                if what == 'comes':
                    who, came = told, tick
                    number = re.match(r'\d+', told)
                    value = -int(number[0]) if number else 0
                elif what in ('blow', 'killed') and told:
                    if tick > came:
                        over(tick, False)
                    blow, came, value = tick, tick, value - (2 if what == 'killed' else 1)
                elif what in ('taken', 'after it') or what == 'idle' and (told or 'idle' in who):
                    if who.endswith('creative'):
                        came = None
                    over(came + told[0] if told else tick, bool(told))
                    came = None
    return {'quiet': quiet, 'alarmed': dict(sorted(alarmed.items(), key=lambda row: int(row[0]))), 'delays': sorted(delays)}


def dealt():
    """Hits by a golem's own hands while it was beside monsters, and the ticks: its authored `attack` reaches nobody."""
    out = {}
    for name, file, case in (('snow golem', 'snow', 'shots'), ('copper golem', 'meek', 'meek')):
        played = [arena for _, arena in arenas(file, case)]
        out[name] = {'ticks': sum(arena['ticks'] for arena in played), 'hits': sum(
            what == 'entityHurt' and e.get('by') == 'golem' and not e.get('with') for arena in played for _, what, e in arena['events'])}
    return out


TABLE = {'bds_version': '1.26.71', 'method': 'docs/research/golems-bds-1.26.71.md'}
for part in (blows, pushed, sounds, poppies, standing, night, paths, trail, heights, falling, transport, statue, doors, clock, dealt):
    try:
        TABLE[part.__name__] = part()
    except FileNotFoundError as error:
        print(f'left out {part.__name__}: {error.filename}')
OUT.write_text('{\n' + ',\n'.join(f'{json.dumps(k)}: {json.dumps(v)}' for k, v in TABLE.items()) + '\n}\n', encoding='utf-8', newline='\n')
print(OUT.stat().st_size)
