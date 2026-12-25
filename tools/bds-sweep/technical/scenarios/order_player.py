"""The pack of `order_player`: the instruments of `order.py` watching what a player does."""

import importlib.util
from pathlib import Path

spec = importlib.util.spec_from_file_location('order', Path(__file__).with_name('order.py'))
order = importlib.util.module_from_spec(spec)
spec.loader.exec_module(order)

order.AT = {**{f'placed{n}': (4 + n, 0, 6) for n in range(3)}, **{f'broken{n}': (4 + n, 0, 4) for n in range(3)},
            'thrown': (5, 1, 5), 'opened': (8, 0, 5), 'console1': (12, 0, 5), 'console2': (13, 0, 5)}
order.SEEN = {
    **{f'placed{n}': f'if block {{placed{n}}} stone' for n in range(3)},
    **{f'broken{n}': f'if block {{broken{n}}} air' for n in range(3)},
    'thrown': 'positioned {thrown} if entity @e[type=item,name=Diamond,r=8]',
    'opened': 'if block {opened} trapdoor ["open_bit"=true]',
    'console1': 'if block {console1} stone', 'console2': 'if block {console2} stone',
}


def extras() -> dict:
    return {**order.extras(), 'players': ['BDSSweep']}
