"""Distils the results of `scenarios/monster_*.js` into the fixtures of unastar's monster tests.

    python tools/bds-gametest/monsters_fixture.py NAME RESULT.json [RESULT.json ...]

NAME is one of the functions of `FIXTURES`; the file goes to `crates/unastar/src/entity/mob/testdata/`.
"""

from __future__ import annotations

import json
import math
import sys
from collections import defaultdict
from pathlib import Path

from harness import value_at

OUT = Path(__file__).resolve().parents[2] / 'crates/unastar/src/entity/mob/testdata'
EYES = 1.62


def arenas(paths: list[Path]):
    """Every arena that played to its end without an error: its name without file and repeat, and what it saw."""
    for path in paths:
        result = json.loads(path.read_text(encoding='utf-8'))
        for name, arena in result['arenas'].items():
            if arena['ticks'] is not None and not arena['errors']:
                yield name.split(' ', 1)[1].split('@')[0], arena


def events(arena: dict, name: str) -> list[tuple[int, dict]]:
    return [(tick, fields) for tick, what, fields in arena['events'] if what == name]


def every_tick(track: list, first: int, last: int) -> dict[int, object]:
    """A track as one value a tick (faster than `value_at` for each)."""
    found, value, rows = {}, None, iter(track)
    row = next(rows, None)
    for tick in range(first, last + 1):
        while row and row[0] <= tick:
            value, row = row[1], next(rows, None)
        found[tick] = value
    return found


def spider_leaps(paths: list[Path]) -> dict:
    """The dropped spiders: each leap, and the ticks each fell with a target by its distance from the player's
    eyes (half blocks) and by the ticks since it took it (from 2 to 4 blocks away)."""
    leaps, near, waited = [], defaultdict(lambda: [0, 0]), defaultdict(lambda: [0, 0])
    for name, arena in arenas(paths):
        if 'dropped' not in name:
            continue
        kind = name.split()[0]
        player = arena['tracks']['player']['pos']
        for label, track in arena['tracks'].items():
            if not label.startswith(kind) or 'pos' not in track or 'rides' in track:
                continue
            first = track['pos'][0][0]
            last = next((tick for tick, here in track['here'] if not here), first + 30) - 1
            pos, vel, state, target = (every_tick(track.get(field, []), first, last) for field in ('pos', 'vel', 'is', 'target'))
            taken = None
            for tick in range(first + 1, last + 1):
                if target[tick] and taken is None:
                    taken = tick
                if 'onground' in (state[tick - 1] or '') and tick > first + 1:
                    break
                # A jockey's skeleton may have shot it: what it leaps at then stands elsewhere.
                if taken is None or target[tick] != 'player':
                    continue
                feet, there = pos[tick - 1], value_at(player, tick - 1)
                way = [round(there[i] - feet[i], 4) for i in range(3)]
                distance = math.hypot(way[0], way[1] + EYES, way[2])
                # Up at exactly 0.4: a push or a jump is another height.
                leapt = abs(vel[tick][1] - 0.4) < 0.001 and abs(pos[tick][1] - feet[1] - 0.4) < 0.001
                for table, key in ((near, math.floor(distance * 2) / 2), (waited, tick - taken)):
                    if table is near or 2 <= distance <= 4:
                        table[key][0] += 1
                        table[key][1] += leapt
                if leapt:
                    step = [round(pos[tick][i] - feet[i], 4) for i in range(3)]
                    leaps.append([kind, tick - taken, way, vel[tick - 1], step])
                    break
    return {'leaps': leaps, 'by_distance': [[k, *v] for k, v in sorted(near.items())], 'by_ticks': [[k, *v] for k, v in sorted(waited.items())]}


def creeper_water(paths: list[Path]) -> dict:
    """Explosions in water: how high the creeper's feet were over the floor in the last three ticks before, how
    deep the water was, the largest damage dealt and the blocks broken. And those on land beside them."""
    rows, land = [], []
    for name, arena in arenas(paths):
        words = name.split()
        if words[0] == 'bobbing':
            deep, difficulty, far = int(words[2]), 'Hard', 5
        elif words[0] in ('Easy', 'Normal', 'Hard'):
            deep, difficulty, far = 2 if words[1] == 'water' else 0, words[0], int(words[2])
        else:
            continue
        [(tick, blast)] = events(arena, 'explosion')
        hits = {hit['who']: hit['damage'] for at, hit in events(arena, 'before entityHurt') if at == tick}
        pushed = value_at(arena['tracks'].get('player', {}).get('vel', []), tick + 1)
        heights = [value_at(arena['tracks']['creeper']['pos'], tick - n)[1] for n in (3, 2, 1)]
        row = {'difficulty': difficulty, 'far': far, 'deep': deep, 'heights': heights, 'hits': hits, 'pushed': pushed, 'blocks': blast['blocks']}
        (rows if deep else land).append(row)
    return {'water': rows, 'land': land}


def hurts(arena: dict, who: str) -> list[list]:
    return [[tick, hit['damage'], hit['cause']] for tick, hit in events(arena, 'before entityHurt') if hit['who'] == who]


def notes(arena: dict, name: str) -> list[list]:
    return [[tick, value] for tick, what, value in arena['notes'] if what == name]


def creeper_kills(paths: list[Path]) -> dict:
    """What creepers leave: who answers for one a player lit, the heads of a charged one, the discs of archers."""
    rows = []
    for name, arena in arenas(paths):
        if not name.startswith(('lit by', 'charged beside', 'shot by', 'killed by')):
            continue
        items = sorted(track['item'][0][1] for track in arena['tracks'].values() if 'item' in track)
        dead = [[fields['who'], fields.get('by')] for _, fields in events(arena, 'entityDie')]
        orbs = sum(track.get('type', [[0, '']])[0][1] == 'xp_orb' for track in arena['tracks'].values())
        rows.append({'case': name, 'dead': dead, 'orbs': orbs, 'items': [item for item in items if not item.startswith('dirt*')]})
    return {'rows': rows}


def enderman(paths: list[Path]) -> dict:
    """Its target range, chase teleports, stares and how often it teleports by light and roof."""
    kept, stares, chases, rates, held = [], [], [], defaultdict(lambda: [0, 0]), defaultdict(lambda: [0, 0, 0])
    for name, arena in arenas(paths):
        if name.startswith('keeps') and (rows := notes(arena, 'apart')):
            # The first reading is of the tick the player was sent away in.
            kept.append([value for _, value in rows[1:]])
        elif name.startswith('stared'):
            track = arena['tracks'].get('enderman', {})
            gone = next((tick for tick, here in track.get('here', []) if not here), arena['ticks'])
            if 'pos' in track and gone > 20 and track['here'][0][0] == 1:
                stares.append([name.split()[-1], track.get('target', [[None, None]])[0][1]])
        elif name.startswith('chases from') and 'pos' in (track := arena['tracks'].get('enderman', {})):
            player = arena['tracks']['player']['pos']
            sent = {tick + n for tick, _ in notes(arena, 'from') for n in (0, 1)}
            for (_, before), (tick, after) in zip(track['pos'], track['pos'][1:]):
                if tick in sent or math.dist(before, after) < 3:
                    continue
                goal = value_at(player, tick - 1)
                far = math.dist(before, goal)
                if far > 17:
                    chases.append([round(after[i] - before[i] - (goal[i] - before[i]) * 16 / far, 3) for i in (0, 2)])
        elif name.startswith('held'):
            # Its anger ends after 25 seconds: only ticks with a target count.
            _, far, _, _, up, _ = name.split()
            way = math.hypot(int(far), int(up))
            aim = 12.5 + int(far) * 16 / way
            since = notes(arena, 'held')[0][0]
            target = every_tick(arena['tracks']['enderman'].get('target', []), 1, arena['ticks'])
            held[name][2] += sum(bool(target[tick]) for tick in range(since, 985))
            for tick, value in notes(arena, 'teleported'):
                if since < tick <= 985 and target[tick - 1]:
                    aimed = abs(value[0] - aim) < 4.6 and abs(value[2] - 8.5) < 4.6
                    held[name][0 if aimed else 1] += 1
        elif name.startswith(('noon under', 'night in light')):
            rates[name][0] += len(notes(arena, 'teleported'))
            rates[name][1] += arena['ticks']
    return {'kept': kept, 'stares': sorted(stares, key=str), 'chases': chases, 'rates': [[name, *rate] for name, rate in rates.items()],
            'held': [[name, *rate] for name, rate in held.items()]}


WIDTHS = {'chicken': 0.6, 'cat': 0.48, 'ocelot': 0.6, 'wolf': 0.6, 'sheep': 0.9, 'cow': 0.9, 'pig': 0.9, 'cave_spider': 0.7,
          'spider': 1.4, 'panda': 1.3, 'horse': 1.4, 'zombie_horse': 1.4}


def find_mount(paths: list[Path]) -> dict:
    """Rides of the young: when the mount came, when the rider sat, and how far apart they were two ticks and one tick before."""
    rides, boxed = [], []
    for name, arena in arenas(paths):
        tracks = arena['tracks']
        baby = tracks.get('baby', {})
        if 'in a box' in name:
            boxed.append([name.split()[0], notes(arena, 'open')[0][0], baby['rides'][0][0] if 'rides' in baby else None])
            continue
        if 'finds' not in name and 'rides a' not in name:
            continue
        mount = tracks.get('chicken') or tracks.get('mount')
        late = notes(arena, 'chicken')
        tick = baby['rides'][0][0] if 'rides' in baby else None
        apart = [round(math.dist(value_at(baby['pos'], tick - n), value_at(mount['pos'], tick - n)), 3) for n in (2, 1)] if tick and tick > 2 else None
        start = value_at(baby['pos'], 1 if not late else late[0][0])
        rides.append({'rider': baby['type'][0][1], 'mount': mount['type'][0][1], 'width': WIDTHS[mount['type'][0][1]],
                      'came': late[0][0] if late else 0, 'start': start, 'at': mount['pos'][0][1], 'ride': tick, 'apart': apart})
    return {'rides': rides, 'boxed': boxed}


def turtle_eggs(paths: list[Path]) -> dict:
    """The stompers from the tick they come near to the one the eggs are gone."""
    rows = []
    for name, arena in arenas(paths):
        if not name.endswith('stomps eggs'):
            continue
        blocks = arena['tracks']['blocks']['7 0 7']
        pos = every_tick(arena['tracks']['mob']['pos'], 1, blocks[1][0])
        rows.append({'kind': name.split()[0], 'eggs': blocks[0][1], 'gone': blocks[1], 'from': 1, 'pos': [pos[tick][:2] for tick in pos]})
    return {'rows': rows}


def breath(paths: list[Path]) -> dict:
    """The hits of a mob under water and in blocks."""
    rows = []
    for name, arena in arenas(paths):
        if ' inside ' in name:
            kind, block = name.split(' inside ')
            # A slime hopped out of the block and into the barrier around, an enderman teleported away.
            if kind not in ('slime', 'enderman') and (kind, block) != ('silverfish', 'stone'):
                rows.append({'kind': kind, 'block': block, 'walled': 0, 'hits': hurts(arena, 'mob')})
        elif 'walled in' in name:
            rows.append({'kind': name.split()[0], 'block': 'stone', 'walled': notes(arena, 'walled')[0][0], 'hits': hurts(arena, 'mob')})
    return {'rows': rows}


def slime_float(paths: list[Path]) -> dict:
    """How fast a floating slime rises, tick by tick, until it is near the surface (3.2 up)."""
    rows = []
    for name, arena in arenas(paths):
        if ' floats in ' in name:
            size, kind, _, _, liquid = name.split()
            track = arena['tracks']['mob']
            pos, vel = every_tick(track['pos'], 1, 100), every_tick(track['vel'], 1, 100)
            top = next((tick for tick in pos if pos[tick][1] > 2), 101)
            rows.append({'kind': kind, 'size': size, 'liquid': liquid, 'up': [vel[tick][1] for tick in range(1, top)]})
    return {'rows': rows}


def spear(paths: list[Path]) -> dict:
    """Whom a zombie's spear hit beside its target: `[tick, hit, target the tick before]`."""
    rows = []
    for name, arena in arenas(paths):
        if 'with a spear' not in name:
            continue
        mob = arena['tracks']['mob']
        hits = [[tick, hit['who'], value_at(mob.get('target', []), tick - 1),
                 [round(value_at(arena['tracks'][hit['who']]['pos'], tick - 1)[i] - value_at(mob['pos'], tick - 1)[i], 2) for i in range(3)]]
                for tick, hit in events(arena, 'before entityHurt') if hit.get('by') == 'mob']
        rows.append({'case': name, 'hits': hits})
    return {'rows': rows}


def drowned_throw(paths: list[Path]) -> dict:
    """A drowned's hits on a player: the player's motion before, and what the hit made of it."""
    rows = []
    for name, arena in arenas(paths):
        if not name.startswith('drowned hits'):
            continue
        track = arena['tracks']['player']
        for tick, _ in events(arena, 'before entityHurt'):
            before, after = value_at(track['vel'], tick - 1), value_at(track['vel'], tick + 1)
            at, mob = value_at(track['pos'], tick - 1), value_at(arena['tracks']['mob']['pos'], tick - 1)
            # Not one the wall stops.
            if at[0] > 1.4 and after:
                rows.append({'where': name.removeprefix('drowned hits a ').removeprefix('player in '), 'way': [round(at[i] - mob[i], 4) for i in (0, 2)],
                             'before': before, 'after': after})
    return {'rows': rows}


def melee_pane(paths: list[Path]) -> dict:
    """Bites before, behind and after a pane of glass between a mob and its target, counted from the pane and its end."""
    rows = []
    for name, arena in arenas(paths):
        if name.endswith('loses sight') and notes(arena, 'target')[0][1]:
            kind = name.split()[0]
            pane, gone = notes(arena, 'pane')[0][0], notes(arena, 'open')[0][0]
            bites = [tick for tick, hit in events(arena, 'before entityHurt') if hit.get('by') == 'mob']
            if value_at(arena['tracks']['mob']['pos'], gone - 1)[1] == 0 and kind != 'enderman':
                rows.append([kind, [tick - pane for tick in bites if tick <= gone], [tick - gone for tick in bites if tick > gone]])
    return {'rows': rows}


def first_step(paths: list[Path]) -> dict:
    """Ticks from the one a standing mob takes its target in to its first step, by kind."""
    waits = defaultdict(lambda: defaultdict(int))
    for _, arena in arenas(paths):
        for track in arena['tracks'].values():
            if 'pos' not in track or not (target := track.get('target')) or not target[0][1]:
                continue
            taken = target[0][0]
            step = next((tick for tick, (x, _, z) in track['vel'] if abs(x) + abs(z) > 1e-4), None)
            # One that strolled before or had no way at once says nothing.
            if step is not None and taken - 1 <= step <= taken + 5:
                waits[track['type'][0][1]][step - taken] += 1
    return {'waits': [[kind, sorted(ticks.items())] for kind, ticks in sorted(waits.items())]}


def snow_and_light(paths: list[Path]) -> dict:
    """Powder snow under small and large feet, what a skeleton becomes in it, names, ladders and light under a roof."""
    snow, names, pens, light, stays, strays = [], [], [], [], [], []
    for name, arena in arenas(paths):
        mob = arena['tracks'].get('mob', {})
        kind = name.split()[0]
        if name.endswith('in powder snow'):
            told = [[tick, fields['who'], fields['event']] for tick, fields in events(arena, 'dataDrivenEntityTrigger')]
            became = [[track['type'][0][0], track['type'][0][1]] for label, track in arena['tracks'].items() if label != 'mob' and 'type' in track]
            snow.append({'kind': kind, 'lowest': min(pos[1] for _, pos in mob['pos']), 'events': told, 'became': became})
        elif name.endswith('and alone'):
            names.append([kind, ' '.join(name.split()[1:-2]), bool(value_at(mob['here'], 50))])
        elif name.endswith('pen of ladders'):
            pens.append([kind, max(pos[1] for _, pos in mob['pos'])])
        elif name == 'light under a roof':
            light = [value for _, value in notes(arena, 'light')]
        elif name == 'a new stray fights':
            [born] = [tick for tick, _ in notes(arena, 'stray')]
            shots = [tick - born for tick, fields in events(arena, 'entitySpawn') if fields['who'].startswith('arrow')]
            strays.append([born, shots])
        elif name.endswith('flees the sun') and mob.get('fire'):
            stays.append([kind, arena['ticks'], mob['pos'][-1][1], (mob.get('fire') or [[None]])[0][0]])
    return {'snow': snow, 'names': names, 'pens': pens, 'light': light, 'flights': stays, 'strays': strays}


def enderman_blocks(paths: list[Path]) -> dict:
    """Blocks endermen put down by what they held and stood on, and the ticks they had for it, of all of them together.
    Arenas a timeout cut off count as far as they came."""
    rows = defaultdict(lambda: [0, 0])
    for path in paths:
        for name, arena in json.loads(path.read_text(encoding='utf-8'))['arenas'].items():
            if ' over ' not in name or arena['errors']:
                continue
            row = rows[name.split(' ', 1)[1].split('@')[0]]
            tracks = arena['tracks']
            last = arena['ticks'] or max(change[0] for track in tracks.values() for changes in track.values() for change in changes)
            row[0] += sum(not value.startswith('air') for changes in tracks.get('blocks', {}).values() for _, value in changes[1:])
            for track in tracks.values():
                here = track.get('here', [])
                row[1] += sum(end - start for (start, there), (end, _) in zip(here, [*here[1:], [last, None]]) if there)
    return {'rows': [[*name.split(' over '), *row] for name, row in rows.items()]}


def cures(paths: list[Path]) -> dict:
    """Ticks from the apple to the villager, by what stands around, and the villager's health, effects and name."""
    rows = []
    for name, arena in arenas(paths):
        fed = {label: tick for tick, (label, done) in notes(arena, 'fed') if done}
        tracks = arena['tracks']
        healed = [(track['type'][0][0], label, track) for label, track in tracks.items() if track.get('type', [[0, '']])[0][1] == 'villager_v2']
        for label, tick in fed.items():
            patient = tracks[label]
            gone = next((at for at, here in patient['here'] if not here), None)
            place = patient['pos'][-1][1]
            villager = min((one for one in healed if one[0] == gone), key=lambda one: math.dist(one[2]['pos'][0][1], place), default=None)
            after = {'hp': villager[2]['hp'][:3], 'effects': {f: v[0] for f, v in villager[2].items() if f.startswith('effect')}} if villager else {}
            during = {f: v[:2] for f, v in patient.items() if f.startswith('effect')}
            fell = sorted(track['item'][0][1] for track in tracks.values() if 'item' in track and track['item'][0][0] == gone)
            rows.append({'help': name, 'fed': tick, 'fell': fell, 'took': gone and gone - tick, 'hp': patient['hp'][:4], 'during': during, 'after': after})
    return {'rows': rows}


FIXTURES = {'spider-leaps': spider_leaps, 'creeper-water': creeper_water, 'creeper-kills': creeper_kills, 'enderman': enderman,
            'find-mount': find_mount, 'turtle-eggs': turtle_eggs, 'breath': breath, 'slime-float': slime_float, 'spear': spear,
            'drowned-throw': drowned_throw, 'melee-pane': melee_pane, 'snow-and-light': snow_and_light, 'cures': cures, 'first-step': first_step,
            'enderman-blocks': enderman_blocks}


def main() -> int:
    name, *paths = sys.argv[1:]
    data = {'bds': '1.26.71', 'from': 'tools/bds-gametest/monsters_fixture.py', **FIXTURES[name]([Path(path) for path in paths])}
    # One row a line, so that a diff can be read.
    lines = ',\n'.join(f'{json.dumps(key)}:' + ('[\n' + ',\n'.join(json.dumps(row, separators=(',', ':')) for row in value) + '\n]' if isinstance(value, list) else json.dumps(value)) for key, value in data.items())
    out = OUT / f'bds-1.26.71-{name}.json'
    out.write_text('{' + lines + '}\n', encoding='utf-8', newline='\n')
    print(out, out.stat().st_size // 1024, 'KB', {key: len(value) for key, value in data.items() if isinstance(value, (list, dict))})
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
