"""Recipe unlocking and `doLimitedCrafting` (`sweep.py recipes`), for the
per-tick `effects` job: the commands of one action run in one server tick, and
the chat marker of every tick puts the client's `UnlockedRecipes` and
`ItemStackResponse` packets on it (run with `--client-capture`).

Every item starts with an empty inventory and no unlocked recipe
(`/recipe take ... *`). Recipes are crafted by network id from the 2 x 2 grid
(`bds-sweep:craft`); the ids are those of the BDS 1.26.51 `CraftingData`.

- `craft`: a locked recipe with `doLimitedCrafting` on and off, in survival,
  creative and adventure; the same recipe unlocked; recipes that need no
  unlocking (`AlwaysUnlocked`) and recipes whose data names no condition;
  `craft-rules`: a recipe taken or given under each pair of the two rules.
- `tick`: several items given in one tick, in both orders, against the same
  items one by one.
- `rules`: one item given under each pair of values of `recipesUnlock` and
  `doLimitedCrafting`, in survival and creative.
- `off`: items that arrive while `recipesUnlock` is off, then the rule on,
  then the item moved, given again, or another item given; `both`: the same
  with `doLimitedCrafting` on too.
- `again`: a recipe taken away while its item is held, then more of the item.
- `water`: what being in water unlocks, and when.
"""

from __future__ import annotations

from sight import order

GROUND = -60
# name: (network id, how many it makes, the hotbar items, the grid's slots)
RECIPES = {
    'oak_planks': (715, 4, ['oak_log'], '0'),
    'torch': (446, 4, ['coal', 'stick'], '0 - 1'),
    'torch_no_condition': (1898, 4, ['coal', 'stick'], '0 - 1'),
    'bone_meal': (1152, 3, ['bone'], '0'),
    'crafting_table_always': (384, 1, ['oak_planks'] * 4, '0 1 2 3'),
}
# Items that each unlock something of their own.
GIVEN = ('oak_log', 'bone', 'sugar_cane', 'blaze_rod', 'iron_ingot')


def recipe_items(player: str) -> list[dict]:
    items = []
    reset = [f'gamemode survival {player}', f'clear {player}', 'gamerule recipesunlock true',
             'gamerule dolimitedcrafting false', f'recipe take {player} *']

    def item(key: str, ticks: int, actions: list, stand=(0.5, GROUND, 0.5, 0), cleanup=()) -> None:
        items.append({'key': f'recipes|{key}', 'mob': None, 'at': None, 'player': list(stand), 'ticks': ticks,
                      # Not `setup`: BDS answers `/recipe take` of nothing
                      # with an error, which a setup command must not give.
                      'setup': [], 'actions': [{'t': 0, 'commands': reset}] + [
                          {'t': t, 'commands': commands} for t, commands in actions],
                      'cleanup': [*cleanup, f'clear {player}', f'gamemode creative {player}',
                                  'gamerule dolimitedcrafting false', 'gamerule recipesunlock true',
                                  'kill @e[type=item]']})

    def craft(name: str) -> str:
        net_id, count, _, grid = RECIPES[name]
        return order(player, f'craft {net_id} {count} 5 {grid}')

    def hold(name: str) -> list[str]:
        return [f'replaceitem entity {player} slot.hotbar {slot} {stack} 2'
                for slot, stack in enumerate(RECIPES[name][2])]

    rule = ['gamerule dolimitedcrafting true']
    locked = ['gamerule recipesunlock false']
    for n in range(3):
        for name in RECIPES:
            for mode in ('survival', 'creative'):
                item(f'craft-{name}-{mode}-limited-{n}', 45, [
                    (4, [*locked, *rule, f'gamemode {mode} {player}']), (8, hold(name)), (20, [craft(name)])])
            item(f'craft-{name}-survival-free-{n}', 45, [(4, locked), (8, hold(name)), (20, [craft(name)])])
        # The recipe locked or given, whatever the log unlocked, under every
        # pair of the two rules.
        for unlock in ('true', 'false'):
            for limited in ('true', 'false'):
                for change in ('take', 'give'):
                    item(f'craft-rules-unlock_{unlock}-limited_{limited}-{change}-{n}', 40, [
                        (4, [f'gamerule recipesunlock {unlock}', f'gamerule dolimitedcrafting {limited}']),
                        (8, hold('oak_planks')), (14, [f'recipe {change} {player} minecraft:oak_planks']),
                        (20, [craft('oak_planks')])])
        item(f'craft-oak_planks-survival-given-{n}', 45, [
            (4, [*locked, *rule]), (8, hold('oak_planks')), (12, [f'recipe give {player} minecraft:oak_planks']),
            (20, [craft('oak_planks')])])
        item(f'craft-oak_planks-survival-unlocked-{n}', 45, [
            (4, rule), (8, hold('oak_planks')), (20, [craft('oak_planks')])])
        item(f'craft-oak_planks-adventure-limited-{n}', 45, [
            (4, [*locked, *rule, f'gamemode adventure {player}']), (8, hold('oak_planks')),
            (20, [craft('oak_planks')])])

        def give(*names: str) -> list[str]:
            return [f'give {player} {name} 1' for name in names]

        for unlock in ('true', 'false'):
            for limited in ('true', 'false'):
                for mode in ('survival', 'creative'):
                    item(f'rules-unlock_{unlock}-limited_{limited}-{mode}-{n}', 20, [
                        (4, [f'gamerule recipesunlock {unlock}', f'gamerule dolimitedcrafting {limited}',
                             f'gamemode {mode} {player}']), (8, give('oak_log'))])
        for name in GIVEN:
            item(f'tick-one-{name}-{n}', 20, [(8, give(name))])
        for names in (GIVEN[:2], GIVEN[1::-1], GIVEN[:3], GIVEN[2::-1], GIVEN, GIVEN[::-1]):
            item(f'tick-together-{"+".join(names)}-{n}', 20, [(8, give(*names))])
        item(f'tick-apart-{"+".join(GIVEN)}-{n}', 24, [(8 + k, give(name)) for k, name in enumerate(GIVEN)])
        # The ninth and tenth slots filled in one tick with an item that unlocks.
        fill = [f'replaceitem entity {player} slot.inventory {slot} dirt 1' for slot in range(9)]
        item(f'tick-tenth_slot-{n}', 24, [(4, fill), (12, give('oak_log'))])

        on = 'gamerule recipesunlock true'
        # With `doLimitedCrafting` on as well: alone, `recipesUnlock` off did
        # not keep an item from unlocking (`rules`).
        both = [(4, [*locked, *rule]), (8, give('oak_log'))]
        item(f'both-then_on-{n}', 40, both + [(16, [on])])
        item(f'both-then_same_item-{n}', 40, both + [(16, [on]), (28, give('oak_log'))])
        item(f'both-then_other_item-{n}', 40, both + [(16, [on]), (28, give('bone'))])
        item(f'both-then_moved-{n}', 40, both + [(16, [on]), (28, [
            f'replaceitem entity {player} slot.hotbar 0 air', f'replaceitem entity {player} slot.hotbar 4 oak_log 1'])])
        item(f'both-then_unlimited-{n}', 40, both + [(16, ['gamerule dolimitedcrafting false']),
                                                     (28, give('bone'))])
        item(f'both-water-{n}', 40, [(4, [*locked, *rule]), (10, [f'setblock 0 {GROUND} 0 water'])],
             cleanup=[f'setblock 0 {GROUND} 0 air'])
        early = [(4, locked), (8, give('oak_log'))]
        item(f'off-then_on-{n}', 60, early + [(16, [on])])
        item(f'off-then_same_item-{n}', 60, early + [(16, [on]), (30, give('oak_log'))])
        item(f'off-then_other_item-{n}', 60, early + [(16, [on]), (30, give('bone'))])
        # `/replaceitem` puts the same stack in another slot, then empties the first.
        item(f'off-then_moved-{n}', 60, early + [(16, [on]), (30, [
            f'replaceitem entity {player} slot.hotbar 0 air', f'replaceitem entity {player} slot.hotbar 4 oak_log 1'])])
        item(f'off-then_dropped_and_taken-{n}', 90, early + [(16, [on]), (30, [order(player, 'drop hotbar 0 1')])])

        take = [f'recipe take {player} minecraft:oak_planks']
        item(f'again-held-{n}', 40, [(8, give('oak_log')), (16, take)])
        item(f'again-given-{n}', 40, [(8, give('oak_log')), (16, take), (24, give('oak_log'))])
        item(f'again-other-{n}', 40, [(8, give('oak_log')), (16, take), (24, give('bone'))])
        item(f'again-cleared_and_given-{n}', 40, [(8, give('oak_log')), (16, take), (20, [f'clear {player}']),
                                                 (28, give('oak_log'))])

        feet = f'0 {GROUND} 0'
        # Air alone leaves the water of a waterlogged block behind.
        dry = [f'fill -8 {GROUND} -8 8 {GROUND + 3} 8 {block}' for block in ('stone', 'air')]
        pit = (0.5, GROUND, 0.5, 0)
        item(f'water-source_at_feet-{n}', 40, [(10, [f'setblock {feet} water'])], pit, dry)
        item(f'water-thin_flow-{n}', 40, [(10, [f'setblock {feet} flowing_water ["liquid_depth"=7]'])], pit, dry)
        item(f'water-waterlogged_slab-{n}', 60, [
            (5, [f'setblock {feet} water']),
            (10, [f'setblock {feet} oak_slab ["minecraft:vertical_half"="bottom"]']),
            (15, [f'recipe take {player} *']), (30, [f'tp {player} 0.5 {GROUND}.5 0.5'])], (6.5, GROUND, 0.5, 0), dry)
        everything = [f'recipe take {player} *']
        item(f'water-taken_inside-{n}', 40, [(10, [f'setblock {feet} water']), (20, everything)], pit, dry)
        item(f'water-taken_outside-{n}', 60, [(10, [f'setblock {feet} water']), (20, [f'setblock {feet} air']),
                                              (28, everything), (40, [f'setblock {feet} water'])], pit, dry)
        item(f'water-dry-{n}', 40, [], pit, dry)
        item(f'water-rule_off-{n}', 40, [(4, locked), (10, [f'setblock {feet} water']), (25, [on])], pit, dry)
        item(f'water-with_item-{n}', 40, [(10, [f'setblock {feet} water', *give('oak_log')])], pit, dry)
    return items
