"""Distils the illager groups of `technical.py` (BDS 1.26.71) into the tables unastar's tests read.

    python tools/bds-sweep/illager_fixture.py evoker OUT.json EVOKERS.json EVOKERS.json WOLOLO.json WOLOLO.json GAMETEST/ILLAGERS.json
    python tools/bds-sweep/illager_fixture.py pillager OUT.json PILLAGERS.json HOLDING.json PATROLS.json [...]
    python tools/bds-sweep/illager_fixture.py raid OUT.json RAID_RINGS.json RAID_RINGS.json
    python tools/bds-sweep/illager_fixture.py witch OUT.json WITCHES.json WITCHES.json
    python tools/bds-sweep/illager_fixture.py ravager OUT.json ROARS.json
    python tools/bds-sweep/illager_fixture.py vex OUT.json WOLOLO.json WOLOLO.json
    python tools/bds-sweep/illager_fixture.py patrols OUT.json PATROLS_COME.json
    python tools/bds-sweep/illager_fixture.py hurts OUT.json GAMETEST/HURTS.json [...]

Each input is a run's JSON; its client's capture lies in the folder of the same name. Places count from the scene's corner, ticks from
the first of what the row is about. No packet bytes and no names BDS keeps to itself.
"""

from __future__ import annotations

import json
import math
import os
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DUMP = Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'debug')).resolve() / 'bds-sweep-dump.exe'
# What stood behind the villager in the scenes "every height behind" and "lifted" (technical/scenarios/evokers.js).
HEIGHTS = [[5, -1], [6, -2], [8, -3], [9, 1], [10, 2], [11, 3], [13, 4], [14, 5], [15, 6], [16, 7], [18, -4]]


# Beside a line whose fangs stand at z 0: the feet of each victim from the fang nearest to it.
def _victims() -> dict:
    out: dict = {}
    for side, sign in (('south', 1), ('north', -1)):
        for far, gaps in (('near', (0.3, 0.4, 0.49, 0.51, 0.6, 0.69)), ('far', (0.71, 0.8, 0.9, 1, 1.1, 1.3))):
            out[f'pigs {side} of the line, {far}'] = [(f'pig {side} {gap}', 'pig', [0, 0, round(sign * (gap + 0.45), 3)]) for gap in gaps]
    out['pigs above the line'] = [(f'pig {y} up', 'pig', [0, y, 0.2]) for y in (0.4, 0.7, 0.79, 0.81, 1, 1.3)]
    out['whom it spares'] = [(kind, kind, [0, 0, 0.2]) for kind in ('pillager', 'vindicator', 'witch', 'zombie', 'cow', 'creeper', 'ravager')]
    out['whom else it spares'] = [(kind, kind, [0, 0, 0.2]) for kind in ('evocation_illager', 'husk', 'vex', 'sheep', 'pig')]
    out['zombies in armour'] = [(f'zombie, {worn}', 'zombie', [0, 0, 0.2]) for worn in ('iron chest', 'diamond', 'protection', 'resistance', 'bare')]
    return out


VICTIMS = _victims()


def dump(run: str, names: str, player: str = 'BDSSweep') -> list[str]:
    capture = Path(run).with_suffix('') / player / 'packets.jsonl'
    done = subprocess.run([str(DUMP), str(capture), '--input-tick', '--name', names], capture_output=True, check=True)
    return done.stdout.decode('utf-8', 'replace').splitlines()


def told(run: str, at: tuple[float, float], most: int = 24) -> list:
    """In order, what a client is told of the evoker first seen at `at`: its casting pose with the colour, and its sounds."""
    runtime = unique = None
    casting, colour, out = False, 0, []
    for line in dump(run, 'AddActor,SetActorData,LevelSoundEvent'):
        if 'AddActorPacket(' in line:
            x, _, z = (float(n) for n in re.search(r'position: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line).groups())
            if runtime is None and '"minecraft:evocation_illager"' in line and abs(x - at[0]) < 1 and abs(z - at[1]) < 1:
                runtime, unique = re.search(r'actor_runtime_id: (\d+)', line)[1], re.search(r'actor_unique_id: (-?\d+)', line)[1]
        elif 'LevelSoundEventPacket(' in line:
            sound = re.search(r'sound_event: "([^"]+)"', line)
            if runtime and f'actor_unique_id: {unique},' in line and sound[1].startswith(('cast', 'prepare')):
                out.append(['sound', sound[1]])
        elif runtime and f'actor_runtime_id: {runtime} }}' in line:
            data = dict(re.findall(r'id: (0|77), payload: \w+\(\w+ \{ type_: \w+, value: (-?\d+)', line))
            now = bool(int(data['0']) >> 42 & 1) if '0' in data else casting
            if '77' in data and int(data['77']) != colour:
                colour = int(data['77'])
                out.append(['casts in', colour])
            elif now and not casting:
                out.append(['casts in', colour])
            if casting and not now:
                out.append(['stops', 0])
            casting = now
        if len(out) >= most:
            break
    return out


def load(path: str) -> dict:
    return json.loads(Path(path).read_text(encoding='utf-8'))


def only(rows: list, what: str) -> list:
    return [(tick, value) for tick, name, value in rows if name == what]


def bursts(rows: list, z: tuple[float, float] = (-6, 6)) -> list[tuple[str, int, list]]:
    """What an evoker summoned, cast by cast: `fangs` or `vexes`, the first tick, and `[ticks since, x, y, z]` of each."""
    out: list = []
    for tick, name, value in rows:
        if name not in ('fang', 'vex'):
            continue
        place = value[1:4] if name == 'fang' else value[:3]
        if not z[0] < place[2] < z[1]:
            continue
        if not out or out[-1][0] != name + 's' or tick - out[-1][1] > 16:
            out.append((name + 's', tick, []))
        out[-1][2].append([tick - out[-1][1], *place])
    return [(name.replace('vexs', 'vexes'), tick, places) for name, tick, places in out]


def evoker(paths: list[str]) -> dict:
    # The result of `tools/bds-gametest` (scenarios/illagers.js) tells more of the cap.
    arenas = {name: arena for path in paths if 'gametest' in path for name, arena in load(path)['arenas'].items()}
    runs = [load(path) for path in paths if 'gametest' not in path]
    casts, gaps, victims, caps, sheep, picks = [], Counter(), {}, [], [], []
    for run in runs:
        for name, case in run.items():
            rows = case['rows']
            if name.startswith('villager ') or name.startswith('evoker '):
                far = re.fullmatch(r'villager ([\d.]+) away(?:, (\d) up)?', name)
                heights = re.fullmatch(r'evoker ([\d.]+) up, villager ([\d.]+) up, every height behind', name)
                aside = {'villager aside, near': 2, 'villager aside, far': 6}.get(name)
                if far:
                    own, its, ground = [0.5, 0, 0.5], [0.5 + float(far[1]), int(far[2] or 0), 0.5], [[2, 2], [3, 2]] if far[2] else []
                    its[0] = 3.1 if far[2] else its[0]
                elif heights:
                    own, its = [0.5, float(heights[1]), 0.5], [4.3, float(heights[2]), 0.5]
                    ground = [[0, own[1]], [4, its[1]], *HEIGHTS]
                elif aside:
                    own, its, ground = [0.5, 0, 0.5], [round(0.5 + aside * 0.8775825618903728, 6), 0, round(0.5 + aside * 0.479425538604203, 6)], []
                else:
                    continue
                shapes = Counter(json.dumps(places) for kind, _, places in bursts(rows) if kind == 'fangs')
                if name != 'villager aside, far':
                    # The hall ends beside this one before its line does.
                    shapes = Counter({shape: n for shape, n in shapes.items() if len(json.loads(shape)) > 5})
                casts += [{'scene': name, 'evoker': own, 'villager': its, 'ground': ground, 'times': n, 'fangs': json.loads(shape)} for shape, n in shapes.items()]
                order = bursts(rows)
                for (one, first, _), (two, second, places) in zip(order, order[1:]):
                    if len(places) >= 3 and not (one == 'fangs' and name == 'villager 19.5 away'):
                        gaps[f'{one} to {two}: {second - first}'] += 1
            for who, kind, place in VICTIMS.get(name, []):
                blows = [value[0] for tick, what, value in rows if what == f'{who} hurt' and value[1:] == ['magic', 'evocation_illager']]
                if any(kind == 'fangs' for kind, _, _ in bursts(rows)):
                    victims.setdefault(who, [who, kind, place, 0])[3] = max([victims.get(who, [0, 0, 0, 0])[3], *blows])
            # Beside the arenas a few casts of a scene whose vexes flew off say nothing.
            if ' among ' in name and not (arenas and name.endswith(' 6 away')):
                there, far = re.fullmatch(r'an evoker among (\d+) vexes ([\d.]+) away', name).groups()
                came = [value for _, value in only(rows, 'vexes come') if value > 1]
                caps.append([int(there), float(far), came, len(only(rows, 'fangs'))])
            if 'sheep' in name and only(rows, 'turned'):
                turned = only(rows, 'turned')
                if name.startswith('three'):
                    if not case.get('errors'):
                        picks += [index for _, (index, _) in turned]
                elif 'villager' not in name:
                    sheep.append({'scene': name, 'ticks': [tick for tick, _ in turned], 'griefing': [[tick, value] for tick, value in only(rows, 'griefing')]})
    for name, arena in arenas.items():
        if there := re.search(r'an evoker among (\d+) vexes', name):
            caps.append([int(there[1]), 6.0, [value for _, what, value in arena['notes'] if what == 'vexes come' and value > 1], sum(what == 'fangs' for _, what, _ in arena['notes'])])
    pooled: dict = {}
    for there, far, came, others in caps:
        row = pooled.setdefault((there, far), [there, far, [], 0])
        row[2] += came
        row[3] += others
    caps = sorted(pooled.values())
    merged: dict = {}
    for cast in casts:
        key = json.dumps([cast['scene'], cast['fangs']])
        merged.setdefault(key, {**cast, 'times': 0})['times'] += cast['times']
    vexes = Counter(json.dumps(sorted(value[:3] for _, value in only(case['rows'], 'vex')[:3])) for run in runs for name, case in run.items() if name == 'vexes on uneven ground 1')
    return {
        'casts': list(merged.values()), 'gaps': [[*name.split(': '), n] for name, n in sorted(gaps.items())], 'victims': list(victims.values()), 'vexes among': caps, 'sheep': sheep, 'which of three sheep': picks,
        'vexes on uneven ground': [json.loads(shape) for shape in vexes if json.loads(shape)],
        'told of an evoker with a sheep and a villager': told([path for path in paths if 'wololo' in path][-1], (60.5, 72.5)),
    }


def middle(numbers: list[float]) -> float:
    return round((min(numbers) + max(numbers)) / 2, 2)


def raid(paths: list[str]) -> dict:
    """The waves of `raid_rings`: where the village's bounds, its bell and each raider are, from the village's middle (its first bed)."""
    waves, saved = [], []
    for path in paths:
        run = load(path)
        for name, case in run.items():
            if name == 'world':
                fields = {key: dict(re.fullmatch(r'(?:Raid\.)?(.*?): \w+ = (.*)', line).groups() for line in value if re.fullmatch(r'(?:Raid\.)?([\w\[\].]+): \w+ = (.*)', line))
                          for _, key, value in case['rows'] if key.endswith(('_RAID', '_INFO'))}
                for key, record in fields.items():
                    if key.endswith('_RAID'):
                        info = fields[key.replace('_RAID', '_INFO')]
                        low, high = [int(info[c + '0']) for c in 'XZ'], [int(info[c + '1']) for c in 'XZ']
                        spawn = [float(record['SpawnX']) - (low[0] + high[0]) / 2, float(record['SpawnZ']) - (low[1] + high[1]) / 2]
                        saved.append({'half': [(b - a) / 2 for a, b in zip(low, high)], 'spawn': spawn,
                                      **{name: float(record[name]) for name in ('GroupNum', 'NumGroups', 'NumRaiders', 'TotalMaxHealth', 'State', 'Status', 'SpawnFails')}})
                continue
            bell = [int(n) for n in name.split()[1:]]
            for tick, (number, raiders) in only(case['rows'], 'wave'):
                if len(raiders) >= 4:
                    places = [[round(x - 1, 2), round(z + 6, 2)] for _, x, _, z in raiders]
                    waves.append({'bell': [bell[0] - 1, bell[2] + 6], 'wave': number, 'tick': tick, 'at': [middle([p[0] for p in places]), middle([p[1] for p in places])],
                                  'raiders': [[who[0], *place] for who, place in zip(raiders, places)]})
    return {'half of the bounds': [32, 32], 'waves': waves, 'saved': saved}


def witch(paths: list[str]) -> dict:
    """Every different throw of a witch that stands still at a target that does : who, how far off, and the speed it leaves with (what is seen a tick later, taken back by drag
    and gravity) along the way and up, and how far before and above the witch's feet it starts. Then what the drinks and the weakness took."""
    throws, drinks, count = {}, Counter(), {}
    for path in paths:
        for name, case in load(path).items():
            rows = case['rows']
            places: dict = {}
            shoved = -99
            felt: dict = {}
            nth: dict = {}
            for tick, what, value in rows:
                if what in ('witch', 'golem', 'player') and isinstance(value, list):
                    if what == 'witch' and what in places:
                        shoved = tick
                    places[what] = value
                if what == 'potion' and 'poisoned' not in name and ('golem' in name or 'player' in name):
                    who = 'player' if 'player' in name else 'golem'
                    own, its = places['witch'], places[who]
                    # It is held still: one that moves was pushed as it threw.
                    if tick - shoved < 8:
                        continue
                    (x, y, z), (vx, vy, vz) = value
                    vx, vy, vz = vx / 0.99, (vy + 0.05) / 0.99, vz / 0.99
                    x, y, z = x - vx - own[0], y - vy - own[1], z - vz - own[2]
                    row = [who, round(math.dist(own[::2], its[::2]), 3), round(math.hypot(vx, vz), 3), round(vy, 3), round(math.hypot(x, z), 2), round(y, 2)]
                    throws[json.dumps(row[:4])] = row
                if what.endswith(' feels') and name.startswith('hurt'):
                    # The first, second, ... drink of each witch.
                    fresh = 'instant_health' in value and 'instant_health' not in felt.get(what, [])
                    felt[what] = value
                    if fresh and tick > 5:
                        nth[what] = nth.get(what, 0) + 1
                        drinks[nth[what], tick % 6] += 1
            if 'player' in name:
                for tick, what, value in rows:
                    if what in ('witch', 'player') and isinstance(value, list):
                        places[what] = value
                    if what in ('potion', 'weak'):
                        far = round(math.dist(places['witch'][::2], places['player'][::2]), 1)
                        if what == 'potion':
                            count.setdefault(far, [0, 0])[0] += 1
                        elif far in count:
                            count[far][1] += 1
    weak = [[far, *numbers] for far, numbers in sorted(count.items())]
    return {'throws': sorted(throws.values()), 'which drink, the tick it ends on modulo 6, how many': [[*k, v] for k, v in sorted(drinks.items())], 'throws and weakness by distance': weak}


def loading(run: str, scene_z: float) -> list:
    """What a client is told of the pillager at x 8.5 and `scene_z` from its first target to its second shot, in order."""
    runtime, flags, facing, out = None, 0, 0, []
    for line in dump(run, 'AddActor,SetActorData,LevelSoundEvent,MobEquipment'):
        at = re.search(r'position: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line)
        here = at and abs(float(at[1]) - 8.5) < 0.1 and abs(float(at[3]) - scene_z) < 0.1
        if 'AddActorPacket(' in line:
            if here and '"minecraft:pillager"' in line:
                runtime = re.search(r'actor_runtime_id: (\d+)', line)[1]
        elif 'LevelSoundEventPacket(' in line:
            sound = re.search(r'sound_event: "([^"]+)"', line)[1]
            if runtime and here and sound.startswith(('crossbow', 'shoot')):
                out.append(['sound', sound])
        elif runtime and f'actor_runtime_id: {runtime} }}' in line:
            if 'MobEquipmentPacket(' in line:
                if out:
                    out.append(['holds a loaded one', 'chargedItem' in line])
                continue
            data = dict(re.findall(r'id: (0|22|92), payload: \w+\(\w+ \{ type_: \w+, value: (-?\d+)', line))
            if not out and '22' not in data:
                flags, facing = int(data.get('0', flags)), int(data.get('92', facing))
                continue
            for name, bit, now, before in (('uses it', 4, int(data.get('0', flags)), flags), ('is loaded', 27, int(data.get('0', flags)), flags), ('aims', 24, int(data.get('92', facing)), facing)):
                if (now ^ before) >> bit & 1:
                    out.append([name, bool(now >> bit & 1)])
            flags, facing = int(data.get('0', flags)), int(data.get('92', facing))
            if '22' in data and (not out or out[-1] != ['amount', int(data['22'])]):
                out.append(['amount', int(data['22'])])
        if sum(row == ['sound', 'shoot'] for row in out) == 2:
            break
    return out


def aims(run: str) -> dict:
    """In `holding`: for each scene and member the distance the villager was put to before it first aims (`struck` for a blow), or nothing."""
    plan = Path(__file__).with_name('technical') / 'scenarios' / 'holding.js'
    names = [name for name in load(run) if name != 'last tick']
    assert plan.exists()
    where = {name: (8 + 40 * (i % 3), 8 + 26 * (i // 3)) for i, name in enumerate(names)}
    actors: dict = {}
    label: dict = {}
    out: dict = {name: {} for name in names}
    for line in dump(run, 'AddActor,SetActorData,Text'):
        if 'AddActorPacket(' in line:
            x, _, z = (float(n) for n in re.search(r'position: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line).groups())
            kind = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1]
            for name, (ox, oz) in where.items():
                if kind == 'pillager' and abs(x - ox - 0.5) < 0.2 and -0.2 < z - oz < 13:
                    actors[re.search(r'actor_runtime_id: (\d+)', line)[1]] = (name, round(z - oz - 0.5, 1))
                    out[name].setdefault(str(round(z - oz - 0.5, 1)), None)
        elif mark := re.search(r'bds-sweep:mark ([^;"\\]*)', line):
            for name in sorted(names, key=len, reverse=True):
                if mark[1].startswith(name + ' '):
                    label[name] = mark[1][len(name):].strip().split(' ')[-1]
                    if 'struck ' in mark[1][len(name):]:
                        label[name] = 'struck'
                    break
        elif 'SetActorData' in line and (who := actors.get(re.search(r'actor_runtime_id: (\d+)', line)[1])):
            data = re.search(r'id: 92, payload: \w+\(\w+ \{ type_: \w+, value: (-?\d+)', line)
            if data and int(data[1]) >> 24 & 1 and out[who[0]][who[1] if isinstance(who[1], str) else str(who[1])] is None:
                out[who[0]][str(who[1])] = label.get(who[0], 'at once')
    return out


def walks(run: str) -> list:
    """The followers' walks of `patrols` that did not turn for 40 blocks: `[captain from it at the start, where it ends from its start, ticks]`."""
    out = []
    for name, case in load(run).items():
        tracks: dict = {}
        for tick, who, value in case['rows']:
            if isinstance(value, list):
                tracks.setdefault(who, {})[tick] = (value[0], value[2])
        captain = tracks.get('captain', {})
        for who, track in tracks.items():
            ticks = sorted(track)
            if who == 'captain':
                continue
            start, last = ticks[0], None
            for tick in ticks[3:]:
                a, b = track[tick - 15] if tick - 15 in track else track[ticks[0]], track[tick]
                if math.dist(a, b) < 0.3:
                    continue
                now = math.degrees(math.atan2(b[1] - a[1], b[0] - a[0]))
                if last is not None and abs((now - last + 180) % 360 - 180) > 30:
                    turn = tick - 10
                    if turn in track and math.dist(track[start], track[turn]) > 40 and start in captain:
                        p, q = track[start], track[turn]
                        out.append([[round(captain[start][k] - p[k], 1) for k in (0, 1)], [round(q[k] - p[k], 1) for k in (0, 1)], turn - start])
                    start = turn if turn in track else tick
                last = now
    return out


def pillager(paths: list[str]) -> dict:
    out: dict = {'holding': [], 'walks': [], 'captains': [], 'arrows': [], 'celebrating': [], 'loading': None}
    for path in paths:
        run, group = load(path), Path(path).stem.split('-')[0]
        if group == 'pillagers':
            told_of = loading(path, 19.5)
            out['loading'] = out['loading'] or told_of or None
            for name, case in run.items():
                shots = [tick for tick, _ in only(case['rows'], 'arrow')]
                if name.startswith('pillager and') and len(shots) > 1:
                    out['arrows'].append([name, [b - a for a, b in zip(shots, shots[1:])]])
                if name.startswith('celebrating'):
                    gaps, last = [], 0
                    for i in range(5):
                        heights = [(tick, value[1]) for tick, value in only(case['rows'], f'{name[12:-1]} {i}') if isinstance(value, list)]
                        ups = [tick for (tick, y), (_, before) in zip(heights[1:], heights) if y > 0 and before <= 0]
                        gaps += [b - a for a, b in zip(ups, ups[1:])]
                        last = max([last, *ups])
                    out['celebrating'].append([name[12:-1], min(gaps), max(gaps), last])
        elif group == 'holding':
            out['holding'].append(aims(path))
        elif group == 'patrols':
            out['walks'] += walks(path)
            for name, case in run.items():
                track = [(tick, value) for tick, value in only(case['rows'], 'captain') if isinstance(value, list)]
                out['captains'].append([[round(value[k] - track[0][1][k], 1) for k in (0, 2)] for tick, value in track if tick in (150, 300, 450, 600)])
    return out


def ravager(paths: list[str]) -> dict:
    """Of `roars`: `[mode, blocks between the middles, a wall between, health lost to the roar, push along and up]`; whether the horns reach a villager
    so far off; and where in its cell a flower or grass begins, from the west and from the north (what the ravager's side was when it broke, plus its reach)."""
    roars, horns, plants = [], [], []
    for path in paths:
        for name, case in load(path).items():
            rows = case['rows']
            if roar := re.fullmatch(r'roar, (\w+) player ([\d.]+) away(, wall between)?', name):
                late = [value for tick, value in only(rows, 'health') if tick >= 25]
                early = [value for tick, value in only(rows, 'health') if tick < 25]
                pushes = [value for tick, value in only(rows, 'player speed') if tick >= 25 and value[0] >= 0.3]
                roars.append([roar[1], float(roar[2]), bool(roar[3]), early[-1] - late[-1] if late else 0, *(pushes[0][:2] if pushes else (0, 0))])
            elif reach := re.fullmatch(r'horns, villager ([\d.]+) away', name):
                horns.append([float(reach[1]), len(only(rows, 'health')) > 1])
            elif plant := re.fullmatch(r'(\w+) at (\d+) (\d+)', name):
                found = {what: value for _, what, value in rows}
                plants.append([plant[1], int(plant[2]), int(plant[3]), *(round(found[side] + 0.1, 2) if found.get(side, -1) > -0.19 else None for side in ('from the west', 'from the north'))])
    return {'roars': roars, 'horns': horns, 'plants': plants}


def vex(paths: list[str]) -> dict:
    """The upward speed of vexes that have not begun to fly anywhere, tick by tick, by what they are in (three a scene, put back every 100 ticks)."""
    still: dict = {}
    for path in paths:
        for name, case in load(path).items():
            if name not in ('vexes in the air', 'vexes in water', 'vexes in webs', 'vexes on ladders'):
                continue
            for i in range(3):
                run = []
                for _, value in only(case['rows'], f'vex {i}'):
                    if not isinstance(value, list):
                        break
                    if value[3] or value[5]:
                        break
                    run.append(value[4])
                still.setdefault(name.split(' ', 1)[1], []).append(run)
    return {'upward speeds': still}


def comes(paths: list[str]) -> dict:
    """Of `patrols_come`: the difficulty and the tick of each patrol, and each member's place from the player and whether it leads."""
    out, asked = [], []
    for path in paths:
        level = ''
        for tick, what, value in load(path)['patrols']['rows']:
            if what == 'difficulty':
                level = value
                asked.append([tick, value])
            elif what == 'patrol':
                out.append([level, tick, value])
    return {'asked': asked, 'patrols': out}


def hurts(paths: list[str]) -> dict:
    """Of `tools/bds-gametest/scenarios/hurts.js`, for each mob and blow: the cause BDS named, the hits that landed and their least and most damage;
    then `[hits, events, times]`: how often so many hits landed in one tick with so many events of `on_hurt` and `on_hurt_by_player` (each mob names
    one event in both). Arenas with an error are left out, and so are the falls of a mob that a blow threw up."""
    struck: dict = {}
    for path in paths:
        for name, arena in json.loads(Path(path).read_text(encoding='utf-8'))['arenas'].items():
            if arena['errors'] or arena['ticks'] is None:
                continue
            kind, blow = re.fullmatch(r'hurts (\w+) struck by (.+)@\d+', name).groups()
            event = {'blaze': 'minecraft:on_hurt_event', 'pillager': 'minecraft:ranged_mode'}[kind]
            row = struck.setdefault((kind, blow), {'arenas': 0, 'causes': set(), 'damage': [], 'fired': Counter()})
            row['arenas'] += 1
            mine = [(tick, what, value) for tick, what, value in arena['events'] if value.get('who') == 'struck']
            hits: dict = {}
            for tick, what, value in mine:
                if what == 'entityHurt' and (blow == 'a fall' or value['cause'] != 'fall'):
                    hits.setdefault(tick, []).append(value)
            for tick, blows in hits.items():
                row['causes'] |= {value['cause'] for value in blows}
                row['damage'] += [value['damage'] for value in blows]
                row['fired'][len(blows), sum(at == tick and what == 'dataDrivenEntityTrigger' and value['event'] == event for at, what, value in mine)] += 1
    return {'struck': [{'struck': kind, 'by': blow, 'arenas': row['arenas'], 'cause': ' '.join(sorted(row['causes'])) or None, 'hits': len(row['damage']),
                        'damage': [min(row['damage']), max(row['damage'])] if row['damage'] else None,
                        'events': [[hits, events, times] for (hits, events), times in sorted(row['fired'].items())]}
                       for (kind, blow), row in sorted(struck.items())]}


def main() -> None:
    kind, out, *paths = sys.argv[1:]
    table = {'evoker': evoker, 'pillager': pillager, 'raid': raid, 'witch': witch, 'ravager': ravager, 'vex': vex, 'patrols': comes, 'hurts': hurts}[kind](paths)
    head = {'source': 'BDS 1.26.71, tools/bds-sweep/illager_fixture.py', 'runs': [Path(path).stem for path in paths]}
    lines = [f' {json.dumps(key)}: ' + (json.dumps(value, separators=(',', ':')) if not isinstance(value, list) or not value or not isinstance(value[0], (dict, list))
                                         else '[\n' + ',\n'.join('  ' + json.dumps(row, separators=(',', ':')) for row in value) + '\n ]') for key, value in {**head, **table}.items()]
    Path(out).write_bytes(('{\n' + ',\n'.join(lines) + '\n}\n').encode())
    print(out, Path(out).stat().st_size)


if __name__ == '__main__':
    main()
