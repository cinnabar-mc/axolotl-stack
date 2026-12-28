"""The runs of the `shulkers_*` groups as one compact table: values only, no packets, no names of players.

The runs themselves are not kept. After they were gone the table lost three blocks that had been typed in by hand, and the rows of
`pistons` in which no two runs were alike got null for the [0, 0, 0] this file wrote for them until then; it writes null now."""
import os, collections, glob, json, math, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from peek import parse
from flight import fit
C = os.environ['BDS_RUNTIME']+'/captures/technical/shulkers_'
runs = lambda g: [f for f in sorted(glob.glob(f'{C}{g}-*Z.json')) if '"rows": []' not in open(f).read(400)]
load = lambda f: json.load(open(f))
rows = lambda case, what: [(r[0], r[2]) for r in case['rows'] if r[1] == what]
count = lambda it: dict(sorted(collections.Counter(it).items()))
out = {}

def idle():
    t = {w: {'shulkers': 0, 'openings': 0, 'shut_ticks': 0, 'open_for': collections.Counter(), 'opens_to': collections.Counter(), 'sound_after': collections.Counter()} for w in ('floor', 'boat')}
    for f in runs('idle'):
        o = parse(f)
        for _, (i, u, where) in rows(load(f)['idle'], 'is'):
            q = t[where]; q['shulkers'] += 1; shown, since, first = 0, 1, True
            for e in o[u]:
                if e[1] == 64 and e[2] != shown:
                    if e[2]: q['openings'] += 1; q['shut_ticks'] += e[0] - since; q['opens_to'][e[2]] += 1
                    else: q['open_for'][e[0] - since] += 1
                    since, shown = e[0], e[2]
                elif e[1] == 'sound' and e[2].startswith('shulker.'): q['sound_after'][e[0] - since] += 1
            if not shown: q['shut_ticks'] += 2401 - since
    return {w: {k: count(v.elements()) if isinstance(v, collections.Counter) else v for k, v in q.items()} for w, q in t.items()}

def shots():
    res = []
    for f in runs('shots')[-1:]:
        o = parse(f)
        for name, case in load(f).items():
            dx, dz = map(int, name.split()[1:]); u = rows(case, 'is')[0][1]
            born = sorted(s['from'] for _, s in rows(case, 'shot'))
            who = [w for _, w in rows(case, 'player')]
            opens = [e[0] for e in o[u] if e[1] == 64 and e[2] == 100][:1]
            res.append({'shulker': [dx, 0, dz], 'player': who[0], 'then': who[2] if len(who) > 2 else who[-1], 'shots': len(born), 'opens': opens, 'first': born[:1],
                        'every': count(b - a for a, b in zip(born, born[1:])), 'hurts': count(h[0] for _, h in rows(case, 'hurt') if h[1] == 'projectile'), 'lifts': count(str(h) for _, h in rows(case, 'lift'))})
    return res

def flee():
    res = []
    HITS = [[30, 1], [22, 1], [17, 1], [16.5, 1], [16, 1], [15.5, 1], [15, 1], [12, 1], [8, 1], [3, 1], [30, 16], [30, 25]]
    go = collections.Counter(); n = 0
    for f in runs('flee'):
        n += 200
        for u, e in parse(f).items():
            at = [x for x in e if x[1] == 'sound' and x[2] == 'spawn'][0][3]
            if at[0] > 0: continue
            i = round((at[2] + 21.5) / 9) * 4 + round((at[0] + 53.5) / 9)
            for x in e:
                if x[1] == 'sound' and x[2] == 'teleport': go[(x[0] // 14 + i) % 12] += 1
    return [{'health': h, 'damage': d, 'hits': n, 'flees': go[i]} for i, (h, d) in enumerate(HITS)]

def flights():
    """Where bullets were each tick (thousandths of a block from the shulker's cell), by scene."""
    CASES = {'east wall, west': ([1, 0, 0], [-8, 0, 0]), 'east wall, diagonal': ([1, 0, 0], [-5, 0, 6]), 'south wall': ([0, 0, 1], [5, 0, -6]), 'north wall': ([0, 0, -1], [-6, 2, 4]),
             'ceiling, down': ([0, 1, 0], [-5, -4, 3]), 'ceiling, level': ([0, 1, 0], [-7, 0, 0]), 'ground, west': ([0, -1, 0], [-8, 0, 0])}
    LINED = {'ground, west over stone': [-8, 0, 0], 'ground, south over stone': [0, 0, 8], 'ground, north over stone': [0, 0, -8]}
    res = []
    def add(name, holder, target, player, floor, case, shift=(0, 0, 0)):
        paths, seen = [], set()
        for _, s in rows(case, 'shot'):
            q = [[round((p[i] - shift[i]) * 1000) for i in range(3)] for p in s['path']]
            if len(q) < 5 or s.get('alive') or str(q) in seen: continue
            seen.add(str(q)); paths.append(q)
        if paths: res.append({'scene': name, 'holder': holder, 'target': target, 'player': player, 'floor': floor, 'paths': paths[:10]})
    d = {}
    for f in runs('flights'): d.update(load(f))
    for k, (h, t) in CASES.items():
        for n in (0, 1):
            c = d.get(f'{k} {n}')
            if c and len(rows(c, 'shot')) > 5: add(k, h, t, False, False, c); break
    for f in runs('flights2'):
        dd = load(f)
        for k, t in LINED.items(): add(k, [0, -1, 0], t, False, False, dd[k + ' 0'] if k + ' 0' in dd else dd[k]); res[-1]['blocks'] = [[round(t[0] * n / 8), -1, round(t[2] * n / 8)] for n in range(9)]
    for k, c in load(runs('shots')[-1]).items():
        dx, dz = map(int, k.split()[1:])
        if k in ('shots 4 0', 'shots 8 0', 'shots 15 0'): add(f'at a player {dx} away', [0, -1, 0], [-dx, 0, -dz], True, True, c, (dx, 0, dz))
    # Past a pillar and under a roof, from the GameTest scenes (one place a tick).
    SCENES = {'north': ([8, 5, 13], [5, 5, 4], [[8, 5, 8]]), 'south': ([8, 5, 2], [5, 5, 11], [[8, 5, 7]]), 'up': ([8, 2, 13], [5, 9, 5], [[x, 6, z] for x in (7, 8) for z in range(10, 14)])}
    f = sorted(glob.glob(os.environ['BDS_RUNTIME']+'/captures/*/gametest/pillars-*.json'))[-1]
    for name, (one, cow, blocks) in SCENES.items():
        paths, seen = [], set()
        for k, a in load(f)['arenas'].items():
            if k.split('@')[0] != f'pillars {name}': continue
            for l, tr in a['tracks'].items():
                q = [r for r in tr.get('pos', []) if r[1]]
                if 'bullet' not in l or len(q) < 8: continue
                # A bullet that stood still or was not read every tick is left out.
                if any(b[0] - c[0] != 1 for c, b in zip(q, q[1:])): continue
                # The walls of the arena are no part of the scene.
                if any(not 1 <= r[1][i] < 15 for r in q for i in (0, 2)): continue
                way = [[round((r[1][i] - one[i]) * 1000) for i in range(3)] for r in q]
                step = math.dist(way[0], way[1])
                if step < 45: way = way[1:]
                if str(way) not in seen: seen.add(str(way)); paths.append(way)
        rel = lambda c: [c[i] - one[i] for i in range(3)]
        res.append({'scene': f'{name}, with stone about', 'holder': [0, -1, 0], 'target': rel(cow), 'player': False, 'floor': False, 'blocks': [rel(b) for b in blocks], 'paths': paths[:12]})
    return res

def lost():
    res = []
    d = load(runs('flights')[-1])
    for k in ('it dies 0', 'it goes 0'):
        s = rows(d[k], 'shot')[2][1]; res.append({'target': k.split()[1], 'at': 16, 'path': [p[:3] for p in s['path']]})
    return res

def solids():
    from solids import table
    T, _, turn, _ = table()
    return {'holds': sorted(b for b, f in T['under'].items() if f == 0), 'holds_not': sorted(b for b, f in T['under'].items() if f != 0),
            'shuts_in': sorted(b for b, f in T['over'].items() if f != 0 and T['under'].get(b, 0) != 0),
            'turns': {k: v[-1] for k, v in turn.items() if len(k) == 2 and 'D' not in k and 'U' not in k}}

def blows():
    v = {}
    for f in runs('blows'):
        o = parse(f)
        for case in load(f).values():
            for t, (w, u, l) in rows(case, 'cause'):
                p = 0
                for e in o[u]:
                    if e[1] == 64 and e[0] <= t - 2: p = e[2]
                v.setdefault(w, {}).setdefault(str(p), collections.Counter())[str(round(l, 2))] += 1
    return {'damage': 8, 'costs': {w: {p: dict(c) for p, c in sorted(q.items())} for w, q in sorted(v.items())}}

def crowd():
    v = {}
    for f in runs('crowd'):
        for case in load(f).values():
            for _, (k, n, hit, moved, more, _) in rows(case, 'crowd'):
                if hit == 'not hit': continue
                q = v.setdefault(k, {'others': n - 1, 'hits': 0, 'more': 0, 'moved': 0, 'colours': collections.Counter(), 'places': collections.Counter()})
                q['hits'] += 1; q['more'] += len(more); q['moved'] += any(abs(a) > .2 for a in moved)
                for m in more:
                    q['places']['there' if not any(m[:3]) else 'elsewhere'] += 1
                    if len(m) > 3: q['colours'][str(m[3])] += 1
    for f in sorted(glob.glob(os.environ['BDS_RUNTIME']+'/captures/*/gametest/shells-*.json'))[-1:]:
        for k, a in load(f)['arenas'].items():
            d = k.split(' over')[0].split()[-1]
            for n in a['notes']:
                if n[1] == 'round' and n[2]['lost'] > 0:
                    q = v.setdefault(f'above {d}', {'others': n[2]['others'], 'hits': 0, 'more': 0, 'moved': 0}); q['hits'] += 1; q['more'] += n[2]['more']; q['moved'] += n[2]['at'] != [7.5, 3, 7.5]
    return {k: {a: dict(b) if isinstance(b, collections.Counter) else b for a, b in q.items()} for k, q in sorted(v.items())}

def pushed_into_taken():
    import re
    f = sorted(glob.glob(os.environ['BDS_RUNTIME']+'/captures/*/gametest/shulkers-*.json'))[-1]; by = collections.defaultdict(list)
    for k, a in json.load(open(f))['arenas'].items():
        for n in a['notes']:
            if n[1] == 'went' and n[2]['sat']: by[re.search(r'taken (\w+) (\w+) (\w+)', k).groups()].append(n[2]['seen'][1] if len(n[2]['seen']) > 1 else [0, 0, 0])
    res = []
    for (way, seat, how), went in by.items():
        # Up no two runs were alike (into the block, or already away): no row.
        if way == 'up': continue
        # `to` is null where no two runs were alike: it left its cell for anywhere. [0, 0, 0] is one that stayed.
        most, n = collections.Counter(map(tuple, went)).most_common(1)[0]
        res.append({'seat': seat if seat in ('ground', 'ceiling') else f'{seat} wall', 'way': way, 'by': f'{how}, taken', 'to': list(most) if n > 1 else None})
    return res

def pistons():
    """Left out: 13 cases in which it was gone before the push, and five in which it was somewhere else by the tick that is read (see the notes)."""
    f = runs('pistons')[-1]; o = parse(f); res = []
    for k, case in load(f).items():
        seat, rest = k.split(', pushed '); way, how = rest.split(' by ', 1)
        at = rows(case, 'at')
        before = [p for t, p in at if t < 13][-1]
        after = [p for t, p in at if 13 <= t <= 17]
        if before != [0.5, 0, 0.5]: continue
        if sum(abs(a - b) > .2 for a, b in zip(after[-1] if after else before, before)) > (2 if 'taken' in how else 1) or max(abs(a - b) for a, b in zip(after[-1] if after else before, before)) > 1.2: continue
        if 'taken' in how: continue
        res.append({'seat': seat, 'way': way, 'by': how, 'to': [round(a - b) for a, b in zip(after[-1] if after else before, before)]})
    return res + pushed_into_taken()
if __name__ == '__main__':
    for part in (idle, shots, flights, lost, solids, blows, flee, crowd, pistons): out[part.__name__] = part()
    text = '{\n' + ',\n'.join(f' {json.dumps(k)}: ' + (json.dumps(v, separators=(',', ':')) if not isinstance(v, list) else '[\n  ' + ',\n  '.join(json.dumps(x, separators=(',', ':')) for x in v) + '\n ]') for k, v in out.items()) + '\n}\n'
    open('crates/unastar/src/entity/mob/testdata/bds-1.26.71-shulkers.json', 'w', encoding='utf8', newline='').write(text)
    print(len(text) // 1024, 'KB', [(x['scene'], len(x['paths'])) for x in out['flights']]); print(json.dumps(out['crowd'])[:1500]); print([x for x in out['pistons'] if 'taken' not in x['by']]); print(out['solids']['turns'], out['solids']['shuts_in'])
