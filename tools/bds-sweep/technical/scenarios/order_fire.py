"""The pack of the `order_fire` group: the instruments of `order.py`, looking at eight fires."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import order  # noqa: E402

FIRES = {**{f'grass{n + 1}': (1 + 3 * n, 0, 2) for n in range(4)}, **{f'rack{n + 1}': (1 + 3 * n, 0, 6) for n in range(4)}}
order.AT = FIRES
# Its first new age, or its end.
order.SEEN = {name: f'unless block {{{name}}} fire ["age"=0]' for name in FIRES}


def extras() -> dict:
    return order.extras()
