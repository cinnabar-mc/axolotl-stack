"""Enchanting requests at a table (`sweep.py enchanting`), for the per-tick
`effects` job; run it with `--client-capture`. Every item starts with an empty
inventory, a diamond sword in hotbar slot 0 and, where it says so, five lapis in
slot 1; the client opens the table, puts the sword (and all the lapis) in, asks
for one offer, takes back what is left in the table (BDS keeps it there when
the window closes) and closes the window. The offers and `ItemStackResponse`s are in
the client's capture; the level and inventory at the end come from the server.

- `creative-bare`: no lapis in the table, no levels, each of the three offers.
- `creative-lapis`: lapis in the table; the request consumes the offer's price
  or names no lapis at all; `creative-levels`: the same with 30 levels.
- `survival`: the controls: a proper request, one without levels, one with no
  lapis in the table, one that names no lapis.
- `cheap`: survival with no bookshelf, where the third offer often costs less
  than 3: at 2, 3 or 4 levels the client takes the third offer if it costs at
  most 2 and the first otherwise, which draws new offers for the next try;
  between two tries another first offer draws anew. `below`: the same with more
  tries at 2 and 3 levels, and second offers that cost 1 at 1 level.
"""

from __future__ import annotations

from sight import order

GROUND = -60
TABLE = (2, GROUND, 0)
SHELVES = ['fill 0 -60 -2 4 -59 -2 bookshelf', 'fill 0 -60 -1 0 -59 1 bookshelf', 'fill 4 -60 -1 4 -59 1 bookshelf']


def enchanting_items(player: str) -> list[dict]:
    items = []

    def item(key: str, mode: str, levels: int, lapis: int, ask: str, shelves: bool) -> None:
        start = [f'gamemode {mode} {player}', f'clear {player}', f'xp -1000L {player}',
                 *([f'xp {levels}L {player}'] if levels else []),
                 f'replaceitem entity {player} slot.hotbar 0 diamond_sword 1',
                 *([f'replaceitem entity {player} slot.hotbar 1 lapis_lazuli {lapis}'] if lapis else [])]
        x, y, z = TABLE
        orders = [(6, f'use-on {x} {y} {z} 3'), (13, f'enchant-put 0 1 {lapis}'), (21, f'enchant {ask}'),
                  (28, 'enchant-take 6 7'), (34, 'close-inventory ;')]
        items.append({'key': f'enchanting|{key}', 'mob': None, 'at': None, 'player': [2.5, GROUND, 1.7, 180],
                      'ticks': 40, 'report': True,
                      'setup': [f'setblock {x} {y} {z} enchanting_table', *(SHELVES if shelves else [])],
                      'actions': [{'t': 0, 'commands': start}] + [
                          {'t': t, 'commands': [order(player, text)]} for t, text in orders],
                      'cleanup': [f'fill 0 {GROUND} -2 4 {GROUND + 1} 1 air', f'clear {player}',
                                  f'gamemode creative {player}']})

    # The word after `close-inventory` keeps the end of the chat line off it.
    for n in range(3):
        for offer in range(3):
            price = offer + 1
            for shelves in (False, True):
                name = f'{offer}-{"shelves" if shelves else "bare"}'
                item(f'creative-bare-{name}-{n}', 'creative', 0, 0, f'{offer} 0 5', shelves)
            item(f'creative-lapis-{offer}-paid-{n}', 'creative', 0, 5, f'{offer} {price} 5', True)
            item(f'creative-lapis-{offer}-unpaid-{n}', 'creative', 0, 5, f'{offer} 0 5', True)
            item(f'creative-levels-{offer}-paid-{n}', 'creative', 30, 5, f'{offer} {price} 5', True)
            item(f'creative-levels-{offer}-unpaid-{n}', 'creative', 30, 5, f'{offer} 0 5', True)
        item(f'survival-proper-{n}', 'survival', 30, 5, '2 3 5', True)
        item(f'survival-no_levels-{n}', 'survival', 0, 5, '2 3 5', True)
        item(f'survival-no_lapis-{n}', 'survival', 30, 0, '2 0 5', True)
        item(f'survival-unpaid-{n}', 'survival', 30, 5, '2 0 5', True)
    for n in range(24):
        item(f'cheap-{(2, 3, 4)[n % 3]}-{n}', 'survival', (2, 3, 4)[n % 3], 5, '2 3 5 2 0', False)
        item(f'cheap-reroll-{n}', 'survival', 10, 5, '0 1 5', False)
    # More tries below the offer's position; a refusal draws nothing new, so
    # every third item takes a first offer.
    for n in range(20):
        item(f'below-2-{2 * n}', 'survival', 2, 5, '2 3 5 2 0', False)
        third = n % 2 == 0
        item(f'below-{3 if third else 1}-{2 * n + 1}', 'survival', 3 if third else 1, 5,
             '2 3 5 2 0' if third else '1 2 5 1 0', False)
        item(f'below-reroll-{n}', 'survival', 10, 5, '0 1 5', False)
    return items
