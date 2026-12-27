"""The committed table of the Nether recordings: `python distill.py FOLDER OUT.json [CAPTURE_FOLDER ...]`.

FOLDER holds the results of `harness.py run` of the scenario files beside this script, any number of files with any
part of their arenas. Everything a test compares is in the table; the tracks themselves (30 MB) are not kept.
"""

from __future__ import annotations

import json
import math
import re
import sys
from pathlib import Path

from dances import table as observed


def at(track, tick):
    found = None
    for t, value in track:
        if t > tick:
            break
        found = value
    return found


class Arena:
    def __init__(self, name, raw):
        self.file, self.name = name.split(' ', 1)
        self.name = self.name.split('@')[0]
        self.raw, self.tracks, self.ticks = raw, raw['tracks'], raw['ticks']

    def events(self, *names):
        return [e for e in self.raw['events'] if e[1] in names]

    def noted(self, what):
        return next(t for t, name, _ in self.raw['notes'] if name == what)

    def note(self, what):
        return next((value for _, name, value in self.raw['notes'] if name == what), None)

    def pos(self, label, tick):
        return at(self.tracks[label]['pos'], tick)

    def hurts(self, who):
        return [(t, e) for t, _, e in self.events('entityHurt') if e['who'] == who]

    def of_type(self, kind):
        return [(label, track) for label, track in self.tracks.items() if track.get('type', [[0, '']])[0][1] == kind and 'pos' in track]


def ghast_legs(arena, speed=0.03, drag=0.91):
    """The points of a ghast's flight, from its pushes: `[first tick, ticks, feet, point or None]`, and the ticks it
    did not push (`None` for the leg)."""
    track = arena.tracks['ghast']['pos']
    feet = {t: at(track, t) for t in range(1, arena.ticks - 2)}
    legs, points, before = [], None, (0, 0, 0)
    reach = [(x, y, z) for x in range(-14, 15) for y in range(-10, 11) for z in range(-14, 15)]
    for t in range(2, arena.ticks - 2):
        here = feet[t - 1]
        now = [b - a for a, b in zip(here, feet[t])]
        push = [n - drag * b for n, b in zip(now, before)]
        before, size = now, math.hypot(*push)
        if abs(size - speed) > 0.0012:
            points = None
            legs.append([t, 1, here, 'refused' if size < 0.001 else 'bumped'])
            continue
        unit = [p / size for p in push]

        def aimed(point):
            way = [p - h for p, h in zip(point, here)]
            far = math.hypot(*way) or 1e-9
            return math.dist([w / far for w in way], unit) < 0.012
        kept = [p for p in points if aimed(p)] if points else []
        if not kept:
            base = [math.floor(h) for h in here]
            kept = [p for p in (tuple(b + o for b, o in zip(base, offset)) for offset in reach) if aimed(p)]
            legs.append([t, 0, here, None])
        points = kept
        legs[-1][1] += 1
        legs[-1][3] = points[0] if len(points) == 1 else None
    return legs


def main(folder: Path, out: Path, *captures: str) -> None:
    # A scene played again replaces its older recording as a whole.
    newest: dict[str, tuple[str, list[Arena]]] = {}
    for path in folder.glob('*.json'):
        result = json.loads(path.read_text(encoding='utf-8'))
        for name, raw in result['arenas'].items():
            if raw['ticks'] and not raw['errors']:
                arena = Arena(name, raw)
                when, kept = newest.get(arena.name, ('', []))
                if result['played'] > when:
                    when, kept = result['played'], []
                if result['played'] == when:
                    newest[arena.name] = (when, [*kept, arena])
    arenas = [arena for _, kept in newest.values() for arena in kept]
    table: dict = {
        'bds_version': '1.26.71',
        'method': 'tools/bds-gametest/scenarios/nether (shooters.js, piglins.js, walkers.js) played with harness.py on BDS 1.26.71, distilled by '
                  'distill.py beside them. Positions are blocks from the arena corner, velocities blocks a tick, ticks counted as each key says. '
                  'docs/research/nether-mobs-bds-1.26.71.md tells the scenes.',
    }
    named = lambda pattern: [(a, m) for a in arenas if (m := re.fullmatch(pattern, a.name))]

    # --- blaze
    a = named('blaze fall alone')[0][0]
    table['blaze_fall'] = [at(a.tracks['blaze']['vel'], t)[1] for t in range(2, 22)]
    heights: dict = {'cow': [], 'chicken': []}
    for a, m in named('blaze heights over (cow|chicken)'):
        if not a.tracks['blaze'].get('target'):
            continue
        for start in range(101, 1100, 100):
            ys = [a.pos('blaze', t)[1] for t in range(start, start + 99)]
            if ys[-1] == ys[-5]:
                heights[m[1]].append(round(ys[-1] - 30, 1))
    table['blaze_height_over_target_feet'] = heights
    steps = {round(at(a.tracks['blaze']['vel'], t)[1], 3) for a, m in named('blaze heights over (cow|chicken)') for t in range(5, a.ticks - 1)}
    table['blaze_vertical_speeds'] = sorted(steps)
    hurt = {}
    for a, m in [*named('blaze hurt'), *named('blaze hurt by')]:
        marks = a.raw['notes']
        for n, (tick, what, _) in enumerate(marks):
            end = marks[n + 1][0] if n + 1 < len(marks) else a.ticks
            fired = sum(e['event'] == 'minecraft:on_hurt_event' for t, _, e in a.events('dataDrivenEntityTrigger') if tick <= t < end)
            damage = [e['damage'] for t, e in a.hurts('blaze') if tick <= t < end]
            hurt.setdefault(what, {'on_hurt_events': set(), 'damage': set()})
            hurt[what]['on_hurt_events'].add(fired)
            hurt[what]['damage'].update(damage)
    # A script's snowball or egg is put down to itself, whoever `owner` says: only what a player threw tells.
    for what in [w for w in hurt if w.split()[0] in ('snowball', 'egg') and not w.endswith('nobody')]:
        del hurt[what]
    for a, m in named('blaze pelted (snowball|egg) (.*)'):
        for n, (t, e) in enumerate(a.hurts('mob')):
            fired = sum(x['event'] == 'minecraft:on_hurt_event' for k, _, x in a.events('dataDrivenEntityTrigger') if k == t)
            row = hurt.setdefault(m[1] + ' of player', {'on_hurt_events': set(), 'damage': set()})
            row['on_hurt_events'].add(fired)
            row['damage'].add(e['damage'])
    table['blaze_hurt'] = {what: {k: sorted(v) for k, v in row.items()} for what, row in hurt.items()}

    # --- ghast and fireballs
    refused, points, arrivals, turns = 0, [], [], []
    for a, _ in named('ghast halls'):
        legs, last = ghast_legs(a), 0
        for n, (start, ticks, feet, point) in enumerate(legs[:-1]):
            if point == 'refused':
                refused += 1
            elif point not in (None, 'bumped'):
                left = math.dist(a.pos('ghast', start + ticks - 1), point)
                if start > 2:
                    points.append([point[k] - math.floor(feet[k]) for k in range(3)] + list(point))
                if left < 1:
                    arrivals.append(left)
                elif legs[n + 1][3] != 'bumped':
                    turns.append(start + ticks - last)
                    last = start + ticks
    table['ghast_hall'] = {'size': [48, 38, 48], 'refused_draws': refused, 'kept_draws': len(points), 'arrivals': len(arrivals), 'farthest_arrival': round(max(arrivals), 3),
                           'offset_min': [min(p[k] for p in points) for k in range(3)], 'offset_max': [max(p[k] for p in points) for k in range(3)],
                           'point_min': [min(p[k] for p in points) for k in range(3, 6)], 'point_max': [max(p[k] for p in points) for k in range(3, 6)],
                           'ticks_between_turns': sorted(turns)}
    a = named('ghast in water')[0][0]
    table['ghast_in_water'] = [at(a.tracks['ghast']['vel'], t)[1] for t in range(1, 50)]
    table['ghast_breath'] = [{'case': m[1], 'head_block': a.note('head block')[0], 'hurt': [[t - 2, e['damage']] for t, e in a.hurts('ghast')][:3]} for a, m in named('ghast breath (.*)')]
    rows = []
    for a, m in named('(fireball|small_fireball) hit (.*)'):
        t, track = a.noted('hit'), a.of_type(m[1])[0][1]
        view = a.note('view')
        rows.append({'ball': m[1], 'view': [round(view[k], 4) for k in 'xyz'], 'before': at(track['vel'], t), 'after': at(track['vel'], t + 1), 'owner': a.note('owner')})
    for a, m in named('ghast gets its own'):
        for t, what, _ in a.raw['notes']:
            for _, track in a.of_type('fireball'):
                if what == 'hit' and track['here'][0][0] <= t and (after := dict(track['vel']).get(t + 1)):
                    rows.append({'ball': 'fireball', 'shot_by': 'ghast', 'before_speed': round(math.hypot(*(at(track['vel'], t))), 3), 'after_speed': round(math.hypot(*after), 3)})
    table['hit_back'] = rows
    rows = []
    for a, m in named('(fireball|small_fireball) pelted by (snowball|egg) at .*'):
        met = [e for _, _, e in a.events('projectileHitEntity') if e['who'].startswith(m[2]) and 'fireball' in e['hits']]
        track, start, view = a.of_type(m[1])[0][1], a.noted('throws'), a.note('view')
        rows.append({'ball': m[1], 'by': m[2], 'met': bool(met), 'view': [round(view[k], 4) for k in 'xyz'], 'before': at(track['vel'], start), 'after': at(track['vel'], start + 8), 'owner': a.note('owner')})
    for a, m in named('(fireball|small_fireball) met by (arrow)'):
        met = [e for _, _, e in a.events('projectileHitEntity') if e['who'].startswith(m[2]) and 'fireball' in e['hits']]
        track, start = a.of_type(m[1])[0][1], a.noted('resent')
        rows.append({'ball': m[1], 'by': m[2], 'met': bool(met), 'view': [0, 0, 1], 'before': at(track['vel'], start + 1), 'after': at(track['vel'], start + 15), 'owner': a.note('owner')})
    table['balls_met'] = rows
    rows = []
    for a, m in named('(fireball|small_fireball) of (player|shooter|nobody) on (.*)'):
        hits = a.hurts('victim')
        impact = next((x for x in hits if x[1]['cause'] == 'projectile'), None)
        blast = next((t for t, _, e in a.events('explosion')), None)
        met = next(t for t, _, e in a.events('projectileHitEntity') if 'fireball' in e['who'])
        rows.append({'ball': m[1], 'owner': m[2], 'victim': m[3], 'damage': impact and impact[1]['damage'], 'explodes_after': blast and blast - met})
    table['ball_damage'] = rows

    # --- what stone does
    table['buried'] = [{'mob': m[1], 'hurt': [[t - a.noted('buried'), e['damage']] for t, e in a.hurts('mob') if e['cause'] == 'suffocation'][:4]} for a, m in named('buried (.*)')]
    table['ghast_inside'] = [{'block': m[1], 'hurt': [[t - 2, e['damage']] for t, e in a.hurts('ghast')][:3]} for a, m in named('ghast inside (.*)')]

    table['player_in_stone'] = [[[t - a.noted('buried'), e['damage']] for t, e in a.hurts('player')] for a, _ in named('player in stone')]
    a = named('pillager told')[0][0]
    told = {what: sum(e['event'] == 'minecraft:ranged_mode' and a.noted(what) <= t < a.noted(what) + 30 for t, _, e in a.events('dataDrivenEntityTrigger')) for what in ('golem', 'nobody', 'player')}
    for a, m in named('pillager pelted (snowball|egg) .*'):
        told[m[1] + ' of player'] = sum(e['event'] == 'minecraft:ranged_mode' for _, _, e in a.events('dataDrivenEntityTrigger')) // len(a.hurts('mob'))
    table['pillager_told'] = told

    # --- piglins and hoglins
    rows = []
    for a, m in named(r'barter (thrown player|handed|two players)(.*)'):
        t = a.noted('gold')
        for _, track in a.of_type('item'):
            if track['here'][0][0] > t + 50:
                people = [a.pos(label, t)[:3] for label in ('player', 'giver', 'nearer') if label in a.tracks]
                pig = a.pos('piglin', t)
                rows.append({'players': [[round(p[k] - pig[k], 1) for k in range(3)] for p in people], 'after': track['here'][0][0] - t,
                             'from': [round(track['pos'][0][1][k] - pig[k], 3) for k in range(3)], 'velocity': track['vel'][0][1]})
                break
    table['barter'] = rows
    rows = []
    for a, m in named(r'(hoglin|piglin) avoids (\S+) (\d+) (\d+)'):
        block, t = [16.5 + int(m[3]), int(m[4]) + 0.5, 16.5], a.noted('placed')
        far = [math.dist(a.pos('mob', k), block) for k in range(t, a.ticks - 1)]
        fast = [math.dist(a.pos('mob', k), a.pos('mob', k + 1)) for k in range(t, min(t + 25, a.ticks - 2))]
        end = next((k - t for k, _, e in a.events('dataDrivenEntityTrigger') if k > t and e['event'] == 'escaped_event'), None)
        rows.append({'mob': m[1], 'block': m[2], 'far': int(m[3]), 'up': int(m[4]), 'fled': max(fast) > 0.15,
                     'escaped_at': round(far[end], 1) if end and max(fast) > 0.15 else None})
    table['avoid_block'] = rows
    rows = []
    for a, m in named(r'sees (\S+) (\S+) (\S+) (\S+)') + named(r'others (creeper|villager_v2|spider) (\S+)() (\S+)'):
        free = a.noted('free')
        step = lambda t: math.dist(a.pos('mob', t), a.pos('mob', t + 1))
        # Those that notice run at once; later ones have come nearer on a stroll.
        rows.append({'mob': m[1], 'foe': m[2], 'looks': m[3] or None, 'far': float(m[4]), 'flees': any(step(t) > 0.12 for t in range(free, free + 20))})
    table['flees_at'] = rows
    rows = []
    for a, m in named(r'door (piglin|piglin_brute) (through|gone)'):
        swings = [[t, 'open_bit=true' in state] for t, state in a.tracks['blocks']['8 0 4']][1:3]
        rows.append({'mob': m[1], 'case': m[2], 'opens_from_middle': round(8.5 - a.pos('mob', swings[0][0])[0], 3), 'shuts_from_middle': round(a.pos('mob', swings[1][0])[0] - 8.5, 3), 'open_ticks': swings[1][0] - swings[0][0]})
    table['doors'] = rows
    rows = []
    for a, m in named('hits (.*)'):
        ticks = [t for t, _ in a.hurts('player')]
        knock = [max((at(a.tracks['player']['vel'], k) for k in range(t, t + 4)), key=lambda v: math.hypot(*v)) for t in ticks]
        rows.append({'mob': m[1], 'damage': [e['damage'] for _, e in a.hurts('player')], 'gaps': [b - c for b, c in zip(ticks[1:], ticks)],
                     'knock_across': [round(math.hypot(v[0], v[2]), 3) for v in knock], 'knock_up': [v[1] for v in knock]})
    table['hits'] = rows
    table['sight'] = [{'mob': m[1], 'case': m[2], 'hits': sum(t >= a.noted('placed') for t, _ in a.hurts('player'))}
                      for a, m in named(r'sight (\S+) (.*)')]
    table['arrows_at'] = [{'mob': m[1], 'baby': 'baby' in m[2], 'side': float(m[3]), 'up': float(m[4]), 'hit': bool(a.events('projectileHitEntity'))}
                          for a, m in named(r'arrow at (\S+) (\S+) (\S+) (\S+)')]
    done = lambda a, start: sorted(t - start.get(e['who'], 0) for t, _, e in a.events('dataDrivenEntityTrigger') if e['event'] == 'attack_cooldown_complete_event')
    table['rest_ticks'] = {'piglin': sorted(t for a, _ in named('rest') for t in done(a, {})), 'hoglin': sorted(
        t for a, _ in named('rest hoglins') for t in done(a, {e['who']: t for t, _, e in a.events('dataDrivenEntityTrigger') if e['event'] == 'escaped_event'}))}
    table['anger'] = [{'mob': m[1], 'resting': m[2] == 'resting', 'targets_after': {label: next((t - a.noted('hit') for t, who in a.tracks[label].get('target', []) if who), None)
                       for label in ('hit', 'near', 'far', 'beyond')}} for a, m in named('anger (.*) (rested|resting)')]
    table['turns'] = [{'mob': m[1], 'persistent': m[2] == 'persistent', 'after': a.tracks['adult']['here'][-1][0], 'stays_alone': all(x['here'][-1][1] for _, x in a.of_type('zoglin' if m[1] == 'hoglin' else 'zombie_pigman'))}
                      for a, m in named('turns (.*) (persistent|plain)')]
    table['go_home'] = [round(min(math.dist(a.pos('brute', t), [4.5, 0, 4.5]) for t in range(10, a.ticks - 1)), 2) for a, _ in named('brute goes home')]

    table['brute_picks'] = [{'first': m[1], 'target': a.tracks['brute']['target'][0][1], 'kept': all(t > a.ticks - 5 for t, _ in a.tracks['brute']['target'][1:])}
                            for a, m in named('brute picks (.*)')]
    table['babies_mount_at'] = sorted(track['rides'][0][0] for a, _ in named('babies mount') for track in a.tracks.values() if track.get('rides'))
    rows = []
    for a, m in named(r'eggs (\d+)'):
        x = float(m[1]) + 2.5
        near = next((t for t in range(2, a.ticks - 1) if max(abs(a.pos('pigman', t)[0] - x), abs(a.pos('pigman', t)[2] - 4.5)) < 1), None)
        gone = next((t for t, state in a.tracks['blocks'][f'{2 + int(m[1])} 0 4'] if state == 'air'), None)
        rows.append({'far': int(m[1]), 'gone_after': gone and gone - near})
    table['eggs'] = rows

    # --- strider and magma cube
    a = named('strider sunk')[0][0]
    ys = [a.pos('strider', t)[1] for t in range(1, a.ticks - 1)]
    rides = {}
    for a, m in named('strider ridden on (lava|land)'):
        rides[m[1]] = round((a.pos('strider', 200)[0] - a.pos('strider', 100)[0]) / 100, 4)
    speeds = {}
    for a, m in named('strider lane (lava|land)') + named('(pig) lane'):
        use, x = a.noted('use'), lambda t: a.pos('strider', t)[0]
        # The second lane of each runs into the first arena's neighbour.
        if m[1] in speeds:
            continue
        speeds[m[1]] = {'plain': round(x(use - 5) - x(use - 6), 4), 'boosted': round(x(use + 26) - x(use + 25), 4)}
    table['steered'] = speeds
    a = named('strider lane lava')[0][0]
    use = a.noted('use')
    table['boost_ticks'] = next(t for t in range(use + 300, use + 400) if a.pos('strider', t + 1)[0] - a.pos('strider', t)[0] < 0.55) - use
    table['strider_seeks_lava'] = {'runs': len(named('strider (seeks|lava \\d+ away).*')), 'fastest_on_land': round(max(
        math.dist(p, q) for a, _ in named('strider seeks .*') for t in range(2, a.ticks - 2)
        if (p := a.pos('strider', t))[1] == 3 == (q := a.pos('strider', t + 1))[1]), 4), 'tempted_on_land': round(max(
        math.dist(a.pos('strider', t), a.pos('strider', t + 1)) for a, _ in named('strider tempted land') for t in range(30, 100)), 4)}
    table['strider_brings'] = [{'piglin': bool(a.of_type('zombie_pigman')), 'baby_rides': bool(a.tracks['strider#1'].get('rides'))} for a, _ in named('strider brings a piglin')]
    table['wades'] = [{'mob': m[1], 'hurt': [[t - 2, e['damage']] for t, e in a.hurts('mob')][:2]} for a, m in named('wades (.*)') if a.tracks['mob'].get('pos')]
    table['strider'] = {'lava_blocks_deep': 3, 'rise_a_tick': round((ys[200] - ys[100]) / 100, 4), 'rests_at': ys[-1], 'ridden_speed': rides}
    table['magma_touch'] = [{'size': m[1], 'victim': m[2], 'damage': sorted({e['damage'] for _, e in a.hurts('player' if m[2] == 'player' else 'golem') if e.get('by') == 'cube'})}
                            for a, m in named('magma (small|medium|large) on (player|iron_golem)')]
    # Those of one tick at one place are a herd.
    herds: dict = {}
    for a, _ in named(r'herds \d+'):
        place: dict = {}
        for _, what, spawned in a.raw['notes']:
            for t, kind, x, y, z, _, biome in spawned if what == 'spawned' else []:
                place.setdefault((t, kind, x, y, z), []).append(biome)
        for (_, kind, *_), biomes in place.items():
            sizes = herds.setdefault(kind, {}).setdefault(biomes[0], {})
            sizes[str(len(biomes))] = sizes.get(str(len(biomes)), 0) + 1
    table['herds'] = herds
    if captures:
        table.update(observed(captures))
    text = json.dumps(table, separators=(',', ':'))
    out.write_text(re.sub(r',"(?=[a-z_]+":[\[{])', ',\n"', text) + '\n', encoding='utf-8')
    print(out, out.stat().st_size, {k: len(v) for k, v in table.items() if isinstance(v, (list, dict))})


if __name__ == '__main__':
    main(Path(sys.argv[1]), Path(sys.argv[2]), *sys.argv[3:])
