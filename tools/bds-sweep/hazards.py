"""Rain, projectiles and block light against an enderman, and the sounds of a
drowned in shallow water (`sweep.py enderman-more`, `sweep.py
drowned-ambient`), for the per-tick `effects` job. Run with `--client-capture`.

- `cover`: rain on an enderman under a roof 20 blocks up (out of its teleport
  cube) of stone, glass, leaves or slabs, or none; under one block two over its
  head, put back every 5 ticks.
- `climate`: rain on an enderman on a stone platform in a natural world
  (`--level-type DEFAULT --world-from ...`): the spots of `CLIMATES`.
- `weather`: whether snow settles or water freezes at the same spots.
- `lit`: quiet ticks on the high platform at midnight and under a roof at
  noon, with a light block of 15 over every cell, for the rate of its random
  teleports (measured without block light: 0.013 a tick in the dark, 0.05 in
  daylight).
- `rate`: the same rate at noon and at midnight, open and roofed, with and
  without the light blocks, counted on its own spot only.
- `shot`: a dispenser two blocks away shoots 20 arrows, snowballs, eggs, ...
  at it on the open superflat, where one attempt in two lands.
- `tries`: arrows while nearly no attempt can land: water covers the floor but
  for `posts` stone posts, so an attempt lands with a known small chance and
  the share of dodged arrows gives the number of attempts.
"""

from __future__ import annotations

import random

from sweep_rows import track_row

HOME = [4.5, -60, 0.5, 90]
HIGH = [4.5, -44, 0.5, 90]
NEAR = [4.5, -60, -8.5, 180]
ENDERMAN = '@e[type=minecraft:enderman]'
PLATFORM = 'fill -12 -45 -16 21 -45 17 stone'
PROJECTILES = ('arrow', 'snowball', 'egg', 'trident', 'fire_charge', 'wind_charge', 'experience_bottle',
               'splash_potion')
# The teleport cube reaches 16 blocks from the feet on x and z.
CUBE = 16


def undo(line: str) -> str:
    return line.rsplit(' ', 1)[0] + ' air'


def put_back(spot) -> str:
    return f'tp {ENDERMAN} {spot[0]} {spot[1]} {spot[2]} 90 0'


def posts(count: int) -> list[tuple[int, int]]:
    """`count` columns of the cube round the enderman, never next to another
    or to its own (4, 0), the same in every run."""
    rng = random.Random(count)
    spots = [(x, z) for x in range(4 - CUBE + 1, 4 + CUBE, 2) for z in range(-CUBE + 1, CUBE, 2)
             if abs(x - 4) > 2 or abs(z) > 2]
    return sorted(rng.sample(spots, count))


def enderman_more(player: str, climates: dict | None = None) -> list[dict]:
    restore = [f'gamemode creative {player}', 'time set 18000', 'weather clear', f'kill {ENDERMAN}',
               'kill @e[type=minecraft:item]', 'kill @e[type=minecraft:arrow]', 'kill @e[type=minecraft:thrown_trident]']
    items = []

    def item(key, ticks, actions=(), setup=(), cleanup=(), player=NEAR, spot=HOME) -> None:
        items.append({'key': f'enderman|{key}', 'mob': 'minecraft:enderman', 'at': list(spot), 'player': list(player),
                      'frozen': True, 'ticks': ticks, 'setup': list(setup), 'cleanup': [*restore, *cleanup],
                      'actions': list(actions)})

    heal = f'effect {ENDERMAN} instant_health 1 4 true'
    # Its own spot every 5 ticks, a full heal every 20.
    held = [{'t': t, 'commands': [put_back(HOME)] + ([heal] if t % 20 == 5 else [])} for t in range(5, 300, 5)]
    roofs = {'none': None, 'stone': 'stone', 'glass': 'glass', 'leaves': 'oak_leaves ["persistent_bit"=true]',
             'slab': 'oak_slab ["minecraft:vertical_half"="bottom"]'}
    for n in range(3):
        for name, block in roofs.items():
            roof = [f'fill -20 -40 -24 29 -40 25 {block}'] if block else []
            item(f'cover-roof_{name}-{n}', 300, held, ['weather rain', *roof], ['fill -20 -40 -24 29 -40 25 air'])
        for name in ('stone', 'glass', 'leaves'):
            item(f'cover-block_{name}-{n}', 300, held, ['weather rain', f'setblock 4 -55 0 {roofs[name]}'],
                 ['setblock 4 -55 0 air'])
    for name, (x, y, z) in (climates or {}).items():
        floor = f'fill {x - 20} {y - 1} {z - 20} {x + 20} {y - 1} {z + 20} stone'
        air = [f'fill {x - 20} {y + dy} {z - 20} {x + 20} {y + dy} {z + 20} air' for dy in range(4)]
        spot = [x + 0.5, y, z + 0.5, 90]
        there = [{'t': t, 'commands': [put_back(spot)] + ([heal] if t % 20 == 5 else [])} for t in range(5, 300, 5)]
        items.append({'key': f'enderman|climate-{name}-prepare', 'mob': None, 'at': None, 'ticks': 240,
                      'player': [x + 0.5, y + 2, z + 0.5, 0], 'setup': ['weather rain'], 'cleanup': [],
                      'actions': [{'t': 200, 'commands': [*air, floor]}]})
        # What falls there: snow settles on the platform and freezes water in
        # it, or neither. A command that finds no such block fails.
        pool = f'fill {x - 3} {y - 1} {z - 3} {x + 3} {y - 1} {z + 3}'
        whole = f'fill {x - 15} {y} {z - 15} {x + 15} {y} {z + 15}'
        items.append({'key': f'enderman|weather-{name}', 'mob': None, 'at': None, 'ticks': 700,
                      'player': [x + 8.5, y + 2, z + 0.5, 0], 'setup': ['weather rain'],
                      'cleanup': ['gamerule randomtickspeed 0', 'weather clear', f'{pool} stone'],
                      'actions': [{'t': 200, 'commands': [floor, f'{pool} water', 'gamerule randomtickspeed 2000']},
                                  {'t': 690, 'commands': [f'{whole} air replace snow_layer',
                                                          f'{pool} stone replace ice']}]})
        for n in range(3):
            item(f'climate-{name}-{n}', 300, there, ['weather rain'], player=[x + 0.5, y, z - 7.5, 0], spot=spot)

    idle = [{'t': 5 + 40 * k, 'commands': [put_back(HIGH)]} for k in range(50)]
    lamp = 'fill -12 -41 -16 21 -41 17 light_block_15'
    roof = 'fill -12 -38 -16 21 -38 17 stone'
    for n in range(2):
        item(f'lit-night-{n}', 2000, idle, [PLATFORM, lamp], [undo(PLATFORM), undo(lamp)], spot=HIGH)
        item(f'lit-roof-{n}', 2000, idle, [PLATFORM, lamp, roof, 'time set 6000'],
             [undo(PLATFORM), undo(lamp), undo(roof)], spot=HIGH)

    # Every pair of time, roof and light; back on its spot every 20 ticks, so
    # that nearly all ticks are spent there.
    still = [{'t': 5 + 20 * k, 'commands': [put_back(HIGH)]} for k in range(100)]
    for time, clock in (('noon', 6000), ('night', 18000)):
        for cover in ('open', 'roof'):
            for light in ('lit', 'dark'):
                extra = ([lamp] if light == 'lit' else []) + ([roof] if cover == 'roof' else [])
                item(f'rate-{time}-{cover}-{light}-0', 2000, still, [PLATFORM, *extra, f'time set {clock}'],
                     [undo(line) for line in [PLATFORM, *extra]], spot=HIGH)

    def volley(shoot: list[str], stop: list[str], spot=HOME, every: int = 30, count: int = 20) -> list[dict]:
        out = []
        for k in range(count):
            out += [{'t': 5 + every * k, 'commands': [put_back(spot), heal]},
                    {'t': 10 + every * k, 'commands': shoot}, {'t': 14 + every * k, 'commands': stop}]
        return [action for action in out if action['commands']]

    fire, off = ['setblock 2 -58 0 redstone_block'], ['setblock 2 -58 0 air']

    def loaded(what: str) -> list[str]:
        return ['setblock 2 -59 0 dispenser ["facing_direction"=5]',
                *(f'replaceitem block 2 -59 0 slot.container {slot} {what} {1 if what in ("trident", "splash_potion") else 16}'
                  for slot in range(9))]

    for what in PROJECTILES:
        item(f'shot-{what}', 620, volley(fire, off), loaded(what), ['setblock 2 -58 0 air', 'setblock 2 -59 0 air'])
    for count, runs in ((24, 5), (96, 3)):
        sea = [f'fill {4 - 18} -60 -18 {4 + 18} -60 18 water', 'setblock 4 -60 0 stone', 'setblock 2 -60 0 stone']
        dry = [f'fill {4 - 18} -60 -18 {4 + 18} -56 18 air']
        up = [4.5, -59, 0.5, 90]
        raised = [line.replace('2 -59 0', '2 -58 0') for line in loaded('arrow')]
        for n in range(runs):
            item(f'tries-{count}-{n}', 1220, volley(['setblock 2 -57 0 redstone_block'], ['setblock 2 -57 0 air'],
                                                    up, every=20, count=60),
                 [*sea, *(f'setblock {x} -60 {z} stone' for x, z in posts(count)), *raised],
                 ['setblock 2 -57 0 air', 'setblock 2 -58 0 air', *dry], player=[4.5, -56, -8.5, 180], spot=up)
    return items


def drowned_ambient(player: str) -> list[dict]:
    """Twelve frozen drowned in pens one block wide, 1,200 ticks at midnight:
    dry, in water one block deep (at their feet), in flowing water, two and
    three deep; which ambient sound each makes is in the client's capture."""
    items = []
    spots = [(x, z) for x in (3, 5, 7, 9) for z in (-2, 0, 2)]
    area = 'fill 2 -60 -3 10 {top} 3 {block}'
    for name, water in (('dry', []), ('feet', [(-60, 'water')]), ('two', [(-60, 'water'), (-59, 'water')]),
                        ('three', [(-60, 'water'), (-59, 'water'), (-58, 'water')])):
        for n in range(2):
            pens = [area.format(top=-57, block='glass')]
            for x, z in spots:
                pens.append(f'fill {x} -60 {z} {x} -57 {z} air')
                pens += [f'setblock {x} {y} {z} {block}' for y, block in water]
            summon = [f'summon minecraft:drowned {x}.5 -60 {z}.5 0 0 minecraft:as_adult' for x, z in spots]
            row = track_row('drowned-ambient', f'{name}-{n}', 'drowned', 'as_adult', (3.5, -60, -1.5, 0),
                            (0.5, -60, 0.5, -90), 1200, setup=[*pens, *summon[1:]],
                            cleanup=[area.format(top=-57, block='air'), 'kill @e[type=minecraft:drowned]'],
                            actions=[{'t': 0, 'commands': ['effect @e[type=minecraft:drowned] slowness 100000 255 true']}])
            items.append(row)
    return items
