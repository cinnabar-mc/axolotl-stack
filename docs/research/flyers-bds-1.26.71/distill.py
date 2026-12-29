"""Makes `crates/unastar/src/entity/mob/testdata/bds-1.26.71-flyers.json` from the recordings: distill.py CAPTURES
(`<slot>/captures/1.26.71/gametest`).

It reads every `flyer_*.json` of the scenes `tools/bds-gametest/scenarios/flyer_*.js` there, oldest first: an arena
played again replaces the older one. `terrain-phantom.json` is `flyer_phantom` played by `terrain_run.py`, and the
`packets.jsonl` beside a `flyer_sounds` run is what its observer was sent.
"""
import collections
import json
import math
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
FROM = Path(sys.argv[1])
OUT = ROOT / 'crates/unastar/src/entity/mob/testdata/bds-1.26.71-flyers.json'
sys.path.insert(0, str(Path(__file__).resolve().parent))
from flights import dense, fit_glide, fit_hover, fly_stretches, glide_stretches, less  # noqa: E402

ARENAS = {}
for path in sorted(FROM.glob('flyer_*.json'), key=lambda path: path.stat().st_mtime):
    for name, arena in json.loads(path.read_text(encoding='utf-8'))['arenas'].items():
        if arena['ticks'] is not None and not arena['errors']:
            ARENAS[name] = arena


def arenas(file, pattern=''):
    """`(case, match, arena)` of the arenas of `flyer_FILE` whose name matches."""
    for name, arena in ARENAS.items():
        stem, case = name.split(' ', 1)
        case = case.split('@')[0]
        if stem == f'flyer_{file}' and (match := re.fullmatch(pattern or '.*', case)):
            yield case, match, arena


def noted(arena, what):
    return [(tick, value) for tick, name, value in arena['notes'] if name == what]


def told(arena, what, **wanted):
    return [(tick, row) for tick, name, row in arena['events'] if name == what and all(row.get(k) == v for k, v in wanted.items())]


def on(arena, label, field):
    return dense(arena['tracks'][label].get(field, []), arena['ticks'])


def triggered(arena, event):
    return [tick for tick, row in told(arena, 'dataDrivenEntityTrigger') if row['event'].endswith(event)]


def flight(pos, first, end, point, **more):
    """`way` are the feet on `first` and every tick until `end`; before that they were at `feet`, moving by `velocity`."""
    return {'feet': pos[first - 1], 'velocity': [round(v, 4) for v in less(pos[first - 1], pos[first - 2])], 'point': point,
            'way': [pos[t] for t in range(first, end + 1)], **more}


GLIDES = 12


def glides():
    """Stretches of phantoms' flights at one point each. `missed` counts those the law does not repeat to a tenth of a
    block: a stretch that a new point broke in the middle of."""
    out, missed = [], 0
    for case, _, arena in arenas('phantom', r'idle at .*|hunt'):
        pos, rot = on(arena, 'phantom', 'pos'), on(arena, 'phantom', 'rot')
        for first, last, point in glide_stretches(pos, rot, 24, 100, 12):
            if len(out) >= GLIDES:
                return {'missed': missed, 'flown': out}
            point, speed, miss = fit_glide(pos, rot, first, last, point)
            if miss > 0.1:
                missed += 1
                continue
            out.append(flight(pos, first, last, [round(x, 4) for x in point], yaw=rot[first - 1][1], speed=round(speed, 4), pitches=[rot[t][0] for t in range(first, last + 1)]))
    return {'missed': missed, 'flown': out}


def biting():
    """By how far aside a cat stands: what became of the first dive, and how near (up and down) the phantom came."""
    out = {}
    for _, match, arena in arenas('phantom', r'(cat|ocelot) (\d+)'):
        pos, player = on(arena, 'phantom', 'pos'), on(arena, 'player', 'pos')
        low = min(p[1] - q[1] for p, q in zip(pos[:200], player[:200]) if p and q)
        out.setdefault(f'{match[1]} {match[2]}', []).append([bool([t for t, _ in told(arena, 'entityHurt', who='player') if t < 200]), round(low, 1)])
    return out


def hunts():
    damage, first, dives, ticks = {}, [], 0, 0
    for case, match, arena in arenas('phantom', r'hunt( Easy| Hard)?|long|roof small'):
        hurts = told(arena, 'entityHurt', who='player')
        damage.setdefault(arena['phase']['difficulty'], collections.Counter()).update(row['damage'] for _, row in hurts)
        target = next(t for t, v in arena['tracks']['phantom']['target'] if v)
        first.append(hurts[0][0] - target)
        dives += len(hurts) - 1
        ticks += arena['ticks'] - hurts[0][0]
    return {'damage': {k: {str(d): n for d, n in v.items()} for k, v in damage.items()}, 'ticks from the target to the first bite': sorted(first),
            'bites after the first': dives, 'in ticks': ticks,
            'creative targeted': any('target' in arena['tracks']['phantom'] for _, _, arena in arenas('phantom', 'creative')),
            'bites under a roof 25 wide': sum(len(told(arena, 'entityHurt', who='player')) for _, _, arena in arenas('phantom', 'roof wide'))}


def heights():
    """How high phantoms without a target circle: `[highest block under where they came, lowest, highest feet]` of the world
    once they settled. In the flat world its ground is at -61, under a platform or not; what left the arena is not counted."""
    out = {'flat': [], 'platform': [], 'terrain': []}

    def settled(arena, top):
        ys = [p[1] - 60 for p in on(arena, 'phantom', 'pos')[300:] if p]
        there = not any(at > 150 and not here for at, here in arena['tracks']['phantom']['here'])
        moved = len({round(p[0], 1) for p in on(arena, 'phantom', 'pos')[-100:]}) > 5
        return [[top, round(min(ys), 1), round(max(ys), 1)]] if ys and there and moved else []
    for _, match, arena in arenas('phantom', r'idle at (-?\d+)'):
        out['flat'] += settled(arena, -61)
    for _, match, arena in arenas('phantom', r'over (\d+)'):
        out['platform'] += settled(arena, int(match[1]) - 61)
    terrain = FROM / 'terrain-ground.json'
    if terrain.exists():
        for arena in json.loads(terrain.read_text(encoding='utf-8'))['arenas'].values():
            if arena['ticks'] and (top := noted(arena, 'top')) and top[0][0] < 5:
                out['terrain'] += settled(arena, top[0][1])
    return out


def insomnia():
    out = {}
    for case, _, arena in arenas('insomnia'):
        visits = collections.defaultdict(list)
        floor = next(iter(arena['tracks'][label]['pos'][-1][1] for label in arena['tracks'] if label.startswith('player')), None)
        for tick, (x, y, z, _) in noted(arena, 'phantom'):
            visits[tick].append([round(x - floor[0], 1), round(y - floor[1], 1), round(z - floor[2], 1)])
        row = out.setdefault(case, {'places': 0, 'visits': []})
        row['places'] += 1
        row['visits'] += [[tick, came] for tick, came in sorted(visits.items())]
    return out


def hovers():
    """Bees and allays on a straight way to its end or to a point far ahead."""
    bee = next(arena for _, _, arena in arenas('bee', 'home from 15'))
    pos = on(bee, 'bee', 'pos')
    end = next(t for t, here in bee['tracks']['bee']['here'] if not here)
    out = [flight(pos, 60, end - 1, [13.5, 1, 8.5], kind='bee', multiplier=1, last=True)]
    for _, _, arena in arenas('allay', 'bring (60|70)'):
        pos = on(arena, 'allay', 'pos')
        first = next((t for t in range(30, 200) if pos[t] and pos[t - 1] and pos[t][0] - pos[t - 1][0] > 0.55), None)
        if first and len(out) < 4:
            point, miss = fit_hover(pos, first, first + 14, 0.1, 0.6, 8)
            print('an allay to', point, 'missed by', miss)
            out.append(flight(pos, first, first + 14, [round(x, 3) for x in point], kind='allay', multiplier=8, last=False))
    return out


def parrots():
    """A parrot with nowhere to go comes down: its feet on every tick from the last push to the ground."""
    falls = []
    for _, _, arena in arenas('parrot', r'follow \d+'):
        pos = on(arena, 'parrot', 'pos')
        for t in range(10, arena['ticks'] - 40):
            if not all(pos[t:t + 26]):
                continue
            # Nothing pushes it: sideways only the air takes from its motion.
            steps = [less(b, a) for a, b in zip(pos[t:], pos[t + 1:t + 26])]
            free = all(abs(b[i] - 0.91 * a[i]) < 2.5e-4 for a, b in zip(steps, steps[1:]) for i in (0, 2))
            if free and -0.075 < steps[0][1] < -0.045 and abs(steps[0][0]) > 0.02 and pos[t + 25][1] > 0.15:
                falls.append(pos[t:t + 26])
                break
    return falls[:4]


def pushes():
    """Parrots on their way to one cell, pushed and, with `ended`, once their path is done."""
    out = []
    for _, _, arena in arenas('parrot', r'follow \d+'):
        pos = on(arena, 'parrot', 'pos')
        for first, last, point, kept in fly_stretches(pos, 14, 64):
            row = flight(pos, first, last, [round(x, 3) for x in point], ended=kept != 1)
            # One that sits on the ground is pushed nowhere.
            if all(p[1] > 0.02 for p in row['way']) and all(row['way'] != other['way'] for other in out):
                out.append(row)
        if len(out) >= 12:
            break
    return out


def throws():
    out = []
    for case, _, arena in arenas('allay', r'(bring|fetch|note) .*'):
        allay = on(arena, 'allay', 'pos')
        block = case.startswith('note') and re.fullmatch(r'note (\d+)', case)
        if case.startswith('note') and not (block and int(block[1]) <= 16):
            continue
        owner = arena['tracks']['player']['pos'][-1][1]
        for label, track in arena['tracks'].items():
            if not label.startswith('item') or 'pos' not in track:
                continue
            tick, at = track['pos'][0]
            feet = allay[tick]
            if tick < 12 or not feet or math.dist((at[0], at[2]), (feet[0], feet[2])) > 0.01:
                continue
            out.append({'to': 'block' if block else 'owner', 'at': [4 + int(block[1]), 1, 8] if block else owner, 'feet': feet, 'from': at, 'velocity': track['vel'][0][1]})
    return out[::max(1, len(out) // 24)]


def allays():
    heard, brought = {}, {}
    for case, match, arena in arenas('allay', r'note (\d+)( wool| stone)?'):
        end = 4 + int(match[1]) + 0.5
        items = [track['pos'][-1][1] for label, track in arena['tracks'].items() if label.startswith('item') and 'pos' in track and track['pos'][0][0] > 40]
        served = sum(math.dist((x, z), (end, 8.5)) < 3 for x, _, z in items)
        heard.setdefault(case[5:], []).append(served > 0)
    for _, match, arena in arenas('allay', r'bring ([1-8]?\d)'):
        bags = [value[1] for _, value in noted(arena, 'has')]
        brought.setdefault(match[1], []).append(any(bags) and bags[-1] is None)
    memory = []
    for _, _, arena in arenas('allay', 'note memory'):
        note = noted(arena, 'note')[0][0]
        pos = on(arena, 'allay', 'pos')
        out = next(t for t in range(note, arena['ticks']) if pos[t][0] > 16)
        memory.append(out - note)
    shards = {}
    for _, match, arena in arenas('allay', r'shard (\d+|without a disc)'):
        shards.setdefault(match[1], []).append(noted(arena, 'allays')[0][1] == 2)
    again = {}
    for _, match, arena in arenas('allay', r'shard again (\d+)'):
        again.setdefault(match[1], []).append(noted(arena, 'allays again')[0][1])
    return {'heard': heard, 'brought': brought, 'leaves the note block after': sorted(memory), 'doubled': shards, 'allays after a second shard': again,
            'health': [arena['tracks']['allay']['hp'] for _, _, arena in arenas('allay', 'heals')][0][:8]}


def shoulders():
    kept, falls = {}, {}
    for case, match, arena in arenas('parrot'):
        act = noted(arena, 'act')
        if not act or case == 'fall 16 at once':
            continue
        rides = [bool(v) for _, v in arena['tracks']['parrot']['rides']]
        if fall := re.fullmatch(r'fall (\d+)( after \d+)?', case):
            # The first recording had the owner inside of what should have been taken from under it.
            if on(arena, 'player', 'pos')[act[0][0]][1] == 0:
                continue
            falls.setdefault(str(int(fall[1]) / 8) + (fall[2] or ''), []).append(rides[-1])
        else:
            kept.setdefault(case, []).append(rides[-1])
    rings, edge = [], {}
    for _, match, arena in arenas('parrot', r'follow (16|19|22|26|30)'):
        pos, owner = on(arena, 'parrot', 'pos'), on(arena, 'player', 'pos')
        rings.append([round(pos[4][0] - owner[4][0]), round(pos[4][2] - owner[4][2])])
    for _, match, arena in arenas('parrot', r'edge (\w+) ([\d.]+)'):
        pos = on(arena, 'pet', 'pos')
        # The scene puts it at 4.5 in tick 2, and none walks 6 blocks in three ticks.
        jumped = pos[4][0] > 10.5
        edge.setdefault(match[1], {}).setdefault(match[2], []).append(jumped)
    carries = {case.split(', ')[1]: [row['rides'][0][1] for row in [arena['tracks']['parrot']] if 'rides' in row] for case, _, arena in arenas('parrot', 'stranger, .*')}
    return {'kept': kept, 'kept after a fall of': falls, 'teleports to': rings, 'teleports from': edge, 'who carries it, its': carries}


def bees():
    stays, exits, crops, heights_, sting = {}, [], {}, {}, {}
    for case, _, arena in arenas('bee', 'stays.*|home for shelter|home with nectar'):
        if 'bee#2' not in arena['tracks']:
            continue
        gone = next(t for t, here in arena['tracks']['bee']['here'] if not here)
        out = arena['tracks']['bee#2']['here'][0][0]
        stays.setdefault('nectar' if 'nectar' in case else 'none', []).append(out - gone)
        exits.append(arena['tracks']['bee#2']['pos'][0][1])
    for _, match, arena in arenas('bee', r'pollen (\w+)'):
        if match[1] != 'again':
            crops.setdefault(match[1], []).append(len(arena['tracks']['blocks']['2 1 2']) - 1)
    for _, match, arena in arenas('bee', r'pollen wheat from ([\d.]+)'):
        heights_.setdefault(match[1], []).append(len(arena['tracks']['blocks']['2 1 2']) > 1)
    rows = {}
    for case, _, arena in arenas('bee', r'pollen (row .*|again)'):
        rows.setdefault(case[7:], []).append([[t for t, _ in track[1:]] for label, track in arena['tracks']['blocks'].items() if 'wheat' in str(track[0][1])])
    for _, match, arena in arenas('bee', r'sting (\w+)'):
        stung = told(arena, 'entityHurt', who='player', cause='entityAttack')[0]
        poison = [row['duration'] for _, row in told(arena, 'effectAdd', who='player', effect='poison')]
        sting.setdefault(match[1], []).append([stung[1]['damage'], poison[0] if poison else 0])
    fed = {match[1]: [[row['effect'], row['duration']] for _, row in told(arena, 'effectAdd', who='bee')] for _, match, arena in arenas('bee', r'feed (\w+)')}
    broken = {match[1]: bool(triggered(arena, 'hive_destroyed')) for _, match, arena in arenas('bee', r'broken by (.*)')}
    anger = [sorted(t - noted(arena, 'hit')[0][0] for t in triggered(arena, 'attacked')) for _, _, arena in arenas('bee', 'anger')]
    nectar = [triggered(arena, 'collected_nectar')[0] for _, _, arena in arenas('bee', 'flower') if triggered(arena, 'collected_nectar')]
    night = [len(triggered(arena, 'seek_shelter')) for _, _, arena in arenas('bee', 'night outside')]
    rain = {case: [[next((t for t, here in arena['tracks']['bee']['here'] if not here), None), next((t for t, here in arena['tracks'].get('bee#2', {}).get('here', []) if here), None),
                    triggered(arena, 'seek_shelter')[:1]] for c, _, arena in arenas('rain', case)] for case in ('outside', 'inside')}
    return {'stays': {k: sorted(v) for k, v in stays.items()}, 'comes out at': [list(x) for x in {tuple(x) for x in exits}], 'stages grown': crops, 'grows from': heights_, 'rows': rows,
            'sting': sting, 'fed': fed, 'angry when broken by': broken, 'anger spreads after': anger, 'has nectar at': nectar, 'seeks shelter at night': night, 'rain: gone in, out again, told': rain}


def bats():
    woken = {}
    for _, match, arena in arenas('bat', r'near (\w+)'):
        pos, player = on(arena, 'bat', 'pos'), on(arena, 'player', 'pos')
        moved = next((t for t in range(6, arena['ticks']) if pos[t] and pos[t - 1] and math.dist(pos[t], pos[t - 1]) > 0.01), None)
        eyes = moved and [player[moved - 1][0], player[moved - 1][1] + 1.62, player[moved - 1][2]]
        woken.setdefault(match[1], []).append(moved and round(math.dist(pos[moved - 1], eyes), 3))
    since = {}
    for case, _, arena in arenas('bat', 'roof goes|hurt'):
        pos = on(arena, 'bat', 'pos')
        act = arena['notes'][0][0]
        since.setdefault(case, []).append(next(t for t in range(6, arena['ticks']) if pos[t] != pos[t - 1]) - act)
    return {'eyes from its feet as it wakes': woken, 'wakes after': since}


def sounds():
    """What the observer was sent (`packets.py`): the flag of dancers by the blocks to the jukebox, and imitations."""
    out = {}
    for path in sorted(FROM.glob('flyer_sounds-*/packets.json'), key=lambda path: path.stat().st_mtime):
        out |= json.loads(path.read_text(encoding='utf-8'))
    return out


if __name__ == '__main__':
    table = {name: make() for name, make in (('glides', glides), ('cats', biting), ('hunts', hunts), ('heights', heights), ('insomnia', insomnia), ('hovers', hovers), ('parrot falls', parrots), ('parrot flights', pushes), ('throws', throws),
                                             ('allays', allays), ('shoulders', shoulders), ('bees', bees), ('bats', bats), ('sounds', sounds))}
    OUT.write_text('{\n' + ',\n'.join(f' {json.dumps(name)}: {json.dumps(part, separators=(",", ":"))}' for name, part in table.items()) + '\n}\n', encoding='utf-8', newline='\n')
    print(OUT, OUT.stat().st_size // 1024, 'KB')
