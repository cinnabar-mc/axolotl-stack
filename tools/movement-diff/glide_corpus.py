"""Write `corpus-glide.json`: what a fall costs after, under and out of an elytra, a worn-out one, and pitches no client sends.

    python tools/movement-diff/glide_corpus.py

Played with `bds_run.py --corpus tools/movement-diff/corpus-glide.json --no-regeneration`: absorption takes up to 16 of a
fall's damage beside the 20 of health, and the damage shows how many blocks BDS had counted. Findings:
docs/research/player-movement-measurements-bds-1.26.51.md, "Falls and an elytra".
"""

from __future__ import annotations

import json
import math
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCENARIOS: list[dict] = []
FLOOR = {'from': [-8, 99, -8], 'to': [8, 99, 40], 'block': {'name': 'minecraft:stone'}}
HEAL = {'after': 1, 'command': '/effect @s instant_health 1 10 true'}
# The way out of a glide in the air: BDS does not listen to a `StopGliding` (`stop_claimed`).
TAKE = '/replaceitem entity @s slot.armor.chest 0 air'
# Inputs a scenario idles after it landed.
AFTER = 8


def add(name, description, height, inputs, events=(), elytra=True, damage=None, world=(), at=1.5, **extra) -> None:
    start: dict = {'feet': [0.5, 100 + height, at], 'effects': [{'effect': 'absorption', 'amplifier': 3}]}
    if damage is not None:
        start['gear'] = [{'slot': 'chest', 'item': 'elytra', 'damage': damage}]
    elif elytra:
        start['elytra'] = True
    top = {'top': math.ceil(100 + height) + 5} if height > 15 else {}
    SCENARIOS.append({'name': name, 'description': description, 'world': [FLOOR, *world], 'start': start, 'inputs': inputs, 'events': [HEAL, *events], **top, **extra})


def landing(height: float) -> int:
    """The input a fall of `height` from rest lands on: the first rests."""
    speed, left, tick = 0.0784, height, 1
    while left > 0:
        tick += 1
        left -= speed
        speed = (speed + 0.08) * 0.98
    return tick


def glide(pitch: float, ticks: int, idle: int = 5) -> list[float]:
    """The way down of each input of a glide in a tight circle, opened after `idle` inputs of falling: it does not
    depend on the turn. (An estimate for choosing heights and pitches; the traces have the real way.)"""
    speed = 0.0
    out = []
    for tick in range(1, idle + ticks + 1):
        if tick == 1:
            out.append(0.0)
        elif tick <= idle:
            speed = (speed + 0.08) * 0.98
            out.append(speed)
        else:
            flat = math.cos(math.radians(pitch)) ** 2
            speed += 0.08 * (1 - 0.75 * flat)
            speed -= speed * 0.1 * flat
            speed *= 0.98
            out.append(speed)
    return out


def steady(sink: float) -> float:
    """The pitch at which a circling glide sinks `sink` a tick in the end."""
    low, high = 0.0, 80.0
    for _ in range(50):
        middle = (low + high) / 2
        low, high = (middle, high) if glide(middle, 400)[-1] < sink else (low, middle)
    return round((low + high) / 2, 2)


def circle(ticks: int, pitch: float, first: bool = True) -> list[dict]:
    """`ticks` inputs turning 45 degrees each; the first opens the elytra."""
    out = [{'ticks': 1, 'glide': True, 'yaw': 0, 'pitch': pitch}] if first else []
    left = ticks - len(out)
    while left > 0:
        part = min(left, 8)
        out.append({'ticks': part, 'yaw': 0, 'pitch': pitch, 'turn': 45})
        left -= part
    return out


def idle(ticks: int) -> dict:
    return {'ticks': ticks}


def tag(value: float) -> str:
    return str(value).replace('-', 'm').replace('.', '_')


# --- Opened just above the ground ----------------------------------------------------------------
for height in (15, 25, 35):
    last = landing(height)
    add(f'fall_{height}', f'Fall {height} blocks with a closed elytra.', height, [idle(last + AFTER)])
    for early in (1, 2, 3, 4, 6, 8, 10, 12, 15):
        if last - early > 6:
            add(f'late_{height}_{early}', f'Fall {height} blocks and open the elytra {early} inputs before the one that would land, looking level.', height,
                [idle(last - early - 1), {'ticks': 1, 'glide': True}, idle(early * (4 if early == 8 else 2) + AFTER)], at=-6.5)
for pitch in (60, -60):
    for early in (2, 4, 6, 10, 15):
        add(f'late_25_{early}_p{tag(pitch)}', f'The same from 25 blocks, looking {pitch} down.', 25,
            [idle(landing(25) - early - 1), {'ticks': 1, 'glide': True, 'pitch': pitch}, idle(early * 2 + AFTER)], at=-6.5)

# --- Landing out of a steady glide, and falling out of one ------------------------------------------
SINKS = (0.2, 0.3, 0.4, 0.45, 0.48, 0.49, 0.495, 0.505, 0.51, 0.52, 0.55, 0.6, 0.7, 0.85)
for sink in SINKS:
    pitch = steady(sink)
    height = 12 if sink < 0.4 else 30
    way, ticks = glide(pitch, 600), 0
    while sum(way[:ticks]) < height:
        ticks += 1
    add(f'land_{tag(sink)}', f'Glide in a circle at a pitch that sinks {sink} a tick in the end, onto the ground.', height, [idle(5), *circle(ticks - 5 + 2, pitch), idle(AFTER)])
    # Until it sinks that fast to a thousandth, or 100 inputs; then 8.3 blocks of falling.
    long = next((n for n in range(20, 100) if abs(way[n] - sink) < 0.001), 100)
    drop = sum(way[:5 + long])
    if drop < 60:
        add(f'stop_{tag(sink)}', f'Glide in a circle until it sinks {sink} a tick, then lose the elytra and fall about 8 blocks.', round(drop + 8.3, 1),
            [idle(5), *circle(long, pitch), idle(landing(8.3) + AFTER)], events=[{'after': 5 + long, 'command': TAKE}])
add('stop_claimed', 'Glide level in a circle, then claim to have closed the elytra.', round(sum(glide(0, 20)) + 3.3, 1),
    [idle(5), *circle(20, 0), idle(30)], events=[{'after': 25, 'press': ['stopgliding']}])
# The jump key in a glide: a game client closes and opens its elytra with a press of it.
JUMP = {'ticks': 1, 'jump': True}
HIGH = round(sum(glide(0, 20)) + 14.3, 1)
for name, description, keys, press in (
    ('stop_jump', 'then press jump for one input, claiming nothing', [JUMP, idle(30)], {}),
    ('stop_jump_claimed', 'then press jump for one input and claim StopGliding with it', [JUMP, idle(30)], {25: 'stopgliding'}),
    ('stop_jump_held', 'then hold jump for ten inputs', [{'ticks': 10, 'jump': True}, idle(20)], {}),
    ('stop_jump_held_claimed', 'then hold jump for ten inputs and claim StopGliding with the first', [{'ticks': 10, 'jump': True}, idle(20)], {25: 'stopgliding'}),
    ('stop_jump_twice', 'then press jump twice, five inputs apart, claiming nothing', [JUMP, idle(5), JUMP, idle(25)], {}),
    ('stop_jump_reopen', 'then press jump and claim StopGliding, and five inputs later press it and claim StartGliding',
     [JUMP, idle(5), {'ticks': 1, 'glide': True}, idle(25)], {25: 'stopgliding', 31: 'startgliding'}),
):
    add(name, f'Glide level in a circle, {description}.', HIGH, [idle(5), *circle(20, 0), *keys], events=[{'after': after, 'press': [flag]} for after, flag in press.items()])
add('open_held', 'Open the elytra with the jump and hold the key for 15 inputs more.', HIGH, [idle(5), {'ticks': 1, 'glide': True}, {'ticks': 15, 'jump': True}, idle(25)])
add('open_jump_only', 'Press jump in the air without claiming StartGliding.', HIGH, [idle(5), JUMP, idle(30)])
add('open_claim_only', 'Claim StartGliding in the air without the jump key.', HIGH, [idle(5), idle(1), idle(30)], events=[{'after': 5, 'press': ['startgliding']}])
# What was counted before the elytra opened.
for pitch, ticks in ((0, 4), (0, 8), (0, 12), (0, 20), (0, 40), (50, 10)):
    first = landing(12)
    drop = 0.0
    speed = 0.0
    for tick in range(2, first + ticks + 1):
        flat = math.cos(math.radians(pitch)) ** 2 if tick > first else 0
        speed = (speed + 0.08 * (1 - 0.75 * flat)) * (1 - 0.1 * flat) * 0.98
        drop += speed
    add(f'before_p{pitch}_{ticks}', f'Fall about 12 blocks, glide {ticks} inputs at pitch {pitch}, lose the elytra and fall about 6 more.', round(drop + 6.3, 1),
        [idle(first), *circle(ticks, pitch), idle(landing(6.3) + AFTER + 4)], events=[{'after': first + ticks, 'command': TAKE}])

# --- A worn-out elytra ------------------------------------------------------------------------------
for damage in (0, 428, 429, 430, 431):
    add(f'worn_{damage}', f'Open an elytra that is used up by {damage} of 432, looking level.', 20, [idle(5), *circle(100, 0), idle(20)], damage=damage)

# As in an older recording (`tools/bds-sweep/scripts/elytra-3.txt`, glide 7), whose elytra closed 239 inputs after it opened.
add('worn_420', 'Open an elytra that is used up by 420 of 432, looking level.', 48, [idle(5), *circle(260, 0), idle(20)], damage=420)

# --- Opened with the jump ---------------------------------------------------------------------------
for after in (0, 1, 2, 3, 5, 8):
    keys = [idle(5), {'ticks': 1, 'jump': True, 'forward': 1, **({'glide': True} if after == 0 else {})}]
    if after:
        keys += [{'ticks': after - 1, 'forward': 1}] if after > 1 else []
        keys += [{'ticks': 1, 'glide': True, 'forward': 1}]
    add(f'jump_open_{after}', f'Jump off the ground and claim to open the elytra {after} inputs later.', 0, [*keys, {'ticks': 30, 'forward': 1}, idle(5)],
        events=[{'after': 5 + after, 'press': ['startgliding']}])

# --- Pitches outside -90 to 90 ----------------------------------------------------------------------
POOL = [{'from': [-4, 100, 2], 'to': [4, 105, 29], 'block': {'name': 'minecraft:glass'}}, {'from': [-3, 100, 3], 'to': [3, 105, 28], 'block': {'name': 'minecraft:water'}}]
# BDS throws an input whose pitch is no number away and tells nobody of it, so those have a corpus of their own (`relays.py`).
for pitch in (40, 85, 90, 95, -95, 180, -320, 400, 'NaN'):
    name = str(pitch).replace('-', 'm').lower()
    add(f'pitch_{name}_glide', f'Glide level, then at a pitch of {pitch}, then level.', 20, [idle(5), {'ticks': 1, 'glide': True}, idle(9), {'ticks': 15, 'pitch': pitch}, {'ticks': 15, 'pitch': 0}])
    add(f'pitch_{name}_walk', f'Walk at a pitch of {pitch}.', 0, [idle(5), {'ticks': 5, 'forward': 1}, {'ticks': 12, 'forward': 1, 'pitch': pitch}, {'ticks': 5, 'forward': 1, 'pitch': 0}, idle(5)], elytra=False)
    add(f'pitch_{name}_swim', f'Sprint-swim level, then at a pitch of {pitch}, then level.', 2, [idle(5), {'ticks': 10, 'forward': 1, 'sprint': True},
        {'ticks': 12, 'forward': 1, 'sprint': True, 'pitch': pitch}, {'ticks': 8, 'forward': 1, 'sprint': True, 'pitch': 0}, idle(5)], elytra=False, world=POOL, at=3.5)

add('pitch_nan_fall', 'Fall 20 blocks, 40 inputs of it at a pitch that is no number.', 20, [idle(15), {'ticks': 40, 'pitch': 'NaN'}, {'ticks': 25, 'pitch': 0}], elytra=False)

# --- Does closing it reset the count to the next point of wear? (`corpus-elytra.json`) ------------------
for glides, closed, times in ((15, 3, 10), (15, 2, 10), (19, 2, 8), (5, 2, 20)):
    # The press that closes it counts as closed; the key has to be up for an input before it can open again. Each batch looks another way.
    batches = [[{'ticks': 1, 'glide': True, 'yaw': 90 * (n % 4), 'pitch': 0}, {'ticks': glides - 1, 'turn': 45}, {'ticks': 1, 'jump': True}, {'ticks': closed - 1}] for n in range(times)]
    add(f'wear_{glides}_{closed}', f'Glide {glides} inputs, close the elytra for {closed}, {times} times over.', 75, [idle(5), *(one for batch in batches for one in batch), idle(10)], damage=0)

# How soon after it opened a press closes it again: in batches of 5 the presses 5 and 7 inputs after did nothing.
for after in range(2, 13):
    add(f'close_after_{after}', f'Open the elytra and press jump again {after} inputs later.', 20, [idle(5), {'ticks': 1, 'glide': True}, idle(after - 1), JUMP, idle(12)])

# --- Out of creative flight with an elytra on ------------------------------------------------------------
FLY = [idle(5), JUMP, idle(2), JUMP, idle(12)]
for name, description, keys, presses, worn in (
    ('fly_stop_double', 'taps jump twice and claims StopFlying with the second', [JUMP, idle(2), JUMP, idle(25)], {24: 'stopflying'}, True),
    ('fly_stop_double_bare', 'does the same without an elytra', [JUMP, idle(2), JUMP, idle(25)], {24: 'stopflying'}, False),
    ('fly_stop_held', 'does the same and holds the second press for 6 inputs', [JUMP, idle(2), {'ticks': 6, 'jump': True}, idle(20)], {24: 'stopflying'}, True),
    ('fly_stop_then_tap', 'does the same and taps jump once more 5 inputs later', [JUMP, idle(2), JUMP, idle(5), JUMP, idle(20)], {24: 'stopflying'}, True),
    ('fly_stop_claimed', 'claims StopFlying without the jump key', [idle(30)], {21: 'stopflying'}, True),
    ('fly_stop_tap', 'taps jump once and claims StopFlying with it', [JUMP, idle(28)], {21: 'stopflying'}, True),
    ('fly_double_unclaimed', 'taps jump twice and claims nothing', [JUMP, idle(2), JUMP, idle(25)], {}, True),
):
    add(name, f'A creative player starts flying, hovers, then {description}.', 30, [*FLY, *keys], elytra=worn,
        events=[{'after': 1, 'command': '/gamemode creative @s'}, {'after': 8, 'press': ['startflying']}, *({'after': after, 'press': [flag]} for after, flag in presses.items()),
                {'after': 44, 'command': '/gamemode survival @s'}])

names = [s['name'] for s in SCENARIOS]
assert len(names) == len(set(names)), sorted(n for n in names if names.count(n) > 1)
OWN = {'nan': lambda name: '_nan_' in name, 'elytra': lambda name: name.startswith(('wear_', 'fly_', 'close_'))}
for corpus in ('nan', 'elytra', 'glide'):
    some = [s for s in SCENARIOS if (OWN[corpus](s['name']) if corpus in OWN else not any(own(s['name']) for own in OWN.values()))]
    lines = ',\n'.join('  ' + json.dumps(s) for s in some)
    (HERE / f'corpus-{corpus}.json').write_text(f'{{\n "scenarios": [\n{lines}\n ]\n}}\n', encoding='utf-8', newline='\n')
    print(corpus, len(some), 'scenarios,', sum(seg['ticks'] for s in some for seg in s['inputs']), 'inputs, top', max(s.get('top', 120) for s in some))
