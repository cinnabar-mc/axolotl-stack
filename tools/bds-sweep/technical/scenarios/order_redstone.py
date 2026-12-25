"""The pack of `order_redstone`: the instruments of `order.py`, watching redstone components, and each
instrument giving a circuit its input at a known tick."""

import importlib.util
from pathlib import Path

spec = importlib.util.spec_from_file_location('order', Path(__file__).with_name('order.py'))
order = importlib.util.module_from_spec(spec)
spec.loader.exec_module(order)

# Component: its place along a row (its input is one west of it), and what it turns into.
PARTS = {
    'dust': ('redstone_wire', 'unless block {} redstone_wire ["redstone_signal"=0]'),
    'dust2': ('redstone_wire', 'unless block {} redstone_wire ["redstone_signal"=0]'),
    'torch': ('redstone_torch', 'if block {} unlit_redstone_torch'),
    'repeater': ('unpowered_repeater', 'if block {} powered_repeater'),
    'comparator': ('unpowered_comparator', 'if block {} powered_comparator'),
    'lamp': ('redstone_lamp', 'if block {} lit_redstone_lamp'),
    'trapdoor': ('trapdoor', 'if block {} trapdoor ["open_bit"=true]'),
    'rail': ('golden_rail', 'if block {} golden_rail ["rail_data_bit"=true]'),
    'dispenser': ('dispenser', 'if block {} dispenser ["triggered_bit"=true]'),
    'bulb': ('copper_bulb', 'if block {} copper_bulb ["lit"=true]'),
    'observer': ('observer', 'if block {} observer ["powered_bit"=true]'),
    'piston': ('piston', 'if block {} piston_arm_collision'),
    'tnt': ('tnt', 'if block {} air'),
}
order.AT = {name: (1 + 4 * (n % 4), 0, 1 + 2 * (n // 4)) for n, name in enumerate(PARTS)}
order.AT['arm'] = (order.AT['piston'][0], 1, order.AT['piston'][2])
order.SEEN = {name: test.format('{arm}' if name == 'piston' else '{' + name + '}') for name, (_, test) in PARTS.items()}


def extras() -> dict:
    more = order.extras()
    # `go` 1 and 2: every instrument sets its own redstone block in that tick, on both phases of the clock.
    x, y, z = order.ORIGIN
    inputs = {}
    for n, who in enumerate(order.INSTRUMENTS):
        for go in (1, 2):
            spot = [x + 32 + 3 * (n % 5), y, z + 3 * (n // 5) + 8 * (go - 1)]
            inputs[f'{who}.{go}'] = spot
            more['functions'][f'see_{who}'].append(
                f'execute if score go t matches {go} run setblock {spot[0]} {spot[1]} {spot[2]} redstone_block')
    more['shared'] |= {'inputs': inputs, 'blocks': {name: block for name, (block, _) in PARTS.items()}}
    return more
