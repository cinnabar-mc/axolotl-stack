"""The `entities` group: command block minecarts made in a known order, in one chunk and in others; each
notes its place in the tick."""

# name: x, z; made in this order.
CARTS = {
    'a': (40, 40), 'b': (46, 34), 'c': (34, 46), 'd': (36, 36), 'e': (56, 40), 'f': (24, 40), 'g': (40, 56),
    'h': (40, 24), 'i': (44, 44), 'j': (56, 56), 'k': (24, 24), 'l': (33, 40),
}
# Made later, while the others run.
LATER = {'m': (38, 45), 'n': (45, 38), 'o': (50, 50)}


def extras() -> dict:
    return {
        'functions': {f'at_{name}': ['scoreboard players add seq t 1', f'scoreboard players operation {name} t = seq t']
                      for name in CARTS | LATER},
        'carts': {f'at_{name}': f'function tech/at_{name}' for name in CARTS | LATER},
        'shared': {'carts': CARTS, 'later': LATER},
    }
