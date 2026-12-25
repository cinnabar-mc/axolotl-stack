"""What a mob hits through (`sweep.py melee-sight`) and which half of a door
a body meets (`sweep.py door-halves`), for the per-tick `effects` job.

**melee-sight.** A frozen mob (Slowness 255: it still attacks) and the
survival player stand still less than 0.8 blocks apart, so the mob hits once
a second. The blocks under test are put between them on the ticks of `PLACED`
for `HELD` ticks and taken away again: every trial holds its own control, and a
mob that hits again right after the block goes had not lost its target. Every
mob but the zombie is provoked first and before each spell. The
mob is put back every 5 ticks, the player every 10 (a hit knocks it out of
reach), behind barriers so that it cannot fly further.

Two geometries, `w` being the mob's width:

- `thin`: the pair faces each other along x over a panel, pane or fence in the
  cell between (rows of five along z, so panes and fences connect);
- `corner`: the mob stands at the west face of the cell (1, 0), the player at
  its south face, 0.02 off each: the line between their eyes cuts the corner
  of that cell, and both boxes stand 0.2 to 0.4 apart.

`crawl` and `swim`: the player lies in a tunnel one block high whose ceiling starts at
x=1, the mob stands before it: the line from its eye to the player's eye at
its standing height ends in the ceiling, the line to the eye of the crawling
player stays under it.

**door-halves.** A wall with one doorway whose halves are stored with chosen
`open_bit`s; a zombie chases the player through it, or the player walks at it.
"""

from __future__ import annotations

GROUND = -60
WIDTHS = {'zombie': 0.6, 'husk': 0.6, 'spider': 1.4, 'cave_spider': 0.7, 'silverfish': 0.4, 'endermite': 0.4,
          'wither_skeleton': 0.72}
MOBS = ('zombie', 'spider', 'silverfish', 'wither_skeleton')
PLACED = (45, 110, 175)
HELD = 41
TICKS = 240
OPEN_TRAPDOOR = 'trapdoor ["direction"=0,"open_bit"=true,"upside_down_bit"=false]'


def door(half: str, is_open: bool, facing: str = 'south') -> str:
    return (f'wooden_door ["minecraft:cardinal_direction"="{facing}","open_bit"={str(is_open).lower()},'
            f'"upper_block_bit"={str(half == "upper").lower()},"door_hinge_bit"=false]')


# name: [(lowest y, highest y, block)] over the floor, in rows along z.
ROWS = {'pane': [(0, 1, 'glass_pane')], 'bars': [(0, 1, 'iron_bars')], 'fence_2': [(0, 1, 'oak_fence')],
        'fence_1': [(0, 0, 'oak_fence')], 'pane_head': [(1, 1, 'glass_pane')], 'pane_feet': [(0, 0, 'glass_pane')]}
# Blocks at the feet, where the line between the eyes passes over them: the
# mob in the block's own cell (`feet`) or in the cell before it (`far`).
FEET = {'pane': 'glass_pane', 'bars': 'iron_bars', 'fence': 'oak_fence', 'wall': 'cobblestone_wall',
        'gate': 'fence_gate ["minecraft:cardinal_direction"="east"]'}
PANELS = {'door_closed': [(0, 0, door('lower', False)), (1, 1, door('upper', False))],
          'door_open': [(0, 0, door('lower', True)), (1, 1, door('upper', False))],
          'trapdoor_2': [(0, 1, OPEN_TRAPDOOR)], 'trapdoor_head': [(1, 1, OPEN_TRAPDOOR)],
          'trapdoor_feet': [(0, 0, OPEN_TRAPDOOR)]}
CORNERS = {'glass': [(0, 1, 'glass')], 'stone': [(0, 1, 'stone')], 'leaves': [(0, 1, 'oak_leaves')],
           'stone_feet': [(0, 0, 'stone')], 'stone_head': [(1, 1, 'stone')],
           'slab_feet': [(0, 0, 'oak_slab ["minecraft:vertical_half"="bottom"]')],
           'slab_head': [(1, 1, 'oak_slab ["minecraft:vertical_half"="bottom"]')],
           'top_slab_head': [(1, 1, 'oak_slab ["minecraft:vertical_half"="top"]')]}


def order(player: str, text: str) -> str:
    return f'tellraw {player} {{"rawtext":[{{"text":"bds-sweep:{text}"}}]}}'


def protect(player: str) -> list[str]:
    return [f'gamemode survival {player}', f'effect {player} health_boost 100000 9 true',
            f'effect {player} regeneration 100000 4 true']


def item(player: str, mob: str, key: str, spot, stand, put: list[str], take: list[str], pen: list[str],
         actions: list = ()) -> dict:
    """`spot`: the mob's x and z; `stand`: the player's."""
    back = f'tp @e[type={mob}] {spot[0]:.4f} {GROUND} {spot[1]:.4f} facing {stand[0]:.4f} {GROUND + 1} {stand[1]:.4f}'
    by_tick: dict[int, list[str]] = {0: [f'effect {player} instant_health 1 9 true']}
    for t in range(2, TICKS, 5):
        by_tick.setdefault(t, []).append(back)
    # A hit throws the player up to 0.8 blocks back, out of the mob's reach.
    home = f'tp {player} {stand[0]:.4f} {GROUND} {stand[1]:.4f} 90 0'
    for t in range(4, TICKS, 10):
        by_tick.setdefault(t, []).append(home)
    # Spiders and silverfish may take seconds to turn on the player by
    # themselves: a hit in its name provokes the mob before every spell.
    if mob != 'zombie':
        for t in (3, *(placed - 22 for placed in PLACED)):
            by_tick.setdefault(t, []).append(f'damage @e[type={mob}] 1 entity_attack entity {player}')
    for t in PLACED:
        by_tick.setdefault(t, []).extend(put)
        by_tick.setdefault(t + HELD, []).extend(take)
    for t, commands in actions:
        by_tick.setdefault(t, []).extend(commands)
    return {'key': f'{mob}|{key}', 'placed': PLACED, 'held': HELD, 'mob': f'minecraft:{mob}', 'at': [spot[0], GROUND, spot[1], -90],
            'player': [stand[0], GROUND, stand[1], 90], 'frozen': True, 'ticks': TICKS,
            'setup': ['time set 18000', *pen, *protect(player)],
            'cleanup': [f'effect {player} clear', f'gamemode creative {player}', f'kill @e[type={mob}]',
                        f'fill -4 {GROUND} -4 6 {GROUND + 3} 6 air', 'kill @e[type=item]'],
            'actions': [{'t': t, 'commands': c} for t, c in sorted(by_tick.items())]}


def fills(rows: list, low, high) -> tuple[list[str], list[str]]:
    """The commands that put and take `rows` between the x, z of `low` and `high`."""
    put, take = [], []
    for y0, y1, block in rows:
        box = f'{low[0]} {GROUND + y0} {low[1]} {high[0]} {GROUND + y1} {high[1]}'
        put.append(f'fill {box} {block}')
        take.append(f'fill {box} air')
    return put, take


def cage(x: int, z: int, *open_sides) -> list[str]:
    """Barriers two high round the player's cell but on `open_sides`."""
    sides = {'west': (x - 1, z), 'east': (x + 1, z), 'north': (x, z - 1), 'south': (x, z + 1)}
    return [f'fill {a} {GROUND} {b} {a} {GROUND + 2} {b} barrier' for name, (a, b) in sides.items()
            if name not in open_sides]


def melee_sight(player: str, choice: str) -> list[dict]:
    """`choice`: comma-separated mobs, optionally `mob:case`."""
    wanted = [part.split(':') for part in (','.join(MOBS) if choice in ('slice', 'all') else choice).split(',')]
    items = []
    for mob, *cases in wanted:
        half = WIDTHS[mob] / 2 + 0.02
        for name, rows in {'none': [], **ROWS}.items():
            # Panes stand 0.4375 to 0.5625 in their cell, fences 0.375 to 0.625.
            edge = 0.375 if 'fence' in name else 0.4375
            put, take = fills(rows, (1, -2), (1, 2))
            items.append((mob, f'thin-{name}', (1 + edge - half, 0.5), (2 - edge + 0.32, 0.5), put, take,
                          cage(2, 0, 'west')))
        for name, block in FEET.items():
            for row, (low, high) in {'row': (-2, 2), 'one': (0, 0)}.items():
                put, take = fills([(0, 0, block)], (1, low), (1, high))
                items.append((mob, f'feet-{name}_{row}', (1 + 0.375 - half, 0.5), (1.945, 0.5), put, take,
                              cage(2, 0, 'west')))
            put, take = fills([(0, 0, block)], (1, -2), (1, 2))
            items.append((mob, f'far-{name}_row', (1 - half, 0.5), (1.945, 0.5), put, take, cage(2, 0, 'west')))
        for name, rows in PANELS.items():
            put, take = fills(rows, (1, 0), (1, 0))
            items.append((mob, f'thin-{name}', (1 - half, 0.5), (1.51, 0.5), put, take, cage(1, 0, 'west')))
        for name, rows in CORNERS.items():
            put, take = fills(rows, (1, 0), (1, 0))
            items.append((mob, f'corner-{name}', (1 - half, 0.5), (1.6, 1.32), put, take,
                          cage(1, 1, 'north', 'west')))
        for pose, (start, wet) in {'crawl': ('startcrawling', False), 'swim': ('startswimming', True)}.items():
            # The player lies in the tunnel for the whole trial; what comes
            # and goes is the ceiling over it (the control: no ceiling).
            tunnel = [f'fill 1 {GROUND} -1 3 {GROUND} -1 stone', f'fill 1 {GROUND} 1 3 {GROUND} 1 stone',
                      f'setblock 2 {GROUND} 0 barrier']
            if wet:
                tunnel.append(f'setblock 1 {GROUND} 0 water')
            put, take = fills([(1, 1, 'stone')], (1, -1), (3, 1))
            poses = [(t, [order(player, f'press {start}')]) for t in range(5, TICKS, 20)]
            items.append((mob, pose, (1 - half - 0.28, 0.5), (1.35, 0.5), put, take, tunnel, poses))
            # From nearer the ceiling cuts the line to a low eye too: where it
            # starts to gives the eye's height.
            for spot in (0.1, 0.2, 0.3, 0.45, 0.5, 0.55, 0.6, 0.65):
                items.append((mob, f'{pose}_from-{spot}', (spot, 0.5), (1.35, 0.5), put, take, tunnel, poses))
    out = [item(player, *row) for row in items]
    # The foot-height variants run by name only (`zombie:feet`, `zombie:far`).
    chosen = {mob: cases or ['thin', 'corner', 'crawl', 'swim'] for mob, *cases in wanted}
    return [row for row in out
            if (lambda mob, key: key in chosen[mob] or key.split('-')[0] in chosen[mob])(
                *row['key'].split('|'))]


# name: the `open_bit` `/setblock` gives the door, and whether it is clicked:
# the command stores both halves alike, a click switches the lower half only.
HALVES = {'closed': (False, False), 'lower_open': (False, True), 'upper_open': (True, True), 'both_open': (True, False)}


def door_halves(player: str) -> list[dict]:
    """A stone wall at x=3 with a doorway at z=0. `zombie`: it starts at
    x=6.5, the player stands at x=0.5 (behind barriers, so it stays) for 200
    ticks. `walk`: the player holds forward from x=5.5 to the west for 60
    ticks. The player clicks the door on tick 2; `testforblock` then checks
    both stored halves."""
    items = []
    wall = [f'fill 3 {GROUND} -12 3 {GROUND + 3} 12 stone', f'fill 3 {GROUND} 0 3 {GROUND + 1} 0 air']
    clear = [f'fill -2 {GROUND} -12 8 {GROUND + 3} 12 air', f'effect {player} clear', f'gamemode creative {player}',
             'kill @e[type=zombie]', 'kill @e[type=item]']
    for n in range(3):
        for name, (placed, clicked) in HALVES.items():
            stored = [f'testforblock 3 {GROUND} 0 {door("lower", placed != clicked)}',
                      f'testforblock 3 {GROUND + 1} 0 {door("upper", placed)}']
            place = f'setblock 3 {GROUND} 0 {door("lower", placed)}'

            def click(face: int) -> list[dict]:
                return [{'t': 2, 'commands': [order(player, f'use-on 3 {GROUND} 0 {face}')]}] if clicked else []

            items.append({'key': f'zombie|{name}-{n}', 'mob': 'minecraft:zombie', 'at': [6.5, GROUND, 0.5, 90],
                          'player': [0.5, GROUND, 0.5, -90], 'frozen': False, 'ticks': 200,
                          'setup': [*wall, place, *cage(0, 0, 'east'), *protect(player)], 'cleanup': clear,
                          'actions': [*click(4), {'t': 12, 'commands': stored}, {'t': 199, 'commands': stored}]})
            items.append({'key': f'walk|{name}-{n}', 'mob': None, 'at': None, 'player': [5.5, GROUND, 0.5, 90],
                          'ticks': 70, 'setup': [*wall, place, f'gamemode survival {player}'],
                          'cleanup': [order(player, 'move 0 0'), *clear],
                          'actions': [*click(5), {'t': 12, 'commands': [*stored, order(player, 'move 1 0')]},
                                      {'t': 65, 'commands': [order(player, 'move 0 0'), *stored]}]})
    return items
