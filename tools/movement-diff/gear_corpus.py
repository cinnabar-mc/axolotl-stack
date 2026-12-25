"""Write `corpus-gear.json`: how Depth Strider, Soul Speed, Swift Sneak and Weaving change a player's movement.

    python tools/movement-diff/gear_corpus.py

Every situation is played at each level of its enchantment and once without it (`_0`, the control). The corpus is
played like `corpus.json`, `bds_run.py --corpus tools/movement-diff/corpus-gear.json`; unastar is not expected to
match it yet. Findings: docs/research/player-movement-measurements-bds-1.26.51.md, "Gear and Weaving".
"""

from __future__ import annotations

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAIN = {s['name']: s for s in json.loads((HERE / 'corpus.json').read_text(encoding='utf-8'))['scenarios']}
SCENARIOS: list[dict] = []


def fill(lo, hi, name, **states) -> dict:
    block = {'name': f'minecraft:{name}'}
    if states:
        block['states'] = {k.replace('__', ':'): v for k, v in states.items()}
    return {'from': list(lo), 'to': list(hi), 'block': block}


FLOOR = fill([-8, 99, -8], [8, 99, 40], 'stone')
WORN = {'depth_strider': ('feet', 'diamond_boots'), 'soul_speed': ('feet', 'diamond_boots'), 'swift_sneak': ('legs', 'diamond_leggings')}


def add(name, enchantment, description, world, feet, inputs, effects=(), levels=(0, 1, 2, 3), yaw=0, **extra) -> None:
    for level in levels:
        start: dict = {'feet': feet, **({'yaw': yaw} if yaw else {})}
        if effects:
            start['effects'] = [{'effect': e, 'amplifier': a} for e, a in effects]
        if level and enchantment != 'weaving':
            slot, item = WORN[enchantment]
            start['gear'] = [{'slot': slot, 'item': item, 'enchantment': [enchantment, level]}]
        elif level:
            start['effects'] = [*start.get('effects', []), {'effect': 'weaving', 'amplifier': level - 1}]
        SCENARIOS.append({'name': f'{name}_{level}', 'description': f'{description} {enchantment.replace("_", " ").capitalize()} {level}.',
                          'world': [FLOOR, *world], 'start': start, 'inputs': inputs} | extra)


def again(source, enchantment, name=None, **more) -> None:
    """A scenario of the main corpus, played with the enchantment."""
    s = MAIN[source]
    add(name or source, enchantment, s['description'], s['world'][1:] if s['world'][0] == FLOOR else s['world'], s['start']['feet'], s['inputs'],
        effects=[(e['effect'], e['amplifier']) for e in s['start'].get('effects', [])], yaw=s['start'].get('yaw', 0),
        **{k: s[k] for k in ('formed', 'events', 'settle') if k in s}, **more)


def idle(ticks) -> dict:
    return {'ticks': ticks}


def go(ticks, **keys) -> dict:
    return {'ticks': ticks, 'forward': 1, **keys}


def pool(deep, floor='stone', liquid='water') -> list[dict]:
    """`deep` blocks of water over the floor, 7 wide and 26 long from z 3."""
    return [fill([-8, 99, -8], [8, 99, 40], floor), fill([-4, 100, 2], [4, 99 + deep, 29], 'glass'), fill([-3, 100, 3], [3, 99 + deep, 28], liquid)]


# --- Depth Strider -----------------------------------------------------------------------------
DS = 'depth_strider'
add('ds_walk', DS, 'Walk on the floor of a pool three deep, then stop.', pool(3), [0.5, 100, 4.5], [idle(5), go(35), idle(12)])
add('ds_walk_speed', DS, 'The same under Speed II.', pool(3), [0.5, 100, 4.5], [idle(5), go(35), idle(12)], effects=[('speed', 1)])
add('ds_walk_slowness', DS, 'The same under Slowness II.', pool(3), [0.5, 100, 4.5], [idle(5), go(35), idle(12)], effects=[('slowness', 1)], levels=(0, 3))
add('ds_diagonal', DS, 'Walk forward and left on the floor of a pool.', pool(3), [-2.5, 100, 4.5], [idle(5), go(25, strafe=1), idle(8)], levels=(0, 3))
add('ds_sink', DS, 'Walk ahead while sinking from the middle of a pool six deep.', pool(6), [0.5, 104, 4.5], [idle(5), go(35), idle(12)])
add('ds_rise', DS, 'Hold jump and forward from the floor, then only forward, then nothing.', pool(6), [0.5, 100, 4.5],
    [idle(5), go(25, jump=True), go(15), idle(12)])
add('ds_jump', DS, 'Hold jump without a direction.', pool(6), [0.5, 100, 4.5], [idle(5), {'ticks': 25, 'jump': True}, idle(12)], levels=(0, 3))
add('ds_sneak', DS, 'Sneak on the floor of a pool.', pool(3), [0.5, 100, 4.5], [idle(5), go(30, sneak=True), idle(10)])
add('ds_shallow', DS, 'Walk through water one deep, then sprint.', pool(1), [0.5, 100, 4.5], [idle(5), go(25), go(25, sprint=True), idle(12)])
add('ds_shallow_jump', DS, 'Sprint-jump through water one deep.', pool(1), [0.5, 100, 4.5], [idle(5), go(40, sprint=True, jump=True), idle(10)], levels=(0, 1, 3))
add('ds_swim', DS, 'Sprint-swim straight ahead, down and up.', pool(6), [0.5, 102, 3.5],
    [idle(5), go(20, sprint=True), go(12, sprint=True, pitch=30), go(20, sprint=True, pitch=-40), idle(12)])
add('ds_swim_speed', DS, 'Sprint-swim under Speed II.', pool(6), [0.5, 102, 3.5], [idle(5), go(35, sprint=True), idle(12)], effects=[('speed', 1)])
add('ds_swim_stop', DS, 'Sprint-swim, let go of the sprint key and walk on.', pool(6), [0.5, 102, 3.5], [idle(5), go(20, sprint=True), go(20), idle(10)], levels=(0, 1, 3))
add('ds_ice', DS, 'Walk on packed ice under water.', pool(3, 'packed_ice'), [0.5, 100, 4.5], [idle(5), go(30), idle(15)], levels=(0, 3))
add('ds_lava', DS, 'Walk in lava one deep.', pool(1, 'stone', 'lava'), [0.5, 100, 4.5], [idle(5), go(30), idle(10)], effects=[('fire_resistance', 0)], levels=(0, 3))
add('ds_into_water', DS, 'Walk off a ledge into a pool two deep and on through it.',
    [fill([-4, 100, -8], [4, 101, 3], 'stone'), fill([-4, 100, 4], [4, 101, 24], 'glass'), fill([-3, 100, 4], [3, 101, 23], 'water')],
    [0.5, 102, 1.5], [idle(5), go(45), idle(10)], levels=(0, 1, 3))
for source in ('current_stand', 'current_walk_up', 'current_diamond_walk', 'water_climb_out'):
    again(source, DS, f'ds_{source}')

# --- Soul Speed --------------------------------------------------------------------------------
SS = 'soul_speed'
for block in ('soul_sand', 'soul_soil'):
    ground = [fill([-8, 99, -8], [8, 99, 40], block)]
    tag = 'ss_' + block[5:]
    add(f'{tag}_walk', SS, f'Walk on {block}, then stop.', ground, [0.5, 100, 0.5], [idle(5), go(30), idle(12)])
    add(f'{tag}_sprint', SS, f'Sprint on {block}, then stop.', ground, [0.5, 100, 0.5], [idle(5), go(30, sprint=True), idle(12)])
    add(f'{tag}_sprint_jump', SS, f'Sprint-jump on {block}.', ground, [0.5, 100, 0.5], [idle(5), go(40, sprint=True, jump=True), idle(10)])
    add(f'{tag}_jump', SS, f'Walk on {block} and jump once.', ground, [0.5, 100, 0.5], [idle(5), go(15), go(1, jump=True), go(20), idle(8)])
    add(f'{tag}_sneak', SS, f'Sneak on {block}.', ground, [0.5, 100, 0.5], [idle(5), go(25, sneak=True), idle(8)], levels=(0, 3))
    add(f'{tag}_speed', SS, f'Walk on {block} under Speed II.', ground, [0.5, 100, 0.5], [idle(5), go(30), idle(12)], effects=[('speed', 1)], levels=(0, 3))
    add(f'{tag}_slowness', SS, f'Walk on {block} under Slowness II.', ground, [0.5, 100, 0.5], [idle(5), go(30), idle(12)], effects=[('slowness', 1)], levels=(0, 3))
    add(f'{tag}_onto_stone', SS, f'Walk from {block} onto stone and back onto {block}.', [*ground, fill([-8, 99, 5], [8, 99, 9], 'stone')],
        [0.5, 100, 2.5], [idle(5), go(50), idle(10)])
    add(f'{tag}_sprint_onto_stone', SS, f'Sprint-jump from {block} onto stone.', [*ground, fill([-8, 99, 5], [8, 99, 40], 'stone')],
        [0.5, 100, 0.5], [idle(5), go(40, sprint=True, jump=True), idle(10)], levels=(0, 3))
    add(f'{tag}_edge', SS, f'Walk along the edge between {block} and stone, the feet over both.', [fill([1, 99, -8], [8, 99, 40], block)],
        [0.9, 100, 0.5], [idle(5), go(25), idle(8)], levels=(0, 3))
    for cover, top in (('white_carpet', 100.0625), ('smooth_stone_slab', 100.5), ('snow_layer', 100.0)):
        add(f'{tag}_{cover.split("_")[-1]}', SS, f'Walk on {cover} that lies on {block}.', [*ground, fill([-8, 100, -8], [8, 100, 40], cover)],
            [0.5, top, 0.5], [idle(5), go(30), idle(10)], levels=(0, 3))
    if block == 'soul_soil':  # Soul sand under water makes bubble columns.
        add(f'{tag}_water', SS, f'Walk on {block} under water two deep.', pool(2, block), [0.5, 100, 4.5], [idle(5), go(30), idle(10)], levels=(0, 3))
    add(f'{tag}_ice', SS, f'Walk from {block} onto packed ice.', [*ground, fill([-8, 99, 4], [8, 99, 40], 'packed_ice')], [0.5, 100, 0.5],
        [idle(5), go(30), idle(15)], levels=(0, 3))
add('ss_stone_walk', SS, 'Walk on stone.', [], [0.5, 100, 0.5], [idle(5), go(25), idle(10)], levels=(0, 3))

# --- Swift Sneak -------------------------------------------------------------------------------
SW = 'swift_sneak'


def sprinting(first, last) -> list[dict]:
    """The client says it sprints on inputs `first` to `last`, whatever else it does."""
    return [{'after': tick - 1, 'press': ['sprintdown', 'sprinting', *(['startsprinting'] if tick == first else [])]} for tick in range(first, last + 1)]


add('sw_walk', SW, 'Sneak ahead, then stop.', [], [0.5, 100, 0.5], [idle(5), go(30, sneak=True), idle(10)])
add('sw_back', SW, 'Sneak backwards.', [], [0.5, 100, 20.5], [idle(5), {'ticks': 25, 'forward': -1, 'sneak': True}, idle(8)], levels=(0, 3))
add('sw_diagonal', SW, 'Sneak forward and left.', [], [0.5, 100, 0.5], [idle(5), go(25, strafe=1, sneak=True), idle(8)])
add('sw_diagonal_norm', SW, 'Sneak forward and left with a normalised vector.', [], [0.5, 100, 0.5],
    [idle(5), {'ticks': 25, 'forward': 0.70710677, 'strafe': 0.70710677, 'sneak': True}, idle(8)])
add('sw_jump', SW, 'Jump while sneaking ahead.', [], [0.5, 100, 0.5], [idle(5), go(10, sneak=True), go(1, sneak=True, jump=True), go(25, sneak=True), idle(8)])
add('sw_speed', SW, 'Sneak ahead under Speed II.', [], [0.5, 100, 0.5], [idle(5), go(30, sneak=True), idle(10)], effects=[('speed', 1)])
add('sw_let_go', SW, 'Walk, sneak and walk again.', [], [0.5, 100, 0.5], [idle(5), go(12), go(15, sneak=True), go(12), idle(8)])
add('sw_edge', SW, 'Sneak to the edge of a block and against it.', [fill([-8, 99, 3], [8, 99, 40], 'air')], [0.5, 100, 0.5], [idle(5), go(40, sneak=True), idle(8)])
add('sw_soul_sand', SW, 'Sneak on soul sand.', [fill([-8, 99, -8], [8, 99, 40], 'soul_sand')], [0.5, 100, 0.5], [idle(5), go(30, sneak=True), idle(10)], levels=(0, 3))
add('sw_ice', SW, 'Sneak on packed ice.', [fill([-8, 99, -8], [8, 99, 40], 'packed_ice')], [0.5, 100, 0.5], [idle(5), go(35, sneak=True), idle(15)], levels=(0, 3))
add('sw_water', SW, 'Sneak on the floor of a pool.', pool(3), [0.5, 100, 4.5], [idle(5), go(30, sneak=True), idle(10)], levels=(0, 3))
add('sw_low', SW, 'Sneak under a ceiling 1.5 high and let go of the key there.', [fill([-8, 101, 3], [8, 101, 20], 'smooth_stone_slab', minecraft__vertical_half='top')],
    [0.5, 100, 0.5], [idle(5), go(25, sneak=True), go(25), idle(8)], levels=(0, 3))
add('sw_sprint_first', SW, 'Sprint, then sneak and go on claiming the sprint.', [], [0.5, 100, 0.5], [idle(5), go(12), go(25, sneak=True), idle(10)],
    flags='keys', events=sprinting(6, 42))
add('sw_sneak_first', SW, 'Sneak, then claim a sprint too.', [], [0.5, 100, 0.5], [idle(5), go(35, sneak=True), idle(10)], flags='keys', events=sprinting(18, 40))
add('sw_sprint_jump', SW, 'Sneak, claim a sprint and jump all the way.', [], [0.5, 100, 0.5], [idle(5), go(10, sneak=True), go(30, sneak=True, jump=True), idle(10)],
    flags='keys', events=sprinting(8, 45))

# --- Gear that changes on the way ----------------------------------------------------------------


def wear(slot, item, enchantment=None, level=0) -> str:
    """The command of an event that changes what the player wears."""
    if enchantment:
        return f'/loot replace entity @s slot.armor.{slot} 0 loot "movement/{item}_{enchantment}_{level}"'
    return f'/replaceitem entity @s slot.armor.{slot} 0 {item}'


ON_SOIL = [fill([-8, 99, -8], [8, 99, 40], 'soul_soil')]
for name, first, enchantment, description, world, feet, keys, change in (
    ('sw_swap', 1, SW, 'Sneak in level I, the leggings change to level III after input 20', [], [0.5, 100, 0.5], {'sneak': True}, [(20, wear('legs', 'diamond_leggings', SW, 3))]),
    ('sw_swap_down', 3, SW, 'Sneak in level III, the leggings change to level I after input 20', [], [0.5, 100, 0.5], {'sneak': True}, [(20, wear('legs', 'diamond_leggings', SW, 1))]),
    ('sw_swap_other', 1, SW, 'Sneak in level I, the leggings change to golden ones of level III after input 20', [], [0.5, 100, 0.5], {'sneak': True}, [(20, wear('legs', 'golden_leggings', SW, 3))]),
    ('sw_swap_empty', 1, SW, 'Sneak in level I, take the leggings off after input 15 and put level III on after 25', [], [0.5, 100, 0.5], {'sneak': True}, [(15, wear('legs', 'air')), (25, wear('legs', 'diamond_leggings', SW, 3))]),
    ('sw_taken_off', 3, SW, 'Sneak in level III, the leggings go after input 20', [], [0.5, 100, 0.5], {'sneak': True}, [(20, wear('legs', 'air'))]),
    ('sw_put_on', 0, SW, 'Sneak without leggings, level III comes after input 20', [], [0.5, 100, 0.5], {'sneak': True}, [(20, wear('legs', 'diamond_leggings', SW, 3))]),
    ('ds_swap', 1, DS, 'Walk under water in level I, the boots change to level III after input 20', pool(3), [0.5, 100, 4.5], {}, [(20, wear('feet', 'diamond_boots', DS, 3))]),
    ('ds_taken_off', 3, DS, 'Walk under water in level III, the boots go after input 20', pool(3), [0.5, 100, 4.5], {}, [(20, wear('feet', 'air'))]),
    ('ss_swap', 1, SS, 'Walk on soul soil in level I, the boots change to level III after input 20', ON_SOIL, [0.5, 100, 0.5], {}, [(20, wear('feet', 'diamond_boots', SS, 3))]),
    ('ss_taken_off', 3, SS, 'Walk on soul soil in level III, the boots go after input 20', ON_SOIL, [0.5, 100, 0.5], {}, [(20, wear('feet', 'air'))]),
    ('ss_put_on', 0, SS, 'Walk on soul soil without boots, level III comes after input 20', ON_SOIL, [0.5, 100, 0.5], {}, [(20, wear('feet', 'diamond_boots', SS, 3))]),
):
    add(name, enchantment, description + '.', world, feet, [idle(5), go(40, **keys), idle(8)], levels=(first,), events=[{'after': after, 'command': command} for after, command in change])
add('ss_taken_off_standing', SS, 'Walk on soul soil, stand still, lose the boots there after input 30 and walk again.', ON_SOIL, [0.5, 100, 0.5],
    [idle(5), go(12), idle(25), go(12), idle(5)], levels=(3,), events=[{'after': 30, 'command': wear('feet', 'air')}])
add('ss_taken_off_air', SS, 'Jump off soul soil and lose the boots in the air.', ON_SOIL, [0.5, 100, 0.5],
    [idle(5), go(12), go(1, jump=True), go(25), idle(5)], levels=(3,), events=[{'after': 22, 'command': wear('feet', 'air')}])

# --- Weaving -----------------------------------------------------------------------------------
WV = 'weaving'
LEVELS = (0, 1, 2)
WEB = 'web'
add('wv_one', WV, 'Walk through one row of cobwebs two high.', [fill([-8, 100, 2], [8, 101, 2], WEB)], [0.5, 100, 0.5], [idle(5), go(45), idle(8)], levels=LEVELS)
add('wv_five', WV, 'Walk through five rows of cobwebs.', [fill([-8, 100, 2], [8, 101, 6], WEB)], [0.5, 100, 0.5], [idle(5), go(90), idle(8)], levels=LEVELS)
add('wv_sprint', WV, 'Sprint into five rows of cobwebs.', [fill([-8, 100, 2], [8, 101, 6], WEB)], [0.5, 100, 0.5], [idle(5), go(80, sprint=True), idle(8)], levels=LEVELS)
add('wv_sprint_jump', WV, 'Sprint-jump into cobwebs three high.', [fill([-8, 100, 3], [8, 102, 6], WEB)], [0.5, 100, 0.5], [idle(5), go(70, sprint=True, jump=True), idle(8)], levels=LEVELS)
add('wv_sneak', WV, 'Sneak in cobwebs.', [fill([-8, 100, 0], [8, 101, 9], WEB)], [0.5, 100, 0.5], [idle(5), go(40, sneak=True), idle(8)], levels=(0, 1))
add('wv_fall', WV, 'Fall from 8 up into a column of cobwebs four high.', [fill([-1, 100, -1], [1, 103, 1], WEB)], [0.5, 112, 0.5], [idle(90)], levels=LEVELS)
add('wv_fall_one', WV, 'Fall through a single layer of cobwebs in the air.', [fill([-1, 104, -1], [1, 104, 1], WEB)], [0.5, 110, 0.5], [idle(80)], levels=LEVELS)
add('wv_jump', WV, 'Jump inside a cobweb.', [fill([0, 100, 0], [0, 102, 0], WEB)], [0.5, 100, 0.5], [idle(5), {'ticks': 35, 'jump': True}, idle(15)], levels=LEVELS)
add('wv_speed', WV, 'Walk through cobwebs under Speed II.', [fill([-8, 100, 2], [8, 101, 6], WEB)], [0.5, 100, 0.5], [idle(5), go(60), idle(8)], effects=[('speed', 1)], levels=(0, 1))
add('wv_slow_falling', WV, 'Fall into cobwebs under Slow Falling.', [fill([-1, 100, -1], [1, 102, 1], WEB)], [0.5, 106, 0.5], [idle(90)], effects=[('slow_falling', 0)], levels=(0, 1))
add('wv_bush', WV, 'Walk through sweet berry bushes.', [fill([-8, 99, 2], [8, 99, 6], 'grass_block'), fill([-8, 100, 2], [8, 100, 6], 'sweet_berry_bush', growth=0)], [0.5, 100, 0.5],
    [idle(5), go(50), idle(8)], levels=(0, 1))
add('wv_powder_snow', WV, 'Walk through powder snow.', [fill([-8, 100, 2], [8, 101, 5], 'powder_snow')], [0.5, 100, 0.5], [idle(5), go(40), idle(8)], levels=(0, 1))

names = [s['name'] for s in SCENARIOS]
assert len(names) == len(set(names)), sorted(n for n in names if names.count(n) > 1)
lines = ',\n'.join('  ' + json.dumps(s) for s in SCENARIOS)
(HERE / 'corpus-gear.json').write_text(f'{{\n "scenarios": [\n{lines}\n ]\n}}\n', encoding='utf-8', newline='\n')
print(len(names), 'scenarios,', sum(seg['ticks'] for s in SCENARIOS for seg in s['inputs']), 'inputs')
