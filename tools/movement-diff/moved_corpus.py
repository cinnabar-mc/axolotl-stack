"""Write `corpus-moved.json`: a player that pistons, shulker boxes, boats, carts and mobs move or carry.

    python tools/movement-diff/moved_corpus.py

Asked by the movement lane (round 9). Commands do the moving, so an input at which something happens may be one off between two
sessions; the traces show where. Played with `bds_run.py --corpus tools/movement-diff/corpus-moved.json`. The second client,
`MoveViewer`, opens the shulker boxes. Findings: docs/research/player-movement-measurements-bds-1.26.51.md, "Moved by something else".
"""

from __future__ import annotations

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCENARIOS: list[dict] = []
FLOOR = {'from': [-8, 99, -8], 'to': [8, 99, 40], 'block': {'name': 'minecraft:stone'}}
# Slime and honey pull along what they touch: a floor no piston moves.
HARD = {'from': [-2, 98, -2], 'to': [2, 99, 8], 'block': {'name': 'minecraft:obsidian'}}
# Which `facing_direction` pushes which way: BDS turns the level ones round.
PUSHES = {'up': 1, 'south': 2, 'north': 3, 'east': 4}


def one(pos, name, **states) -> dict:
    return {'from': list(pos), 'to': list(pos), 'block': {'name': f'minecraft:{name}', **({'states': states} if states else {})}}


def add(name, description, world, feet, inputs, events, yaw=0) -> None:
    SCENARIOS.append({'name': name, 'description': description, 'world': [FLOOR, *world], 'start': {'feet': feet, **({'yaw': yaw} if yaw else {})}, 'inputs': inputs,
                      'events': [{'after': after, 'command': command} for after, command in events], 'flags': 'keys'})


def idle(ticks) -> dict:
    return {'ticks': ticks}


def go(ticks, **keys) -> dict:
    return {'ticks': ticks, 'forward': 1, **keys}


def power(pos, on=20, off=50) -> list:
    where = ' '.join(map(str, pos))
    return [(on, f'/setblock {where} redstone_block'), (off, f'/setblock {where} air')]


STILL, WAYS = [idle(80)], [idle(5), go(35), idle(40)]
for piston in ('piston', 'sticky_piston'):
    tag = 'sticky' if piston == 'sticky_piston' else 'plain'
    side = one((0, 100, 1), piston, facing_direction=PUSHES['south'])
    # A1 and A4: from the side. The head or the block ends up in the player's cell; from a second place it only just reaches it.
    for what, block in (('head', None), ('stone', 'stone'), ('slime', 'slime'), ('honey', 'honey_block')):
        cell = 2 if block is None else 3
        world = [*([HARD] if block in ('slime', 'honey_block') else []), side, *([one((0, 100, 2), block)] if block else [])]
        for place, z in (('in', cell + 0.5), ('edge', cell + 1.2)):
            add(f'side_{what}_{tag}_{place}', f'A {piston} pushes {"its head" if block is None else block} at a standing player, {"into its cell" if place == "in" else "its box only just in the way"}; later it goes back.',
                world, [0.5, 100, z], STILL, power((0, 100, 0)))
    # A2 and the slime of A4: from below.
    for what, block in (('head', None), ('stone', 'stone'), ('slime', 'slime')):
        low = 99 if block is None else 98
        add(f'up_{what}_{tag}', f'A {piston} under the player pushes {"its head" if block is None else block} up; later it goes back.',
            [one((0, low, 3), piston, facing_direction=PUSHES['up']), *([one((0, 99, 3), block)] if block else [])], [0.5, 100, 3.5], STILL, power((0, low - 1, 3)))
    # A3: the block it stands on goes sideways.
    for block in ('stone', 'honey_block', 'slime'):
        add(f'carry_{block.split("_")[0]}_{tag}', f'A {piston} pushes the {block} the player stands on sideways; later it goes back.',
            [*([] if block == 'stone' else [HARD]), one((0, 99, 2), piston, facing_direction=PUSHES['south']), one((0, 99, 3), block), one((0, 99, 4), 'air'), one((0, 98, 4), 'obsidian')],
            [0.5, 100, 3.5], STILL, power((0, 99, 1)))
# A5: walking towards it, already against it when it moves.
for what, block in (('head', None), ('stone', 'stone'), ('slime', 'slime')):
    cell = 2 if block is None else 3
    add(f'walk_side_{what}', f'The player walks against the piston or its {what} when that is pushed at it.',
        # (`/tp` takes a whole number for the middle of the block.)
        [*([HARD] if block == 'slime' else []), one((0, 100, 1), 'sticky_piston', facing_direction=PUSHES['south']), *([one((0, 100, 2), block)] if block else [])], [0.5, 100, cell + 3.2], WAYS, power((0, 100, 0), 24, 60), yaw=-180)
add('walk_up_slime', 'The player walks over a slime block as a piston pushes it up.', [one((0, 98, 3), 'sticky_piston', facing_direction=PUSHES['up']), one((0, 99, 3), 'slime')],
    [0.5, 100, 1.2], WAYS, power((0, 97, 3), 13, 50))

# B: the viewer opens a shulker box it placed itself, so that it opens the way it was placed.
VIEWER = 'MoveViewer'


def order(text) -> str:
    return f'/tellraw {VIEWER} ' + json.dumps({'rawtext': [{'text': f'bds-sweep:{text} ;'}]})


def box(on, face, beside, opened=30, closed=60) -> list:
    """The viewer stands `beside`, sets a box on the `face` of block `on` and opens it, then closes it."""
    x, y, z = on
    step = {1: (0, 1, 0), 3: (0, 0, 1)}[face]
    at = ' '.join(str(a + b) for a, b in zip(on, step))
    return [(1, f'/tp {VIEWER} {" ".join(map(str, beside))}'), (2, f'/replaceitem entity {VIEWER} slot.weapon.mainhand 0 undyed_shulker_box'), (4, order(f'use-on {x} {y} {z} {face}')),
            (10, f'/clear {VIEWER}'), (opened, order(f'use-on {at} 1')), (closed, order('close-inventory')), (78, f'/tp {VIEWER} -14.5 100 16.5')]


add('shulker_box_up', 'A shulker box opens upwards under the player and closes again.', [], [0.5, 102.4, 3.5], STILL, box((0, 99, 3), 1, (3.5, 100, 3.5)))
add('shulker_box_side', 'A shulker box opens sideways into a standing player and closes again.', [one((0, 100, 1), 'stone')], [0.5, 100, 3.4], STILL, box((0, 100, 1), 3, (3.5, 100, 2.5)))
add('shulker_box_side_walk', 'The same while the player walks against the box.', [one((0, 100, 1), 'stone')], [0.5, 100, 6.2], WAYS, box((0, 100, 1), 3, (3.5, 100, 2.5), 24, 60), yaw=-180)

# C and D: what else a player can stand on or run into. Each is summoned after the first input and gone before the next scenario.
GONE = '/kill @e[type=!player]'
THINGS = {'boat': 'boat {} 0 0', 'chest_boat': 'chest_boat {} 0 0', 'minecart': 'minecart {}', 'shulker': 'shulker {}', 'happy_ghast': 'happy_ghast {} 0 0 minecraft:spawn_adult', 'boat_across': 'boat {} 90 0'}
for thing, summon in THINGS.items():
    height = 4.6 if thing == 'happy_ghast' else 1.8

    def with_it(at, ticks) -> list:
        return [(1, GONE), (2, '/summon ' + summon.format(at)), (ticks - 2, GONE)]

    add(f'on_{thing}', f'Fall onto a {thing}, stand on it, walk off.', [], [0.5, 100 + height, 3.5], [idle(40), go(25), idle(15)], with_it('0.5 100 3.5', 80))
    add(f'jump_on_{thing}', f'Stand on a {thing}, then jump on it.', [], [0.5, 100 + height, 3.5], [idle(35), {'ticks': 1, 'jump': True}, idle(29)], with_it('0.5 100 3.5', 65))
    add(f'into_{thing}', f'Walk into the side of a {thing}.', [], [0.5, 100, 0.5], [idle(12), go(45), idle(13)], with_it('0.5 100 5.5', 70))
    if thing not in ('happy_ghast', 'shulker'):
        add(f'jump_onto_{thing}', f'Walk at a {thing} and jump onto it.', [], [0.5, 100, 0.5], [idle(12), go(6), go(20, jump=True), go(12), idle(15)], with_it('0.5 100 4.5', 65))
# D: a cart that rolls down a slope at a standing player, and a boat a piston pushes at one.
RAILS = [{'from': [0, 100, 10], 'to': [0, 100, 13], 'block': {'name': 'minecraft:stone'}}, {'from': [0, 100, 0], 'to': [0, 100, 8], 'block': {'name': 'minecraft:rail'}}, one((0, 100, 9), 'rail', rail_direction=5),
         {'from': [0, 101, 10], 'to': [0, 101, 12], 'block': {'name': 'minecraft:rail'}}]
for name, feet in (('cart_rolls_in', [0.5, 100, 3.5]), ('cart_rolls_past', [1.05, 100, 3.5])):
    add(name, 'A minecart rolls down a slope at a standing player.', RAILS, feet, [idle(110)], [(1, GONE), (10, '/summon minecart 0.5 100.6 9.5'), (108, GONE)])
add('boat_pushed_in', 'A piston pushes a boat at a standing player.', [one((0, 100, 0), 'piston', facing_direction=PUSHES['south'])], [0.5, 100, 3.4], [idle(80)],
    [(1, GONE), (2, '/summon boat 0.5 100 1.8'), (20, '/setblock 1 100 0 redstone_block'), (78, GONE)])

names = [s['name'] for s in SCENARIOS]
assert len(names) == len(set(names)), sorted(n for n in names if names.count(n) > 1)
lines = ',\n'.join('  ' + json.dumps(s) for s in SCENARIOS)
(HERE / 'corpus-moved.json').write_text(f'{{\n "scenarios": [\n{lines}\n ]\n}}\n', encoding='utf-8', newline='\n')
print(len(names), 'scenarios,', sum(seg['ticks'] for s in SCENARIOS for seg in s['inputs']), 'inputs')
