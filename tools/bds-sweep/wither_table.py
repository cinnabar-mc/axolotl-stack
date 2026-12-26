"""The wither's recordings (`technical.py run wither_fight`, `wither_half`) as the table unastar's tests read.

    python tools/bds-sweep/wither_table.py RUN.json [RUN.json ...]

Writes `crates/unastar/src/entity/mob/testdata/bds-1.26.71-wither.json`. Ticks count from the wither's summon, places
from its target's feet. What it holds is told in `docs/research/wither-bds-1.26.71.md`.
"""

from __future__ import annotations

import json
import math
import re
import sys
from collections import Counter
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / 'crates/unastar/src/entity/mob/testdata/bds-1.26.71-wither.json'
THRUST, DRAG, RING = 0.1764, 0.91, 10.0


class Fight:
    """One wither of a `wither_fight` run, tick by tick."""

    def __init__(self, name: str, rows: list):
        self.difficulty = name.split()[0]
        self.start = next(v for _, what, v in rows if what == 'start')
        self.health, self.skulls, self.blows, self.bursts = {}, [], [], []
        places = {}
        self.target = {}
        for tick, what, value in rows:
            if what == 'wither' and value != 'gone':
                places[tick] = value
            elif what == 'player':
                self.target[tick] = value
            elif what == 'health':
                self.health[tick] = value
            elif what == 'skull':
                self.skulls.append((value[2] - self.start, value[1], value[4]))
            elif what == 'blow':
                self.blows.append(tick)
            elif what == 'burst':
                self.bursts.append(value - self.start)
        self.path, last = [], places[0]
        for tick in range(max(places) + 1):
            last = places.get(tick, last)
            self.path.append([round(last[0] - 0.5, 3), last[1], round(last[2] - 0.5, 3)])

    def volleys(self) -> list[list[int]]:
        """`[first skull, gap, blue skull]` of the whole volleys; `strays` are the blue skulls of none."""
        black = [tick for tick, blue, _ in self.skulls if not blue]
        blue = [(tick, speed) for tick, blue, speed in self.skulls if blue]
        found = []
        for i in range(0, len(black) - 2, 3):
            one, two, three = black[i:i + 3]
            ends = next((b for b in blue if b[0] == 2 * three - two), None)
            if ends and two - one == three - two:
                blue.remove(ends)
                found.append([one, two - one, ends[0]])
            elif ends:
                blue.remove(ends)
        self.strays = blue
        return found

    def still(self, tick: int) -> bool:
        """Whether its target stood where it belongs, not thrown by an explosion."""
        x, _, z = next(self.target[t] for t in range(tick, -1, -1) if t in self.target)
        return math.hypot(x - 0.5, z - 0.5) < 0.05

    def bobs(self, first: int, last: int) -> bool:
        """Whether nothing but its own flight moved it up or down."""
        for t in range(first, last + 1):
            before, now = self.moved(t - 1, 1), self.moved(t, 1)
            sinks = 0.588 * before - 0.047
            if min(abs(now - sinks), abs(now - 0.3 - 0.4 * max(sinks, 0))) > 0.006:
                return False
        return True

    def half(self) -> int | None:
        return self.bursts[1] if len(self.bursts) > 1 else None

    def moved(self, tick: int, axis: int) -> float:
        return self.path[tick][axis] - self.path[tick - 1][axis]

    def push(self, tick: int) -> tuple[float, float]:
        return tuple(self.moved(tick, axis) - DRAG * self.moved(tick - 1, axis) for axis in (0, 2))


def flight(fight: Fight, after: int, until: int) -> dict | None:
    """The flight after the volley that ended at `after`, if nothing else pushed the wither."""
    first = after + 40
    pushes = [fight.push(t) for t in range(first, until + 1)]
    count = next((n for n, p in enumerate(pushes) if n > 9 and math.hypot(*p) < 0.02), None)
    if count is None or not fight.still(first) or not fight.bobs(first + count + 3, first + count + 11) or any(abs(math.hypot(*p) - THRUST * min(n + 1, 10) / 10) > 0.004 for n, p in enumerate(pushes[:count])):
        return None
    way = pushes[9] if count > 9 else pushes[8]
    length = math.hypot(*way)
    start = fight.path[first - 1]
    if fight.path[first][1] % 1 != 0.5:
        return None
    # It flew to the corner of a block on the ring: the only one by its way and by where it stopped.
    end = fight.path[first + count - 1]
    corners = []
    for x in range(-12, 13):
        for z in range(-12, 13):
            dx, dz = x - 0.5 - start[0], z - 0.5 - start[2]
            off = abs(dx * way[1] - dz * way[0]) / length
            if off < 0.15 and math.hypot(x - 0.5 - end[0], z - 0.5 - end[2]) < 0.35 and 8.9 < math.hypot(x - 0.5, z - 0.5) < 11.1:
                corners.append([x - 0.5, z - 0.5])
    if len(corners) != 1:
        return None
    return {'place': corners[0], 'before': fight.path[first - 2], 'path': fight.path[first - 1:first + count + 12], 'pushed': count}


def main() -> None:
    fights: list[Fight] = []
    for file in map(Path, sys.argv[1:]):
        for name, case in json.loads(file.read_text(encoding='utf-8')).items():
            if name != 'last tick':
                fights.append(Fight(name, case['rows']))
    table: dict = {'version': '1.26.71', 'method': 'technical.py run wither_fight; wither_table.py', 'growth': {}, 'volleys': [],
                   'flights': [], 'places': [], 'pauses': {}, 'dashes': [], 'dash_pauses': {}, 'stays': {}, 'crash': [], 'strays': {'flying': [], 'dashing': []},
                   'stray_pitch': []}
    pauses, dash_pauses, stays = {}, {}, {}
    for fight in fights:
        grown = [fight.health[t] for t in sorted(fight.health) if t <= 200]
        table['growth'].setdefault(fight.difficulty, grown)
        assert table['growth'][fight.difficulty] == grown, fight.difficulty
        volleys, half = fight.volleys(), fight.half()
        after = [round(fight.health[t], 2) for t in fight.blows if t in fight.health]
        table['volleys'].append({'difficulty': fight.difficulty, 'most': grown[-1], 'hurts': [[t, h] for t, h in zip(fight.blows, after)],
                                 'half': half, 'volleys': volleys, 'strays': [t for t, _ in fight.strays]})
        table['stray_pitch'] += [round(math.degrees(math.asin(v[1] / math.hypot(*v)))) for _, v in fight.strays]
        if fight.difficulty != 'easy' and (not fight.blows or fight.blows[-1] < 600):
            late = [t for t, _ in fight.strays if t > (fight.blows[-1] + 620 if fight.blows else 200)]
            if volleys[-1][1] == 20:
                table['strays']['dashing' if half else 'flying'] += [b - a for a, b in zip(late, late[1:])]
        for (_, _, blue), (first, gap, _) in zip(volleys, volleys[1:]):
            if half is None or first < half:
                if (found := flight(fight, blue, first)) is not None:
                    pauses.setdefault(gap, Counter())[first - blue] += 1
                    table['places'].append(found['place'])
                    if len(table['flights']) < 24 and found['pushed'] <= 60:
                        table['flights'].append(found)
            elif blue > half + 80:
                fast = [t for t in range(blue + 1, first) if math.hypot(fight.moved(t, 0), fight.moved(t, 2)) > 1.7]
                if fast:
                    dash_pauses.setdefault(gap, Counter())[f'{fast[0] - blue} {len(fast)} {first - blue}'] += 1
                    if len(table['dashes']) < 12 and len(fast) == 9 and fight.still(fast[0] - 21) and fight.bobs(fast[0], fast[-1]):
                        table['dashes'].append({'aimed': fight.path[fast[0] - 21], 'path': fight.path[fast[0] - 2:fast[-1] + 2]})
                else:
                    stays.setdefault(gap, Counter())[first - blue] += 1
        if half and len(table['crash']) < 4:
            hit = next(t for t in fight.blows if fight.health.get(t, grown[-1]) <= grown[-1] / 2)
            fall = next(t for t in range(hit, half) if fight.moved(t, 1) < -0.8)
            table['crash'].append({'burst': half - fall, 'waits': fall - hit, 'path': fight.path[fall - 2:half + 1]})
    for name, counted in (('pauses', pauses), ('dash_pauses', dash_pauses), ('stays', stays)):
        table[name] = {str(gap): dict(sorted(found.items())) for gap, found in sorted(counted.items())}
    text = json.dumps(table)
    # One line for each entry of a list of lists or objects.
    text = re.sub(r'(\}|\]), (\{"(?:difficulty|place|aimed|burst)")', r'\1,\n\2', text)
    text = re.sub(r', "(growth|volleys|flights|places|pauses|dashes|dash_pauses|stays|crash|strays|stray_pitch)": (?=[\[{])', r',\n"\1": ', text)
    OUT.write_text(text + '\n', encoding='utf-8', newline='\n')
    print(OUT, len(text), 'bytes;', len(fights), 'withers,', len(table['places']), 'flights', table['pauses'], table['dash_pauses'], table['stays'],
          sum(map(len, table['strays'].values())), 'gaps between stray skulls')


if __name__ == '__main__':
    main()
