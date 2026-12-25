"""Which damage causes armour and the Protection enchantments reduce
(`sweep.py armor-causes`), and the sounds of armour put on
(`sweep.py equip-sounds`).

- `armor-causes`: `/damage <player> 40 <cause>` twice for every cause
  the command knows and every set of `SETS` worn (unbreakable, 2000 health, no
  regeneration, 12 ticks apart): the health lost says what the set took.
- `equip-sounds` (its last item: `/gamemode` to each mode twice in a row, for
  which `UpdatePlayerGameType` BDS sends): `/replaceitem` of every armour material's pieces on the
  player and on a cow and a zombie, one slot every 5 ticks; the sounds and where
  they play are in the client's capture.
"""

from __future__ import annotations

import json
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
PIECES = {'head': 'helmet', 'chest': 'chestplate', 'legs': 'leggings', 'feet': 'boots'}
# name: the enchantment every diamond piece carries (boots only for feather falling).
SETS = {'none': None, 'diamond': {}, 'protection': {'minecraft:protection': 4},
        'fire_protection': {'minecraft:fire_protection': 4}, 'blast_protection': {'minecraft:blast_protection': 4},
        'projectile_protection': {'minecraft:projectile_protection': 4}, 'feather_falling': {'minecraft:feather_falling': 4}}
# The plain diamond pieces a set leaves off, for causes named one by one.
WITHOUT = {'helmet': {'chest', 'legs', 'feet'}, 'no_helmet': {'head'}}
MATERIALS = ('leather', 'chainmail', 'copper', 'iron', 'golden', 'diamond', 'netherite')


def causes() -> list[str]:
    commands = json.loads((REPO / 'crates' / 'unastar-data' / 'output' / 'available_commands.json').read_text(
        encoding='utf-8'))
    return sorted(next(enum['values'] for enum in commands['enums'] if enum['name'] == 'DamageCause'))


def cause_items(choice: str) -> list[dict]:
    """`choice`: `slice` for every cause, a slice of their sorted list as
    `FROM:TO`, or their names, which run with the sets of `WITHOUT` too and in
    reverse order (what a set leaves behind for the next would show). `swap`
    among the names puts every set in place of the one before, not into empty
    slots. Causes in the outer loop, so an interrupted run holds whole ones."""
    sets = list(SETS.items())
    if choice in ('slice', 'all') or ':' in choice:
        first, _, last = choice.partition(':') if ':' in choice else ('0', ':', '')
        chosen = causes()[int(first):int(last) if last else None]
    else:
        chosen = [cause for cause in choice.split(',') if cause != 'swap']
        sets = [*sets, *((name, {}) for name in WITHOUT)][::-1]
        if not set(chosen) <= set(causes()):
            raise SystemExit(f'unknown damage cause: {sorted(set(chosen) - set(causes()))}')
    items = []
    for cause in chosen:
        for name, enchants in sets:
            worn = None if enchants is None else {
                slot: {'item': f'minecraft:diamond_{piece}', 'unbreakable': True,
                       'enchants': enchants if slot == 'feet' or 'minecraft:feather_falling' not in enchants else {}}
                for slot, piece in PIECES.items() if slot not in WITHOUT.get(name, ())}
            items.append({'key': f'{cause}|{name}', 'cause': cause, 'worn': worn or {}, 'amount': 40, 'hits': 2})
    return items


MODES = ('survival', 'creative', 'adventure', 'spectator', 'default')


def equip_items(player: str) -> list[dict]:
    items = []
    for who, mob in ((player, None), ('@e[type=cow]', 'minecraft:cow'), ('@e[type=zombie]', 'minecraft:zombie')):
        actions, t = [], 5
        for material in MATERIALS:
            for slot, piece in PIECES.items():
                actions.append({'t': t, 'commands': [f'replaceitem entity {who} slot.armor.{slot} 0 {material}_{piece}']})
                t += 5
        for extra in ('slot.armor.head 0 turtle_helmet', 'slot.armor.head 0 carved_pumpkin', 'slot.armor.head 0 skeleton_skull',
                      'slot.armor.chest 0 elytra', 'slot.weapon.offhand 0 shield', 'slot.weapon.offhand 0 totem_of_undying',
                      'slot.weapon.mainhand 0 iron_sword'):
            actions.append({'t': t, 'commands': [f'replaceitem entity {who} {extra}']})
            t += 5
        items.append({'key': f'equip|{mob or "player"}', 'mob': mob, 'at': [3.5, -60, 0.5, 30], 'frozen': True,
                      'player': [0.5, -60, 0.5, -90], 'ticks': t + 10, 'setup': [], 'actions': actions,
                      'cleanup': [f'clear {player}', 'kill @e[type=zombie]', 'kill @e[type=cow]', 'kill @e[type=item]']})
    # `/gamemode` to the mode the player is in already, after every other mode.
    actions, t = [], 5
    for before in MODES:
        for mode in MODES:
            for command in (before, mode, mode):
                actions.append({'t': t, 'commands': [f'gamemode {command} {player}']})
                t += 3
    items.append({'key': 'equip|gamemode', 'mob': None, 'at': None, 'player': [0.5, -60, 0.5, -90], 'ticks': t + 5,
                  'setup': [], 'actions': actions, 'cleanup': [f'gamemode creative {player}']})
    return items
