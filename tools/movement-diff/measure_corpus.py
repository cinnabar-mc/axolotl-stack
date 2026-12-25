"""Write `corpus-measure.json`: the scenarios that measure what unastar's movement still guessed.

    python tools/movement-diff/measure_corpus.py

Each family answers one question about BDS 1.26.51
(docs/research/player-movement-measurements-bds-1.26.51.md has the answers). The corpus is played
like `corpus.json` (`bds_run.py --corpus tools/movement-diff/corpus-measure.json`), but kept apart
from it: unastar is not expected to match these scenarios yet.
"""

from __future__ import annotations

import json
from pathlib import Path

OUT = Path(__file__).resolve().parent / 'corpus-measure.json'
SCENARIOS: list[dict] = []


def fill(lo, hi, name, layer=0, **states) -> dict:
    block = {'name': f'minecraft:{name}'}
    if states:
        block['states'] = {k.replace('__', ':'): v for k, v in states.items()}
    out = {'from': list(lo), 'to': list(hi), 'block': block}
    return out | ({'layer': layer} if layer else {})


def one(pos, name, **states) -> dict:
    return fill(pos, pos, name, **states)


FLOOR = fill([-8, 99, -8], [8, 99, 40], 'stone')
TOP_SLAB = {'minecraft__vertical_half': 'top'}


def add(name, description, world, feet, inputs, formed=(), events=(), effects=(), yaw=None, pitch=None, **extra):
    start: dict = {'feet': feet}
    if yaw is not None:
        start['yaw'] = yaw
    if pitch is not None:
        start['pitch'] = pitch
    if effects:
        start['effects'] = [{'effect': e, 'amplifier': a} for e, a in effects]
    scenario = {'name': name, 'description': description, 'world': [FLOOR, *world], 'start': start,
                'inputs': inputs}
    if formed:
        scenario['formed'] = list(formed)
    if events:
        scenario['events'] = list(events)
    SCENARIOS.append(scenario | {k: v for k, v in extra.items() if v is not None})


def idle(ticks, **keys) -> dict:
    return {'ticks': ticks, **keys}


def pool(deep, long=27, wide=3):
    """Water `deep` blocks deep from y 100, z 3 on, walled with glass."""
    return [fill([-wide - 1, 100, 2], [wide + 1, 99 + deep, 3 + long], 'glass'),
            fill([-wide, 100, 3], [wide, 99 + deep, 2 + long], 'water')]


# --- 0: diagonal sprints -----------------------------------------------------------------------
# Three vectors carry an input's keys: the move vector, the analog and the raw one. All as (strafe, forward).

N = 0.70710677


def keys(ticks, move, analog=None, raw=None, **more) -> dict:
    segment = {'ticks': ticks, 'forward': move[1], 'strafe': move[0]} | more
    if analog is not None and tuple(analog) != tuple(move):
        segment['analog'] = list(analog)
    if raw is not None and tuple(raw) != tuple(move):
        segment['raw'] = list(raw)
    return segment


AHEAD = (0, 1)
# Whose sprint it is: the client claims it (StartSprinting with the key), or only holds the key.
CLAIMS = {'claimed': 'keys', 'key_only': 'held'}
VECTORS = {
    'a_norm': ((N, N), (N, N), (N, N)),
    'b_raw_full': ((N, N), (N, N), (1, 1)),
    'b_analog_raw_full': ((N, N), (1, 1), (1, 1)),
    'c_full': ((1, 1), (1, 1), (1, 1)),
    'no_analog': ((N, N), (0, 0), (1, 1)),
    'full_no_analog': ((1, 1), (0, 0), (1, 1)),
}
CORNER = [-7.5, 100, -7.5]
for tag, vectors in VECTORS.items():
    said = f'move {vectors[0]}, analog {vectors[1]}, raw {vectors[2]}'
    for claim, flags in CLAIMS.items():
        add(f'diagonal_{claim}_{tag}', f'Sprint key ({claim}), forward and left: {said}.', [], CORNER,
            [idle(8), keys(40, *vectors, sprint=True)], flags=flags)
    add(f'diagonal_turn_{tag}', f'Sprint straight, then add the left key: {said}.', [], CORNER,
        [idle(8), keys(12, AHEAD, sprint=True), keys(40, *vectors, sprint=True)], flags='keys')
    add(f'diagonal_walk_{tag}', f'Forward and left without the sprint key: {said}.', [], CORNER,
        [idle(8), keys(20, *vectors)], flags='held')
    add(f'diagonal_jump_{tag}', f'Sprint jumps, forward and left: {said}.', [], CORNER,
        [idle(8), keys(40, *vectors, sprint=True, jump=True)], flags='keys')
    add(f'diagonal_tap_{tag}', f'Tap forward and left twice, no sprint key: {said}.', [], CORNER,
        [idle(8), keys(3, *vectors), idle(3), keys(25, *vectors)], flags='held')
add('diagonal_tap_straight', 'Tap forward twice, no sprint key (the control of diagonal_tap_*).', [], CORNER,
    [idle(8), keys(3, AHEAD), idle(3), keys(25, AHEAD)], flags='held')
add('diagonal_right_a_norm', 'Sprint key, forward and right.', [], [7.5, 100, -7.5],
    [idle(8), keys(40, (-N, N), sprint=True)], flags='keys')

# One vector at a time: the forward part steps down while the others stay straight ahead. `keep` sprints
# straight again before each step, `start` stands still before each.
STARTS = [(0.9, 0.81, 0.8, 0.79999995, 0.79, 0.75), (0.70710677, 0.7071067, 0.7, 0.6, 0.3, 0.1)]
KEEPS = [(0.9, 0.8, 0.75, 0.71, 0.70710677, 0.7071067), (0.7070, 0.705, 0.7, 0.6, 0.3, 0.1)]
SWEEP = [-0.5, 100, -7.5]
# `move_no_analog`: the move vector alone with the analog one zero. A vector BDS does not read needs one sweep.
for which in ('move', 'analog', 'raw', 'all', 'move_no_analog'):
    for part in ((1,) if which in ('move', 'raw') else (0, 1)):
        def stepped(ticks, share):
            vectors = {v: ((0, share) if which in (v, 'all') else AHEAD) for v in ('move', 'analog', 'raw')}
            if which == 'move_no_analog':
                vectors = {'move': (0, share), 'analog': (0, 0), 'raw': (0, share)}
            return keys(ticks, vectors['move'], vectors['analog'], vectors['raw'], sprint=True)
        shares = STARTS[part]
        listed = ', '.join(map(str, shares))
        for claim, flags in CLAIMS.items():
            add(f'share_start_{claim}_{which}_{part}',
                f'Start a sprint ({claim}) with a forward part of {listed} in {which}, from rest each time.', [], SWEEP,
                [idle(8)] + [s for share in shares for s in (stepped(8, share), idle(12))], flags=flags)
        shares = KEEPS[part]
        listed = ', '.join(map(str, shares))
        add(f'share_keep_{which}_{part}', f'Keep a sprint with a forward part of {listed} in {which}.', [], SWEEP,
            [idle(8)] + [s for share in shares for s in (keys(8, AHEAD, sprint=True), stepped(8, share))], flags='keys')

# Only some of the vectors set, the others zero: which one moves the player, and which one sprints.
NONE = (0, 0)
for tag, vectors in {'move': (AHEAD, NONE, NONE), 'analog': (NONE, AHEAD, NONE), 'raw': (NONE, NONE, AHEAD),
                     'move_raw': (AHEAD, NONE, AHEAD), 'move_analog': (AHEAD, AHEAD, NONE)}.items():
    add(f'vector_only_{tag}', f'Forward with the sprint key in {tag.replace("_", " and ")} alone, the rest zero.', [], SWEEP,
        [idle(8), keys(20, *vectors, sprint=True)], flags='keys')
add('vector_analog_sideways', 'The move vector straight ahead, the analog one to the left: whole or axis by axis.', [], SWEEP,
    [idle(8), keys(20, AHEAD, (1, 0), AHEAD, sprint=True)], flags='keys')
add('vector_only_analog_claimed', 'Forward in the analog vector alone, the sprint claimed.', [], SWEEP,
    [idle(8), keys(20, NONE, AHEAD, NONE, sprint=True)], flags='keys',
    events=[{'after': 8, 'press': ['startsprinting', 'sprinting']}])



def pressed(name, description, vectors, *flags, claim=True):
    """Twenty inputs with input flags added to the ones the move vector gives."""
    events = [{'after': 8 + k, 'press': [*flags, *(['startsprinting', 'sprinting'] if claim and k == 0 else [])]}
              for k in range(20)]
    add(name, description, [], SWEEP, [idle(8), keys(20, *vectors, sprint=True)], flags='keys', events=events)


# With the analog vector zero: do the direction keys (input flags) move the player, or the move vector?
pressed('key_up_no_vector', 'The up key with every vector zero.', (NONE, NONE, NONE), 'up')
pressed('key_up_left_no_vector', 'The up and left keys with every vector zero.', (NONE, NONE, NONE), 'up', 'left', 'upleft')
pressed('key_up_down_no_analog', 'The move vector ahead with the up and the down key, the analog vector zero.',
        (AHEAD, NONE, NONE), 'down', claim=False)
pressed('key_left_no_analog', 'The move vector ahead with the up and the left key, the analog vector zero.',
        (AHEAD, NONE, NONE), 'left', 'upleft', claim=False)
pressed('key_left_with_analog', 'Every vector ahead, with the up and the left key.', (AHEAD, AHEAD, AHEAD), 'left', 'upleft',
        claim=False)
add('move_diagonal_no_analog_slant', 'The move vector (0.2, 1), the analog one zero: its direction, or the keys\'?', [], SWEEP,
    [idle(8), keys(20, (0.2, 1), NONE, NONE, sprint=True)], flags='keys')

# Which flag a sprint goes by, each sent without the other. The sprint key is pressed as a flag, so that no sprint flag
# comes from the client's keys: ahead, too little forward (which ends a sprint), and ahead again.
RESTART = [idle(8), keys(12, AHEAD), keys(8, (0, 0.6)), keys(12, AHEAD)]


def flagged(name, description, flags_at):
    add(name, description, [], SWEEP, RESTART, flags='keys',
        events=[{'after': k - 1, 'press': ['sprintdown', *flags_at(k)]} for k in range(9, 41)])


flagged('sprint_by_sprinting', 'A claimed sprint, the claim revoked with StopSprinting while forward is too small, and '
        'Sprinting sent all along: does it start again?',
        lambda k: [*(['startsprinting'] if k == 9 else []), *(['stopsprinting'] if k == 21 else []), 'sprinting'])
flagged('sprint_by_claim', 'A sprint claimed once with StartSprinting, never revoked, and Sprinting never sent: does it '
        'start, and start again?', lambda k: ['startsprinting'] if k == 9 else [])
flagged('sprint_never_claimed', 'Sprinting sent from rest with no StartSprinting at all.', lambda k: ['sprinting'])

# With a sideways part too: whether the forward part counts before or after a long vector is scaled to 1.
SLANTS = ((1, 0.95), (1, 0.8), (1, 0.75), (0.5, 0.8), (0.5, 0.75), (0.2, 0.70710677))
for claim, flags in CLAIMS.items():
    add(f'share_start_{claim}_slant', f'Start a sprint ({claim}) with (strafe, forward) {SLANTS} in every vector.', [],
        [-7.5, 100, -7.5], [idle(8)] + [s for slant in SLANTS for s in (keys(8, slant, sprint=True), idle(12))], flags=flags)
add('share_keep_slant', f'Keep a sprint with (strafe, forward) {SLANTS} in every vector.', [], [-7.5, 100, -7.5],
    [idle(8)] + [s for slant in SLANTS for s in (keys(6, AHEAD, sprint=True), keys(7, slant, sprint=True))], flags='keys')
for part, shares in enumerate(((0.8, 0.75, 0.70710677), (0.7071067, 0.7, 0.5))):
    add(f'share_tap_{part}', f'Double taps with a forward part of {", ".join(map(str, shares))}, no sprint key.', [], SWEEP,
        [idle(8)] + [s for share in shares for s in (keys(3, (0, share)), idle(3), keys(12, (0, share)), idle(14))],
        flags='held')
add('share_swim_keep', 'Keep a sprinting swim with a smaller and smaller forward part.', pool(8, long=30, wide=3),
    [0.5, 103, 3.5], [idle(5)] + [s for share in (0.8, 0.70710677, 0.7071067, 0.7, 0.5)
                                   for s in (keys(8, AHEAD, sprint=True, pitch=0), keys(8, (0, share), sprint=True))],
    flags='keys')
add('share_jump_keep', 'Keep a sprint over jumps with a smaller and smaller forward part.', [], SWEEP,
    [idle(8)] + [s for share in (0.8, 0.70710677, 0.7071067, 0.7) for s in
                 (keys(8, AHEAD, sprint=True), keys(14, (0, share), sprint=True, jump=True))], flags='keys')


# --- 1, 2: bubble columns ---------------------------------------------------------------------

def columns(cells, high, lid=None):
    """Columns from y 101 to `high` over `cells` ((x, z, base)...), glass round them all."""
    xs, zs = [c[0] for c in cells], [c[1] for c in cells]
    world = [fill([min(xs) - 1, 100, min(zs) - 1], [max(xs) + 1, high + (1 if lid else 0), max(zs) + 1], 'glass')]
    if lid:
        world.append(fill([min(xs), high + 1, min(zs)], [max(xs), high + 1, max(zs)], 'air'))
        world.append(lid)
    formed = []
    for x, z, base in cells:
        world.append(fill([x, 101, z], [x, high, z], 'water'))
    for x, z, base in cells:
        world.append(one([x, 100, z], base))
        formed += [fill([x, 101, z], [x, high, z], 'bubble_column', drag_down=base == 'magma'),
                   fill([x, 101, z], [x, high, z], 'flowing_water', layer=1)]
    return world, formed


UP, DOWN = 'soul_sand', 'magma'
TALL = 140


def column(name, description, cells, high, feet, inputs, lid=None):
    world, formed = columns(cells, high, lid)
    top = max(high + 1, int(feet[1]) + 1)
    add(name, description, world, feet, inputs, formed, top=top if top > 120 else None,
        settle=60 if high > 120 else None)


UP_ONE, DOWN_ONE = [(0, 2, UP)], [(0, 2, DOWN)]
column('column_up_40', 'Ride an upward column 40 blocks tall from its bottom, out of its top and back.',
       UP_ONE, TALL, [0.5, 101, 2.5], [idle(160)])
column('column_up_40_jump', 'The same with the jump key held.', UP_ONE, TALL, [0.5, 101, 2.5],
       [idle(5), idle(75, jump=True)])
column('column_up_40_sneak', 'The same with the sneak key held.', UP_ONE, TALL, [0.5, 101, 2.5],
       [idle(5), idle(75, sneak=True)])
column('column_down_40', 'Sink from the top of a downward column 40 blocks tall to its bottom.',
       DOWN_ONE, TALL, [0.5, 139.9, 2.5], [idle(150)])
column('column_down_40_jump', 'Hold the jump key in a downward column.', DOWN_ONE, TALL, [0.5, 120.5, 2.5],
       [idle(5), idle(60, jump=True)])
column('column_down_40_sneak', 'Hold the sneak key in a downward column.', DOWN_ONE, TALL, [0.5, 139.9, 2.5],
       [idle(5), idle(60, sneak=True)])
for height in (3, 7.3, 12, 20):
    tag = str(height).replace('.', '_')
    column(f'column_up_fall_{tag}', f'Fall {height} blocks into an upward column 8 tall.',
           UP_ONE, 108, [0.5, 109 + height, 2.5], [idle(70)])
    column(f'column_down_fall_{tag}', f'Fall {height} blocks into a downward column 8 tall.',
           DOWN_ONE, 108, [0.5, 109 + height, 2.5], [idle(60)])

column('columns_two_up', 'Overlap two upward columns side by side.', [(0, 2, UP), (1, 2, UP)], 116,
       [1.01, 101, 2.5], [idle(60)])
column('columns_two_down', 'Overlap two downward columns side by side.', [(0, 2, DOWN), (1, 2, DOWN)], 116,
       [1.01, 115.5, 2.5], [idle(70)])
column('columns_up_and_down', 'Overlap an upward (x 0) and a downward column (x 1).', [(0, 2, UP), (1, 2, DOWN)],
       116, [1.01, 108.5, 2.5], [idle(50)])
column('columns_four_up', 'Overlap four upward columns.',
       [(0, 2, UP), (1, 2, UP), (0, 3, UP), (1, 3, UP)], 116, [1.01, 101, 3.01], [idle(50)])
column('columns_four_down', 'Overlap four downward columns.',
       [(0, 2, DOWN), (1, 2, DOWN), (0, 3, DOWN), (1, 3, DOWN)], 116, [1.01, 115.5, 3.01], [idle(60)])

LIDS = {
    'stone': one([0, 109, 2], 'stone'),
    'slab_bottom': one([0, 109, 2], 'smooth_stone_slab'),
    'slab_top': one([0, 109, 2], 'smooth_stone_slab', **TOP_SLAB),
    'trapdoor_shut_low': one([0, 109, 2], 'trapdoor'),
    'trapdoor_shut_high': one([0, 109, 2], 'trapdoor', upside_down_bit=True),
    'trapdoor_open': one([0, 109, 2], 'trapdoor', open_bit=True),
}
for lid, block in LIDS.items():
    column(f'column_up_under_{lid}', f'Ride an upward column 8 tall with a {lid.replace("_", " ")} over it.',
           UP_ONE, 108, [0.5, 103, 2.5], [idle(40)], lid=block)
column('column_down_under_stone', 'Sink in a downward column 8 tall with stone over it.', DOWN_ONE, 108,
       [0.5, 107.1, 2.5], [idle(30)], lid=LIDS['stone'])
column('column_down_under_trapdoor_open_fall', 'Fall 7.3 blocks through an open trapdoor into a downward column.',
       DOWN_ONE, 108, [0.5, 116.3, 2.5], [idle(50)], lid=LIDS['trapdoor_open'])


def launch(name, description, high, drop):
    """Fall onto slime beside a column of `high` blocks, overlapping its cell: the bounce goes up through it."""
    above = 101 + high
    world = [fill([-1, 100, 1], [2, 100, 3], 'stone'), fill([-1, 101, 1], [0, above - 1, 3], 'glass'),
             fill([2, 101, 2], [2, above - 1, 2], 'glass'),
             fill([1, 101, 2], [1, above - 1, 2], 'trapdoor', open_bit=True, direction=1),
             one([1, 100, 2], 'slime'), fill([0, 101, 2], [0, above - 1, 2], 'water'), one([0, 100, 2], UP)]
    formed = [fill([0, 101, 2], [0, above - 1, 2], 'bubble_column', drag_down=False),
              fill([0, 101, 2], [0, above - 1, 2], 'flowing_water', layer=1)]
    add(name, description, world, [1.2, 101 + drop, 2.5], [idle(70)], formed, top=180)


LAUNCHES = [('launch_top', 1, 55.0), ('launch_deep', 2, 55.0)]
for name, high, drop in LAUNCHES:
    launch(f'column_{name}', f'Bounce off slime {drop} blocks down, up through a column of {high} beside it.', high, drop)


# --- 3: swimmers holding jump or sneak ---------------------------------------------------------

SWIM = {'forward': 1, 'sprint': True}
for pitch in (-75, -45, -20, 0, 20, 45, 75):
    tag = f'm{-pitch}' if pitch < 0 else str(pitch)
    feet = [0.5, 101 if pitch < 0 else 117 if pitch > 0 else 104, 3.5]
    for key in ('jump', 'sneak'):
        if key == 'sneak' and pitch in (-20, 20):
            continue
        add(f'swim_{key}_p{tag}', f'Swim at pitch {pitch}, then hold {key} for 25 inputs, then let go.', pool(20), feet,
            [idle(5), idle(20, **SWIM, pitch=pitch), idle(25, **SWIM, **{key: True}), idle(10, **SWIM)])
for tag, vectors in VECTORS.items():
    add(f'diagonal_swim_{tag}', f'Swim forward and left from the start: move, analog, raw {vectors}.', pool(8, long=30, wide=7),
        [-5.5, 103, 3.5], [idle(5), keys(35, *vectors, sprint=True, pitch=0)], flags='keys')
    add(f'diagonal_swim_turn_{tag}', f'Swim straight, then add the left key: move, analog, raw {vectors}.',
        pool(8, long=30, wide=7), [-5.5, 103, 3.5],
        [idle(5), keys(12, AHEAD, sprint=True, pitch=0), keys(35, *vectors, sprint=True)], flags='keys')
add('water_jump_held', 'Hold the jump key in deep water without swimming.', pool(20), [0.5, 101, 3.5],
    [idle(5), idle(35, jump=True), idle(10)])
add('water_sneak_held', 'Hold the sneak key in deep water without swimming.', pool(20), [0.5, 117, 3.5],
    [idle(5), idle(35, sneak=True), idle(10)])


# --- 4: currents beside a dry cell -------------------------------------------------------------

def channel(cell_z, side, below, trench=()):
    """A one-wide channel, source at z 5 to depth 7 at z 12, with an opening at x 1, z `cell_z`."""
    world = [fill([-8, 98, -8], [8, 98, 40], 'stone'),
             fill([-1, 100, 4], [2, 101, 13], 'glass'), fill([0, 100, 5], [0, 101, 12], 'air'),
             fill([1, 100, cell_z], [1, 101, cell_z], 'air')]
    world += list(trench)
    if side:
        world.append(side)
    if below:
        world.append(below)
    for depth in range(8):
        world.append(one([0, 100, 5 + depth], 'water', **({'liquid_depth': depth} if depth else {})))
    return world


def drop(name, description, cell_z, side=None, below=None, trench=()):
    add(f'current_drop_{name}', description, channel(cell_z, side, below, trench), [0.5, 100, cell_z + 0.5], [idle(30)])


POOL_12, POOL_8 = one([1, 99, 12], 'water'), one([1, 99, 8], 'water')
SIGN = one([1, 100, 8], 'wall_sign', facing_direction=4)
drop('air', "Stand in a channel's last water beside an air cell with a source under it.", 12, below=POOL_12)
drop('air_dry', 'The same with stone under the air cell.', 12)
drop('air_flowing', 'The same with water of depth 3 under the air cell.', 12, trench=[
    fill([1, 99, 12], [4, 99, 12], 'air'), *(one([4 - d, 99, 12], 'water', **({'liquid_depth': d} if d else {}))
                                             for d in range(4))])
drop('sign', 'Water of depth 3 beside a sign with a source under it.', 8, SIGN, POOL_8)
drop('sign_dry', 'Water of depth 3 beside a sign with stone under it.', 8, SIGN)
drop('sign_last', "A sign with a source under it beside the channel's last water (depth 7), as the air cell of "
     'current_drop_air.', 12, one([1, 100, 12], 'wall_sign', facing_direction=4), POOL_12)
drop('gate_last', "An open fence gate with a source under it beside the channel's last water.", 12,
     one([1, 100, 12], 'fence_gate', open_bit=True), POOL_12)
drop('gate', 'Water of depth 3 beside an open fence gate with a source under it.', 8,
     one([1, 100, 8], 'fence_gate', open_bit=True), POOL_8)
drop('trapdoor', 'Water of depth 3 beside an open trapdoor with a source under it.', 8,
     one([1, 100, 8], 'trapdoor', open_bit=True, direction=1), POOL_8)


# --- 5: hold at the surface, or stop swimming ----------------------------------------------------

# Swims that come up to the surface of a pool 2 deep at a known speed (worked out in f32 from the swimmer's steering,
# which the committed swims confirm): steady looks a quarter degree apart, then looks changed just before the edge, so
# that speed and pitch say different things.
EDGES = [
    # ((inputs, pitch)...) up to the edge, inputs diving, dive pitch, speed there
    (((17, -30.0),), 8, 20, 0.096008),
    (((16, -30.75),), 8, 20, 0.097911),
    (((16, -31.0),), 8, 20, 0.098636),
    (((16, -31.25),), 8, 20, 0.099344),
    (((16, -31.5),), 8, 20, 0.100065),
    (((16, -31.75),), 8, 20, 0.100768),
    (((16, -32.0),), 8, 20, 0.101486),
    (((16, -32.25),), 8, 20, 0.102186),
    (((16, -32.5),), 8, 20, 0.102899),
    (((15, -33.5),), 8, 20, 0.105333),
    (((15, -33.75),), 8, 20, 0.106034),
    (((15, -34.0),), 8, 20, 0.106718),
    (((15, -34.25),), 8, 20, 0.107415),
    (((15, -34.5),), 8, 20, 0.108094),
    (((15, -34.75),), 8, 20, 0.108787),
    (((15, -35.0),), 8, 20, 0.109462),
    (((9, -60), (2, -20)), 8, 20, 0.116251),
    (((6, -60), (7, -25)), 8, 20, 0.089344),
    (((8, -60), (4, -25)), 8, 20, 0.103757),
    (((7, -75), (4, -25)), 8, 20, 0.107293),
    (((21, -20), (1, -60)), 8, 20, 0.091211),
    (((18, -25), (1, -60)), 8, 20, 0.102714),
    (((20, -20), (2, -60)), 8, 20, 0.110128),
    (((16, -25), (2, -60)), 8, 20, 0.118598),
    (((18, -25), (1, -75)), 8, 20, 0.10751),
    (((20, -20), (2, -75)), 8, 20, 0.118531),
]
for rise, lead, dive, speed in EDGES:
    tag = '_'.join(f'p{str(-p).replace(".", "_").removesuffix("_0")}x{n}' if len(rise) > 1
                   else f'p{str(-p).replace(".", "_").removesuffix("_0")}' for n, p in rise)
    look = [idle(n + (12 if k == len(rise) - 1 else 0), **SWIM, pitch=p) for k, (n, p) in enumerate(rise)]
    add(f'surface_edge_{tag}', f'Reach the surface rising {speed} an input, looking {-rise[-1][1]} up.', pool(2, long=16),
        [0.5, 100, 3.5], [idle(5), idle(lead, **SWIM, pitch=dive), *look])

# One look changed for an input or two around the edge, and steady looks a tenth of a degree apart: which input's look decides.
# (name, start height, inputs diving, dive pitch, ((inputs, pitch)...) up to the edge, pitch at the edge, pitch after it)
PULSES = [
    ('b20_p60_at0', 100.0, 8, 20, ((23, -20),), -60, -20),
    ('b20_p60_at1', 100.1, 2, 5, ((22, -20), (1, -60)), -20, -20),
    ('b20_p60_at2', 100.0, 8, 20, ((20, -20), (1, -60), (1, -20)), -20, -20),
    ('b20_p60_at3', 100.0, 8, 20, ((19, -20), (1, -60), (2, -20)), -20, -20),
    ('b20_p60_at12', 100.0, 8, 20, ((20, -20), (2, -60)), -20, -20),
    ('b20_p60_at23', 100.1, 2, 5, ((19, -20), (2, -60), (1, -20)), -20, -20),
    ('b40_p20_at0', 100.1, 2, 5, ((14, -40),), -20, -40),
    ('b40_p20_at1', 100.1, 2, 5, ((13, -40), (1, -20)), -40, -40),
    ('b40_p20_at2', 100.1, 2, 5, ((12, -40), (1, -20), (1, -40)), -40, -40),
    ('b40_p20_at3', 100.0, 8, 20, ((11, -40), (1, -20), (2, -40)), -40, -40),
    ('b40_p20_at12', 100.0, 8, 20, ((12, -40), (2, -20)), -40, -40),
    ('b40_p20_at23', 100.0, 8, 20, ((11, -40), (2, -20), (1, -40)), -40, -40),
    ('s326', 100.1, 2, 5, ((16, -32.6),), -32.6, -32.6),
    ('s327', 100.1, 2, 5, ((16, -32.7),), -32.7, -32.7),
    ('s328', 100.1, 2, 5, ((16, -32.8),), -32.8, -32.8),
    ('s329', 100.1, 2, 5, ((16, -32.9),), -32.9, -32.9),
    ('s330', 100.1, 2, 5, ((16, -33.0),), -33.0, -33.0),
    ('s331', 100.1, 2, 5, ((16, -33.1),), -33.1, -33.1),
    ('s332', 100.1, 2, 5, ((16, -33.2),), -33.2, -33.2),
    ('s333', 100.1, 2, 10, ((16, -33.3),), -33.3, -33.3),
    ('s334', 100.1, 2, 10, ((16, -33.4),), -33.4, -33.4),
    ('s3271', 100.1, 2, 5, ((16, -32.71),), -32.71, -32.71),
    ('s3272', 100.1, 2, 5, ((16, -32.72),), -32.72, -32.72),
    ('s3273', 100.1, 2, 5, ((16, -32.73),), -32.73, -32.73),
    ('s3274', 100.1, 2, 5, ((16, -32.74),), -32.74, -32.74),
    ('s3275', 100.1, 2, 5, ((16, -32.75),), -32.75, -32.75),
    ('s3276', 100.1, 2, 5, ((16, -32.76),), -32.76, -32.76),
    ('s3277', 100.1, 2, 5, ((16, -32.77),), -32.77, -32.77),
    ('s3278', 100.1, 2, 5, ((16, -32.78),), -32.78, -32.78),
    ('s3279', 100.1, 2, 5, ((16, -32.79),), -32.79, -32.79),
]
for tag, height, lead, dive, rise, edge, after in PULSES:
    said = f'looking steadily {-edge} up' if tag[0] == 's' else \
        f'looking {tag[1:3]} up but {tag[5:7]} up {" and ".join(tag[10:])} inputs before the edge'
    add(f'surface_look_{tag}', f'Reach the surface {said}.', pool(2, long=16), [0.5, height, 3.5],
        [idle(5), idle(lead, **SWIM, pitch=dive), *(idle(n, **SWIM, pitch=p) for n, p in rise),
         idle(1, **SWIM, pitch=edge), idle(12, **SWIM, pitch=after)])

HOLD = [idle(5), idle(16, **SWIM, pitch=30), idle(30, **SWIM, pitch=-30)]
for pitch in (0, -10, 45, 30, 75, -80, -90):
    tag = f'm{-pitch}' if pitch < 0 else str(pitch)
    add(f'surface_hold_then_p{tag}', f'Hold at the surface looking 30 up, then look to pitch {pitch}.', pool(2, long=20),
        [0.5, 100, 3.5], [*HOLD, idle(25, **SWIM, pitch=pitch)])
add('surface_hold_then_jump', 'Hold at the surface, then hold the jump key.', pool(2, long=20), [0.5, 100, 3.5],
    [*HOLD, idle(20, **SWIM, jump=True)])
for deep in (3, 4):
    for pitch in (-70, 0, 30):
        tag = f'm{-pitch}' if pitch < 0 else str(pitch)
        add(f'surface_breach_d{deep}_then_p{tag}',
            f'Break the surface of a pool {deep} deep looking 70 up, then 40 inputs at pitch {pitch}, keys held throughout.',
            pool(deep, long=30), [0.5, 100, 3.5],
            [idle(5), idle(20, **SWIM, pitch=30), idle(25, **SWIM, pitch=-70), idle(40, **SWIM, pitch=pitch)])

# A swimmer held at the surface and knocked about: rising hits in one tick push 0.4 on top of half the last push, so
# the sideways part nears 0.8 while the lift stays 0.4. The velocity is what BDS sent (`SetActorMotion`).
KNOCKED = {'after': 44, 'velocity': [0.7119548, 0.4, -0.33385515]}
hits = [{'after': 45, 'command': f'/damage @s {n} entity_attack entity MoveViewer'} for n in range(1, 7)]
add('surface_hold_knocked', 'Hold at the surface, knocked up 0.4 and sideways nearly 0.8.', pool(3, long=20, wide=6),
    [0.5, 101, 3.5], [idle(5), idle(16, **SWIM, pitch=30), idle(60, **SWIM, pitch=-30)],
    events=[*hits, KNOCKED], effects=[('absorption', 3)])


# BDS holds absorption at 16, so 36 is the most a fall may cost. Healed on the first input: an earlier fall's damage
# would blur this one's (played with `--no-regeneration`).
HEAL = [{'after': 1, 'command': '/effect @s instant_health 1 10 true'}]


# --- 6: falls onto beds, slime, hay, honey ---------------------------------------------------------

def fall(block, height, ticks):
    top = {'bed': 100.5625}.get(block, 101.0)
    tag = str(height).replace('.', '_')
    if block == 'bed':
        world = [one([0, 100, 1], 'bed')]
        formed = [one([0, 100, 0], 'bed'), one([0, 100, 1], 'bed', head_piece_bit=True)]
    else:
        world, formed = [one([0, 100, 1], {'hay': 'hay_block', 'honey': 'honey_block'}.get(block, block))], []
    high = int(top + height) + 5
    add(f'fall_{block}_{tag}', f'Fall {height} blocks onto {block}.', world, [0.5, top + height, 1.5], [idle(ticks)], formed,
        effects=[('absorption', 3)], events=HEAL, top=high if high > 120 else None)


for height, ticks in ((3, 30), (5, 40), (8, 50), (10, 60), (12, 65), (15, 70), (20, 80), (25, 90), (30, 95), (40, 110),
                      (50, 120), (60, 130)):
    fall('bed', height, ticks)
for block, sizes in (('slime', ((10, 45), (30, 80), (60, 110))), ('hay', ((10, 25), (30, 40), (60, 55))),
                     ('honey', ((10, 25), (30, 40), (60, 55))), ('stone', ((10, 25), (20, 35), (30, 40)))):
    for height, ticks in sizes:
        fall(block, height, ticks)


# The fastest slime landings, slow falling, and landings across two blocks.
for height, ticks in ((19, 60), (25, 70), (40, 90)):
    add(f'fall_slime_floor_{height}', f'Fall {height} blocks onto a slime floor.', [fill([-2, 100, -1], [2, 100, 3], 'slime')],
        [0.5, 101 + height, 1.5], [idle(ticks)], effects=[('absorption', 3)], events=HEAL, top=101 + height + 5)
for deep in (1, 2):
    add(f'fall_slime_under_water_{deep}', f'Fall 20 blocks onto slime under {deep} of water.',
        [fill([-1, 100, 0], [1, 100 + deep, 2], 'glass'), one([0, 100, 1], 'slime'),
         fill([0, 101, 1], [0, 100 + deep, 1], 'water')], [0.5, 121, 1.5], [idle(50)], effects=[('absorption', 3)],
        events=HEAL, top=126)
BED = [one([0, 100, 1], 'bed')]
BED_FORMED = [one([0, 100, 0], 'bed'), one([0, 100, 1], 'bed', head_piece_bit=True)]
for height, ticks in ((5, 60), (15, 110)):
    add(f'slow_fall_slime_{height}', f'Fall {height} blocks onto slime under Slow Falling.', [one([0, 100, 1], 'slime')],
        [0.5, 101 + height, 1.5], [idle(ticks)], effects=[('slow_falling', 0)])
    add(f'slow_fall_bed_{height}', f'Fall {height} blocks onto a bed under Slow Falling.', BED,
        [0.5, 100.5625 + height, 1.5], [idle(ticks)], BED_FORMED, effects=[('slow_falling', 0)])
for side, x in (('on', 0.9), ('off', 1.1)):
    add(f'mixed_slime_stone_{side}', f'Fall 5 blocks onto slime beside stone, the centre 0.1 {side} the slime.',
        [one([0, 100, 1], 'slime'), one([1, 100, 1], 'stone')], [x, 106, 1.5], [idle(35)], effects=[('absorption', 3)], events=HEAL)
    add(f'mixed_bed_stonecutter_{side}', f'Fall 5 blocks onto a bed beside a stonecutter (as high), the centre 0.1 {side} the bed.',
        [*BED, one([1, 100, 1], 'stonecutter_block')], [x, 105.5625, 1.5], [idle(35)], BED_FORMED,
        effects=[('absorption', 3)], events=HEAL)


# --- 7: crawling and swimming under a low ceiling ----------------------------------------------------

def tunnel(z0, z1):
    """A dry tunnel one block high along x 0."""
    return [fill([-1, 100, z0], [1, 101, z1], 'stone'), fill([0, 100, z0], [0, 100, z1], 'air')]


WALK = {'forward': 1}
add('crawl_idle', 'Teleported into a tunnel one block high: nothing pressed.', tunnel(4, 12), [0.5, 100, 6.5], [idle(30)])
add('crawl_walk_out', 'Walk out of a tunnel one block high.', tunnel(4, 12), [0.5, 100, 11.2], [idle(8), idle(50, **WALK), idle(5)])
add('crawl_sprint_out', 'The same with the sprint key.', tunnel(4, 12), [0.5, 100, 11.2],
    [idle(8), idle(50, **SWIM), idle(5)])
add('crawl_sneak_out', 'The same with the sneak key.', tunnel(4, 12), [0.5, 100, 11.2],
    [idle(8), idle(60, **WALK, sneak=True), idle(5)])
add('crawl_jump', 'Jump in and out of a tunnel one block high.', tunnel(4, 12), [0.5, 100, 11.2],
    [idle(8), idle(10, jump=True), idle(50, **WALK, jump=True)])
add('crawl_exit_slow', 'Creep out of a tunnel with a tenth of the forward key: when the player stands up.',
    tunnel(4, 12), [0.5, 100, 13.2], [idle(8), idle(40, forward=0.1), idle(5)])
add('crawl_walk_in', 'Walk standing against a tunnel one block high: no crawl without a reason.', tunnel(6, 12),
    [0.5, 100, 4.5], [idle(5), idle(20, **WALK), idle(3)])
add('crawl_under_slab', 'Crawl from under a ceiling of 1 to one of 1.5, then out.',
    [fill([-1, 100, 4], [1, 101, 11], 'stone'), fill([0, 100, 4], [0, 100, 11], 'air'),
     fill([0, 101, 8], [0, 101, 11], 'smooth_stone_slab', **TOP_SLAB)],
    [0.5, 100, 7.2], [idle(8), idle(90, **WALK), idle(5)])
add('crawl_block_overhead', 'A block set at eye height over a standing player, and taken away.', [], [0.5, 100, 2.5],
    [idle(45)], events=[{'after': 8, 'command': '/setblock 0 101 2 stone'}, {'after': 28, 'command': '/setblock 0 101 2 air'}])
add('crawl_claimed_in_the_open', "A client's StartCrawling with nothing overhead, then StopCrawling.", [],
    [0.5, 100, 2.5], [idle(8), idle(32, **WALK)],
    events=[{'after': 12, 'press': ['startcrawling']}, {'after': 28, 'press': ['stopcrawling']}])

FLOODED = [fill([-2, 100, 1], [2, 103, 19], 'glass'), fill([-1, 100, 2], [1, 102, 5], 'water'),
           fill([-1, 100, 6], [1, 102, 12], 'stone'), fill([0, 100, 6], [0, 100, 12], 'water'),
           fill([-1, 100, 13], [1, 102, 18], 'water'), fill([-1, 103, 2], [1, 103, 18], 'air')]
add('tunnel_swim_through', 'Swim through a flooded tunnel one block high.', FLOODED, [0.5, 100, 2.5],
    [idle(5), idle(60, **SWIM), idle(10)])
add('tunnel_swim_sprint_let_go', 'Let go of the sprint key inside the tunnel and go on forward.', FLOODED, [0.5, 100, 2.5],
    [idle(5), idle(24, **SWIM), idle(80, **WALK), idle(5)])
add('tunnel_swim_keys_let_go', 'Let go of every key inside the tunnel, then walk on.', FLOODED, [0.5, 100, 2.5],
    [idle(5), idle(42, **SWIM), idle(20), idle(70, **WALK)])


# --- 8: what else the parity row trusts or names -------------------------------------------------------

# Placed as it stands: a source set by a command does not flow until something wakes it.
SHAFT = [fill([-1, 100, 1], [1, 112, 3], 'glass'), one([0, 112, 2], 'water'),
         fill([0, 100, 2], [0, 111, 2], 'water', liquid_depth=8)]
add('falling_water_sink', 'Sink in a shaft of falling water.', SHAFT, [0.5, 108, 2.5], [idle(60)])
add('falling_water_jump', 'Hold the jump key in a shaft of falling water.', SHAFT, [0.5, 100, 2.5],
    [idle(5), idle(45, jump=True)])
add('falling_water_open', 'Sink in falling water with no wall beside it but at its top and foot.',
    [fill([-1, 100, 1], [1, 100, 3], 'glass'), fill([-1, 112, 1], [1, 112, 3], 'glass'), one([0, 112, 2], 'water'),
     fill([0, 100, 2], [0, 111, 2], 'water', liquid_depth=8)],
    [0.5, 110, 2.5], [idle(50)])
LAVA = [fill([-1, 100, 4], [1, 101, 9], 'glass'), fill([0, 100, 5], [0, 101, 8], 'air'), one([0, 100, 5], 'lava'),
        *(one([0, 100, 5 + d], 'lava', liquid_depth=2 * d) for d in (1, 2, 3))]
add('lava_current_stand', 'Stand in flowing lava.', LAVA, [0.5, 100, 6.5], [idle(40)], effects=[('fire_resistance', 0)])
for pitch in (120, -120):
    tag = f'm{-pitch}' if pitch < 0 else str(pitch)
    add(f'pitch_{tag}_swim', f'Swim, then send a pitch of {pitch}.', pool(20), [0.5, 110, 3.5],
        [idle(5), idle(20, **SWIM, pitch=0), idle(20, **SWIM, pitch=pitch)])


def main() -> None:
    names = [s['name'] for s in SCENARIOS]
    assert len(names) == len(set(names)), 'a name is used twice'
    lines = ',\n'.join(json.dumps(s) for s in SCENARIOS)
    OUT.write_text('{"scenarios": [\n' + lines + '\n]}\n', encoding='utf-8', newline='\n')
    print(f'{len(names)} scenarios, {sum(seg["ticks"] for s in SCENARIOS for seg in s["inputs"])} inputs, '
          f'{OUT.stat().st_size} bytes')


if __name__ == '__main__':
    main()
