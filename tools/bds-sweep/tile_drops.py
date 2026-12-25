"""What `doTileDrops` off keeps from dropping, for the `scenarios` job: each
case with the rule on (the control) and off, three times.

- `tile_drops` (circuit layout): a torch whose support goes, a torch washed
  away, sand that comes down on a torch, stone, diamond ore (whose
  experience is never 0) and a filled chest broken by
  `/setblock ... destroy`; by the scripted survival player: diamond ore, a filled chest, snow
  with a shovel; and whether a hurt silverfish wakes infested blocks around it.
- `tile_drops_blast` (TNT layout): dirt, diamond ore, a torch and a filled chest
  round a TNT.

The items and experience orbs of a cell are read every tick (`actor_traces`).
"""

from __future__ import annotations

from circuits import RB, at, key, put, timeline, wait

STONE = 'minecraft:stone'
TORCH = ('minecraft:torch', {'torch_facing_direction': 'top'})
CHEST = ('minecraft:chest', {'minecraft:cardinal_direction': 'north'})
BOX = {'box': [[-1, -1, -2], [20, 4, 3]]}
REPEATS = 3


def rule(on: bool) -> list:
    return ['cmd', f'gamerule dotiledrops {str(on).lower()}', at(0)]


def filled(offset) -> list:
    return ['cmd', 'replaceitem block {x} {y} {z} slot.container 0 diamond 5', offset]


def row(fam: str, name: str, on: bool, n: int, before: list, ticks: int, events: list, watch: list, box: dict,
        difficulty: str = 'peaceful') -> dict:
    line = timeline(ticks, events, watch)
    line.append(box)
    return {'key': key(fam, [name, 'on' if on else 'off', n]), 'family': fam,
            'steps': [*before, ['cmd', f'difficulty {difficulty}', at(0)], rule(on), wait(10), line, rule(True),
                      ['cmd', 'difficulty peaceful', at(0)], ['cmd', 'gamemode creative {player}', at(0)]]}


def tile_drops() -> list[dict]:
    fam = 'tile_drops'
    items = []
    x = 2

    def built(*blocks) -> list:
        return ['build', [[offset, block, states, True] for offset, (block, states) in blocks]]

    # Every row starts with one `build` and two `cmd`s: waves of like cells.
    idle = ['cmd', 'time set 6000', at(0)]
    stone = (STONE, {})
    for on in (True, False):
        for n in range(REPEATS):
            for name, scene, event in (
                    ('support_gone', built((at(x), stone), (at(x, 1), TORCH)), put(at(x), 'minecraft:air')),
                    # Walled in, so that the water goes nowhere else.
                    ('washed', built(*[(at(a, 0, z), stone) for a in (1, 2, 3) for z in (-1, 1)], (at(0), stone),
                                     (at(4), stone), (at(2), TORCH)),
                     ['build', [[at(1), 'minecraft:water', {'liquid_depth': 0}, False],
                                [at(1, 1), STONE, {}, True]]]),
                    ('sand_on_torch', built((at(x), TORCH)), put(at(x, 3), 'minecraft:sand')),
                    ('ore_destroy', built((at(x), ('minecraft:diamond_ore', {}))),
                     ['setblock', at(x), 'minecraft:air', {}, 'destroy']),
                    ('control_break', built((at(x), stone)), ['setblock', at(x), 'minecraft:air', {}, 'destroy'])):
                items.append(row(fam, name, on, n, [scene, idle, idle], 60, [[4, event]], [at(x), at(x, 1)], BOX))
            items.append(row(fam, 'chest_destroy', on, n, [built((at(x), CHEST)), filled(at(x)), idle], 60,
                             [[4, ['setblock', at(x), 'minecraft:air', {}, 'destroy']]], [at(x)], BOX))
            for name, block, tool in (('ore', ('minecraft:diamond_ore', {}), 'diamond_pickaxe'),
                                      ('chest', CHEST, 'diamond_axe'),
                                      ('snow', ('minecraft:snow_layer', {'covered_bit': False, 'height': 3}),
                                       'diamond_shovel')):
                before = [built((at(x), block)), filled(at(x)) if name == 'chest' else idle,
                          ['cmd', 'gamemode survival {player}', at(x)],
                          ['cmd', f'replaceitem entity {{player}} slot.weapon.mainhand 0 {tool}', at(x)],
                          ['cmd', 'tp {player} {cx} {y} {cz} 180 35', at(x, 0, 2)]]
                items.append(row(fam, f'mined_{name}', on, n, before, 50,
                                 [[4, ['mine', at(x), 3]], [40, ['stop']]], [at(x)], BOX))
            around = [at(x + dx, 0, dz) for dx, dz in ((1, 0), (-1, 0), (0, 1), (0, -1), (2, 0), (-2, 0))]
            sel = '@e[type=silverfish,x={cx},y={y},z={cz},r=2]'
            # Hurt by a player it can fight: hurt by a creative one it woke nothing.
            items.append({**row(fam, 'silverfish_wakes', on, n, [
                built(*[(offset, ('minecraft:infested_stone', {})) for offset in around]),
                ['cmd', 'gamemode survival {player}', at(x)], ['cmd', 'tp {player} {cx} {y} {cz} 90 0', at(x + 6)]], 120, [
                [2, ['cmd', 'summon minecraft:silverfish {cx} {y} {cz}', at(x)]],
                [3, ['cmd', f'effect {sel} slowness 60 255 true', at(x)]],
                [10, ['cmd', f'damage {sel} 1 entity_attack entity {{player}}', at(x)]]], around, BOX, 'normal'), 'solo': True})
    return items


def tile_drops_blast() -> list[dict]:
    fam = 'tile_drops_blast'
    items = []
    box = {'box': [[-6, -3, -6], [6, 6, 6]]}
    for on in (True, False):
        for n in range(REPEATS):
            build = [[at(0), 'minecraft:tnt', {'explode_bit': False}, True], [at(2), 'minecraft:diamond_ore', {}, True],
                     [at(-2), *CHEST, True], [at(0, 0, 2), STONE, {}, True], [at(0, 1, 2), *TORCH, True],
                     [at(0, 0, 3), 'minecraft:dirt', {}, True]]
            items.append(row(fam, 'tnt', on, n, [['build', build], filled(at(-2))], 100,
                             [[2, put(at(0, 0, -1), RB)]], [o for o, *_ in build], box))
    return items


FAMILIES = {'tile_drops': tile_drops, 'tile_drops_blast': tile_drops_blast}
