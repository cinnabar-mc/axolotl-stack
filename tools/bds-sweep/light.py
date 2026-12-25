"""Block light, read from what depends on it: BDS sends no light levels, so a
crop, a grass block or a monster is the sensor.

For the `scenarios` job on the 6-block grid (up to 64 cells a wave):

- `light_crops`: a tunnel one block high and wide, sealed in stone: a light
  block of level k, up to three cells of a medium, wheat on moist farmland.
  The lowest k at which the wheat grows tells what the medium takes. With
  nothing between them, the light at the wheat is k - 1.
- `light_grass`: a sealed tunnel two cells long over one grass block and one
  dirt block, the light block over either.
- `light_emitters`: wheat behind glowstone and sea lanterns.
- `light_ice`: what ice takes, read from the light a dirt block needs to turn
  to grass.
- `light_open`: wheat and grass under the open sky, by day and at midnight,
  with and without a light block.

For the `spawn_watch` job (`sweep.py light-spawn`): every monster that spawns
around the still player on a floor whose every cell has the same block light
(a layer of light blocks three over the floor), under a roof and in the open.
Run it with `--view-distance 10`: the layer reaches 72 blocks.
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


def light_emitters() -> list[dict]:
    """Emitters that let no light in: behind a hopper (3), leaves (1) and air
    (1) a glowstone's 15 leaves 9 at the wheat, behind two hoppers 8, if the
    cell beside the emitter counts from its full level. A light block of 15,
    which lets light through, is the control."""
    fam = 'light_emitters'
    items = []
    for name, block in (('light_block_15', light(15)), ('glowstone', ('minecraft:glowstone', {})),
                        ('sea_lantern', ('minecraft:sea_lantern', {}))):
        for left, between in ((9, [HOPPER, LEAVES, AIR]), (8, [HOPPER, HOPPER])):
            wheat = len(between) + 1
            cells = [[at(0), *block, False], *([at(x), *cell, False] for x, cell in enumerate(between, 1)),
                     [at(wheat, -1), 'minecraft:farmland', {'moisturized_amount': 7}, False],
                     [at(wheat), 'minecraft:wheat', {'growth': 0}, False]]
            for n in range(REPLICAS):
                items.append(run(fam, [name, left, n], [box(wheat + 1), ['build', cells]], [at(wheat), at(1)]))
    return items


def light_ice() -> list[dict]:
    """Ice melts once its own cell has a light of 9, so wheat behind it cannot
    be the sensor. A dirt block can: a brightly lit grass block in a tunnel of
    its own (z = 0) turns the dirt diagonal to it (x = 1, z = 1) to grass only
    if the cell over the dirt has light enough, which comes from a light block
    at x = 3 through one cell of air, ice or a hopper."""
    fam = 'light_ice'
    items = []
    for name, block in (('air', AIR), ('ice', ('minecraft:ice', {})), ('hopper', HOPPER)):
        for level in range(4, 12):
            for n in range(REPLICAS):
                cells = [[at(0), *light(12), False], [at(0, -1), 'minecraft:grass_block', {}, False],
                         [at(1, 0, 1), *AIR, False], [at(1, -1, 1), 'minecraft:dirt', {}, False],
                         [at(2, 0, 1), *block, False], [at(3, 0, 1), *light(level), False]]
                items.append(run(fam, [name, level, n], [['fill', at(-1, -1, -1), at(4, 1, 2), 'stone'],
                                                         ['build', cells]], [at(1, -1, 1), at(2, 0, 1), at(0, -1)]))
    return items


def light_open() -> list[dict]:
    """Open cells on a stone floor that hides the world's own grass: wheat on
    farmland, and one grass block with dirt on three sides. `lit` adds a light
    block of 15 over them, in waves of its own (its light reaches the next
    cells). Midnight, noon and two moments of dusk: at 12950 the sky is
    darkened by 6 (a light of 9 is left), at 13150 by 7."""
    fam = 'light_open'
    items = []
    for time in (18000, 13150, 12950, 6000):
        for lit in (False, True):
            if lit and time not in (18000, 6000):
                continue
            for n in range(8):
                cells = [[at(0, -1), 'minecraft:farmland', {'moisturized_amount': 7}, False],
                         [at(0), 'minecraft:wheat', {'growth': 0}, False],
                         [at(3, -1), 'minecraft:grass_block', {}, False]]
                cells += [[at(x, -1, z), 'minecraft:dirt', {}, False] for x, z in ((2, 0), (3, 1), (3, -1))]
                if lit:
                    cells.append([at(1, 1), *light(15), False])
                row = run(fam, [time, 'lit' if lit else 'dark', n],
                          [['fill', at(-1, -1, -2), at(4, -1, 3), 'stone'], ['build', cells]],
                          [at(0), at(2, -1), at(3, -1, 1), at(3, -1, -1)], time)
                if lit:
                    row['steps'].append(['wait', 1])
                items.append(row)
    return items


FAMILIES = {'light_crops': light_crops, 'light_grass': light_grass, 'light_emitters': light_emitters,
            'light_ice': light_ice, 'light_open': light_open}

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
    for index, (cover, level) in enumerate(cases):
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
                      'watch': [f'minecraft:{mob}' for mob in MONSTERS], 'clear': [],
                      # The first item of either half waits for the chunks.
                      'settle': 300 if index in (0, 7) else 0})
    return items
