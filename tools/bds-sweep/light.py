"""Block light, read from what depends on it: BDS sends no light levels, so a
crop, a grass block or a monster is the sensor.

For the `scenarios` job on the 6-block grid (up to 64 cells a wave):

- `light_crops`: a tunnel one block high and wide, sealed in stone: a light
  block of level k, up to three cells of a medium, wheat on moist farmland.
  The lowest k at which the wheat grows tells what the medium takes. With
  nothing between them, the light at the wheat is k - 1.
- `light_grass`: a sealed tunnel two cells long over one grass block and one
  dirt block, the light block over either.
- `light_ice`: ice between the light block and a covered grass block.
- `light_open`: wheat and grass under the open sky, by day and at midnight,
  with and without a light block.

For the `spawn_watch` job (`sweep.py light-spawn`): every monster that spawns
around the still player on a floor whose every cell has the same block light
(a layer of light blocks three over the floor), under a roof and in the open.
"""

from __future__ import annotations

from circuits import at, key

SPEED = 128
TICKS = 1200
REPLICAS = 4
STONE = 'minecraft:stone'
GLASS = ('minecraft:glass', {})
WATER = ('minecraft:water', {'liquid_depth': 0})
LEAVES = ('minecraft:oak_leaves', {'persistent_bit': True, 'update_bit': False})
HOPPER = ('minecraft:hopper', {'facing_direction': 0, 'toggle_bit': False})
AIR = ('minecraft:air', {})
# name: (the cells between the light and the wheat, the lowest level that
# leaves 9 at the wheat if each cell takes its dampening, at least 1).
MEDIA = {'nothing': ([], 10), 'air': ([AIR], 11), 'glass': ([GLASS], 11), 'leaves': ([LEAVES], 11),
         'slime': ([('minecraft:slime', {})], 11), 'honey': ([('minecraft:honey_block', {})], 11),
         'powder_snow': ([('minecraft:powder_snow', {})], 11), 'ice': ([('minecraft:ice', {})], 13),
         'hopper': ([HOPPER], 13), 'water': ([GLASS, WATER, GLASS], 13), 'glass_3': ([GLASS, GLASS, GLASS], 13),
         'leaves_in_water': ([GLASS, ('logged', LEAVES), GLASS], 13), 'leaves_2': ([LEAVES, LEAVES], 12)}


def light(level: int) -> tuple[str, dict]:
    return f'minecraft:light_block_{level}', {}


def box(length: int) -> list:
    """Stone round a tunnel over x = 0..`length` - 1, floor included."""
    return ['fill', at(-1, -1, -1), at(length, 1, 1), 'stone']


def run(fam: str, name: list, build: list, watch: list, time: int = 18000) -> dict:
    steps = [*build, ['cmd', f'time set {time}', at(0)], ['cmd', f'gamerule randomtickspeed {SPEED}', at(0)]]
    for read in range(4):
        steps += [['wait', TICKS // 4], ['read', f'r{read + 1}', watch]]
    steps += [['cmd', 'gamerule randomtickspeed 0', at(0)]]
    return {'key': key(fam, name), 'family': fam, 'steps': steps}


def light_crops() -> list[dict]:
    fam = 'light_crops'
    items = []
    for name, (between, lowest) in MEDIA.items():
        wheat = len(between) + 1
        for level in range(lowest - 2, min(15, lowest + 2) + 1):
            cells = [[at(0), *light(level), False]]
            logged = []
            for x, block in enumerate(between, 1):
                if block[0] == 'logged':
                    cells.append([at(x), *WATER, False])
                    logged = [['setblock', at(x), block[1][0], block[1][1], 'replace']]
                else:
                    cells.append([at(x), *block, False])
            cells += [[at(wheat, -1), 'minecraft:farmland', {'moisturized_amount': 7}, False],
                      [at(wheat), 'minecraft:wheat', {'growth': 0}, False]]
            for n in range(REPLICAS):
                # A `set` step keeps every item's steps in one wave signature.
                items.append(run(fam, [name, level, n], [box(wheat + 1), ['build', cells],
                                                         logged[0] if logged else ['setblock', at(0), light(level)[0],
                                                                                   {}, 'replace']],
                                 [at(wheat), at(1) if between else at(0), at(wheat, -1)]))
    # The light over the wheat instead of beside it, and an emitter that lets
    # no light in.
    for level in range(8, 13):
        for n in range(REPLICAS):
            cells = [[at(0, 1), *light(level), False], [at(0, -1), 'minecraft:farmland', {'moisturized_amount': 7}, False],
                     [at(0), 'minecraft:wheat', {'growth': 0}, False]]
            items.append(run(fam, ['above', level, n], [['fill', at(-1, -1, -1), at(1, 2, 1), 'stone'], ['build', cells],
                                                        ['setblock', at(0, 1), light(level)[0], {}, 'replace']],
                             [at(0), at(0, 1), at(0, -1)]))
    return items


def light_grass() -> list[dict]:
    fam = 'light_grass'
    items = []
    grass, dirt = at(0, -1), at(1, -1)
    for over, spot, levels in (('grass', at(0), (0, 3, 4, 5, 8, 9, 10, 11)), ('dirt', at(1), (3, 4, 5, 8, 9, 10, 11))):
        for level in levels:
            for n in range(REPLICAS):
                cells = [[at(0), *AIR, False], [at(1), *AIR, False], [spot, *light(level), False],
                         [grass, 'minecraft:grass_block', {}, False], [dirt, 'minecraft:dirt', {}, False]]
                items.append(run(fam, [over, level, n], [box(2), ['build', cells]], [grass, dirt]))
    return items


def light_ice() -> list[dict]:
    """Ice between the light block and a covered grass block: the grass turns
    to dirt below a light the empty tunnel gives (`air`), so the level where it
    lasts behind ice tells what ice takes, at levels too low to melt it. And
    the level ice melts at, with the light block beside it."""
    fam = 'light_ice'
    items = []
    for name, block in (('air', AIR), ('ice', ('minecraft:ice', {})), ('hopper', HOPPER)):
        for level in range(3, 13):
            for n in range(REPLICAS):
                cells = [[at(0), *light(level), False], [at(1), *block, False], [at(2), *AIR, False],
                         [at(2, -1), 'minecraft:grass_block', {}, False]]
                items.append(run(fam, [name, level, n], [box(3), ['build', cells]], [at(2, -1), at(1)]))
    return items


def light_open() -> list[dict]:
    """Open cells: wheat on farmland and, beside a dirt square, one grass
    block under glass-free sky; `lit` adds a light block of 15 over them."""
    fam = 'light_open'
    items = []
    for time in (18000, 6000):
        for lit in (False, True):
            for n in range(8):
                cells = [[at(0, -1), 'minecraft:farmland', {'moisturized_amount': 7}, False],
                         [at(0), 'minecraft:wheat', {'growth': 0}, False],
                         [at(3, -1), 'minecraft:grass_block', {}, False]]
                cells += [[at(x, -1, z), 'minecraft:dirt', {}, False] for x, z in ((2, 0), (3, 1), (3, -1))]
                # Farmland and wheat have only dirt and stone round them.
                cells += [[at(x, -1, z), STONE, {}, False] for x, z in ((-1, 0), (1, 0), (0, 1), (0, -1), (2, 1),
                                                                        (2, -1), (4, 0), (4, 1), (4, -1))]
                if lit:
                    cells.append([at(1, 1), *light(15), False])
                items.append(run(fam, [time, 'lit' if lit else 'dark', n], [['build', cells]],
                                 [at(0), at(2, -1), at(3, -1, 1), at(3, -1, -1)], time))
    return items


FAMILIES = {'light_crops': light_crops, 'light_grass': light_grass, 'light_ice': light_ice, 'light_open': light_open}

MONSTERS = ['zombie', 'zombie_villager', 'husk', 'skeleton', 'stray', 'bogged', 'creeper', 'spider', 'cave_spider',
            'enderman', 'witch', 'slime', 'phantom', 'drowned', 'parched']
REACH = 72


def spawn_items(ticks: int) -> list[dict]:
    """`<roof|open>-<level at the feet>`: `none` has no light block at all, 0
    has the layer at level 3, so its light ends above the floor."""
    items = []
    cases = [('roof', None), ('roof', 0), ('roof', 1), ('roof', 2), ('roof', 4), ('roof', 7), ('roof', 8),
             ('open', None), ('open', 0), ('open', 1), ('open', 4), ('open', 7)]
    span = f'-{REACH} {{y}} -{REACH} {REACH} {{y}} {REACH}'
    for cover, level in cases:
        setup = ['difficulty normal', 'time set 18000']
        cleanup = ['gamerule domobspawning false']
        if cover == 'roof':
            setup.append(f'fill {span.format(y=-54)} stone')
            cleanup.append(f'fill {span.format(y=-54)} air')
        if level is not None:
            setup.append(f'fill {span.format(y=-57)} light_block_{level + 3}')
            cleanup.append(f'fill {span.format(y=-57)} air')
        items.append({'key': f'light|{cover}-{"none" if level is None else level}', 'player': [0.5, -60, 0.5, 0],
                      'setup': [*setup, 'gamerule domobspawning true'], 'cleanup': cleanup, 'ticks': ticks, 'every': 5,
                      'watch': [f'minecraft:{mob}' for mob in MONSTERS], 'clear': []})
    return items
