"""The `order_commands` group (X1): impulse and chain command blocks in the order of a tick. `PART=power | eight | few | border`.

`power`: in the place of the `order` group, impulse blocks that get their power tick after tick, each noting what it can see; `eight`: eight repeating
blocks, eight with a delay and eight impulse blocks that are due in one tick, over a restart; `few`: 2 to 9 repeating blocks alone in a chunk; `border`: chains that lead into the next chunk."""

import importlib.util
import os
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The ticks in which the impulse blocks of `power` get their power, one block each; coral dies at 49.
FIRST, LAST = 5, 60
# Eight places of one chunk, and the order in which the blocks are set there.
SPOTS = [[1, 0, 1], [13, 0, 1], [1, 0, 13], [13, 0, 13], [7, 4, 3], [3, 4, 9], [11, 8, 5], [5, 8, 11]]
SET = [5, 2, 7, 0, 3, 6, 1, 4]


def log(name: str) -> list[str]:
    """The lines with which a block notes its turn and the tick."""
    return ['scoreboard players add seq t 1', f'scoreboard players operation {name}.seq t = seq t', f'scoreboard players operation {name}.now t = now t',
            f'scoreboard players add {name}.runs t 1']


def order_group():
    spec = importlib.util.spec_from_file_location('order', HERE / 'order.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def extras() -> dict:
    part = os.environ.get('PART', 'power')
    if part == 'power':
        order = order_group()
        more = order.extras()
        for tick in range(FIRST, LAST + 1):
            name = f'imp{tick}'
            lines = log(name)
            for what, test in order.SEEN.items():
                text = test.format(**{key: order.spot(key) for key in order.AT})
                lines.append(f'execute if score {name}.{what} t matches 0 {text} run scoreboard players operation {name}.{what} t = now t')
            more['functions'][name] = lines
            more['blocks'][name] = [('command_block', f'function tech/{name}', False)]
        # What the way of the power and the delay change.
        # `later4`: a delay of 4 without "execute on first tick".
        for name, delay in (('block0', 0), ('block4', 4), ('lever0', 0), ('lever4', 4), ('repeater0', 0), ('repeater4', 4), ('block-later0', 0), ('block-later4', 4)):
            more['functions'][name] = log(name)
            more['functions'][f'{name}c'] = log(f'{name}c')
            more['functions'][f'{name}d'] = log(f'{name}d')
            # A chain block behind it without a delay, and one more with 4 ticks of its own.
            more['blocks'][name] = [('command_block', f'function tech/{name}', False, delay, 1, 'later' not in name), ('chain_command_block', f'function tech/{name}c'),
                                    ('chain_command_block', f'function tech/{name}d', True, 4)]
        # `SHIFT=1`: what is watched begins a tick later, so that it falls on the other ticks of the circuit.
        more['shared'] |= {'part': part, 'first': FIRST, 'last': LAST, 'shift': int(os.environ.get('SHIFT', '0'))}
        return more
    more = {'functions': {}, 'blocks': {}, 'shared': {'part': part, 'spots': SPOTS, 'set': SET}}
    if part == 'eight':
        for n in range(8):
            for kind, block, *how in (('every', 'repeating_command_block'), ('fifth', 'repeating_command_block', True, 4), ('impulse', 'command_block', False)):
                more['functions'][f'{kind}{n}'] = log(f'{kind}{n}')
                more['blocks'][f'{kind}{n}'] = [(block, f'function tech/{kind}{n}', *how)]
        more['restart'] = True
        return more
    if part == 'few':
        for count in range(2, 10):
            for n in range(count):
                more['functions'][f'few{count}-{n}'] = log(f'few{count}-{n}')
                more['blocks'][f'few{count}-{n}'] = [('repeating_command_block', f'function tech/few{count}-{n}')]
        return more
    # West to east and back: the head in one chunk, two chain blocks behind it, the second or both in the next one.
    for name, facing in (('east', 5), ('west', 4)):
        for n, block in enumerate(('repeating_command_block', 'chain_command_block', 'chain_command_block', 'chain_command_block')):
            more['functions'][f'{name}{n}'] = log(f'{name}{n}')
            more['blocks'][f'{name}{n}'] = [(block, f'function tech/{name}{n}', True, 0, facing)]
    for name in ('here', 'there'):
        more['functions'][name] = log(name)
        more['blocks'][name] = [('repeating_command_block', f'function tech/{name}')]
    return more
