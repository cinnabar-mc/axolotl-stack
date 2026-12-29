"""The tables of `crates/unastar/src/entity/mob/testdata/bds-1.26.71-*.json` from the results of the scenarios beside
this file: `python distill.py cubes RESULT.json > .../bds-1.26.71-cubes.json`."""

from __future__ import annotations

import json
import sys
from pathlib import Path


def series(track: list, ticks: int) -> list:
    """What a field was at every tick; before its first row, what it was then."""
    out, at, value = [], 0, next((v for _, v in track if v is not None), None)
    for tick in range(ticks):
        while at < len(track) and track[at][0] <= tick:
            value, at = track[at][1] or value, at + 1
        out.append(value)
    return out


def note(arena: dict, name: str):
    return next((value for _, what, value in arena['notes'] if what == name), None)


def tick(arena: dict, name: str) -> int:
    return next(at for at, what, _ in arena['notes'] if what == name)


def cubes(result: dict) -> dict:
    """Per scene and block the way of the cube, tick by tick from the first one it moved in."""
    # Scene: (the axes that matter, ticks, ticks between the note and the first motion).
    scenes = {'drop': ('y', 90, 1), 'roll': ('x', 60, 0), 'roll ice': ('x', 60, 0), 'fly': ('xy', 60, 2),
              'wall': ('x', 40, 0), 'kick walk': ('xy', 40, 0), 'kick sprint': ('xy', 40, 0), 'hit': ('xy', 6, 0)}
    out: dict = {}
    for name, arena in result['arenas'].items():
        scene, kind = name.removeprefix('cubes ').rsplit(' ', 1)
        if scene not in scenes or kind == 'empty':
            continue
        axes, ticks, skip = scenes[scene]
        start = tick(arena, 'go') + skip
        where = series(arena['tracks']['cube']['pos'], arena['ticks'])
        rows = {axis: [at['xyz'.index(axis)] for at in where[start:start + ticks]] for axis in axes}
        if 'kick' in scene:
            rows['player'] = [at[0] for at in series(arena['tracks']['player']['pos'], arena['ticks'])[start:start + ticks]]
        out.setdefault(scene, {})[kind] = rows
    return out


def pets(blocks: dict, fights: dict, rest: dict) -> dict:
    """In, on and under which blocks a teleport lands (`pets_blocks`), and whom a wolf fights for its owner
    (`pets_fight`): the ticks from the hit to the target, or null. `one_tick` names those of the nulls that were its
    target for a single tick."""
    lands: dict = {}
    for name, arena in blocks['arenas'].items():
        where, _, block = name.removeprefix('pets_blocks ').partition(' ')
        if where in ('below', 'in', 'over') and not arena['errors'] and block not in ('sapling', 'light_block'):
            lands.setdefault(where, {})[block] = bool(note(arena, 'came'))
    # These were asked again, to see that they were still there when the pet came.
    for name, arena in rest['arenas'].items():
        block = name.removeprefix('pets_rest still in ')
        if block != name and block not in ('bubble_column', 'open_gate'):
            came, _, there = note(arena, 'came')
            lands['in'][there.removeprefix('minecraft:')] = came
    joins: dict = {}
    one_tick: dict = {}
    for name, arena in fights['arenas'].items():
        name = name.removeprefix('pets_fight ')
        way = next((way for way in ('owner hits ', 'owner is hit by ') if way in name), None)
        if way is None or name.startswith(('stands', 'pvp')):
            continue
        hit = tick(arena, 'hit')
        targets = arena['tracks']['pet'].get('target', [])
        taken = next((at - hit for at, who in targets if who == 'foe' and at > hit), None)
        # One it lets go again at once it does not fight.
        dropped = next((at - hit for at, who in targets if who is None and at > hit), None)
        briefly = dropped == (taken or 0) + 1
        if briefly:
            one_tick.setdefault(way.strip(), []).append(name.split(way)[1])
        joins.setdefault(way.strip(), {})[name.split(way)[1]] = None if briefly else taken
    return {'lands': lands, 'joins': joins, 'one_tick': one_tick}


def main() -> int:
    what, *paths = sys.argv[1:]
    results = [json.loads(Path(path).read_text(encoding='utf-8')) for path in paths]
    table = globals()[what](*results)
    head = {'source': f'BDS {results[0]["bds"]}, tools/bds-gametest, docs/research/animals-bds-1.26.71'}
    print(json.dumps({**head, **table}, separators=(',', ':')).replace('},"', '},\n"'))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
