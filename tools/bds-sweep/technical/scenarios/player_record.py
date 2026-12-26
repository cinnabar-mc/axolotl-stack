"""The `player_record` group: a world in which one player carries everything a player's record can hold, and another an ordinary little (for the storage of players).

`MODE=left`: the player goes with something in the crafting grid and on the cursor; `MODE=stopped`: the server stops while it has them there. The world is kept as `OUT/worlds/player-MODE`
(`--label player_MODE --timeout 300`). What BDS can make itself it makes: loot tables enchant, wear and trim, a script names, fills the shulker box and moves; the banner comes off a placed one of a
structure file, and only the bundle's contents are written out by hand."""

import json
import os
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from le_nbt import BYTE, COMPOUND, INT, LIST, SHORT, STRING  # noqa: E402
from technical import structure  # noqa: E402

LOOT = {
    'pickaxe': ('diamond_pickaxe', [{'function': 'set_damage', 'damage': 0.7}, {'function': 'specific_enchants', 'enchants': [{'id': 'efficiency', 'level': 4}, {'id': 'unbreaking', 'level': 3}]}]),
    'helmet': ('netherite_helmet', [{'function': 'set_armor_trim', 'material': 'gold', 'pattern': 'coast'}, {'function': 'specific_enchants', 'enchants': [{'id': 'respiration', 'level': 3}]}]),
    'boots': ('iron_boots', [{'function': 'specific_enchants', 'enchants': [{'id': 'protection', 'level': 4}, {'id': 'feather_falling', 'level': 2}]}]),
    'book': ('written_book', [{'function': 'set_book_contents', 'author': 'BDSSweep', 'title': 'What it carries', 'pages': ['The first page.', 'The second, with a line\nbelow it.']}]),
}


def item(name: str, count: int, slot: int, tag: list | None = None) -> list:
    return [('Name', (STRING, f'minecraft:{name}')), ('Count', (BYTE, count)), ('Damage', (SHORT, 0)), ('Slot', (BYTE, slot)), ('WasPickedUp', (BYTE, 0)), *([('tag', (COMPOUND, tag))] if tag else [])]


def gear() -> bytes:
    """A chest with a filled bundle, and a banner with three patterns beside it."""
    bundle = item('bundle', 1, 0, [('bundle_id', (INT, 1)), ('storage_item_component_content', (LIST, (COMPOUND, [item('apple', 12, 0), item('stick', 7, 1), item('gold_ingot', 3, 2)])))])
    place = lambda x: [('isMovable', (BYTE, 1)), ('x', (INT, x)), ('y', (INT, 0)), ('z', (INT, 0))]  # noqa: E731
    chest = (COMPOUND, [('id', (STRING, 'Chest')), ('Findable', (BYTE, 0)), ('Items', (LIST, (COMPOUND, [bundle]))), *place(0)])
    patterns = [[('Color', (INT, color)), ('Pattern', (STRING, pattern))] for color, pattern in ((1, 'bs'), (4, 'cr'), (0, 'mc'))]
    banner = (COMPOUND, [('id', (STRING, 'Banner')), ('Base', (INT, 12)), ('Type', (INT, 0)), ('Patterns', (LIST, (COMPOUND, patterns))), *place(1)])
    return structure((2, 1, 1), [('chest', chest), ('standing_banner', banner)], [])


def keep(world: Path) -> dict:
    to = Path(os.environ.get('OUT', 'C:/Users/jvigu/bds/player-world')) / 'worlds' / f'player-{os.environ.get("MODE", "left")}'
    shutil.rmtree(to, ignore_errors=True)
    shutil.copytree(world, to)
    return {'kept': to.name}


def extras() -> dict:
    tables = {f'loot_tables/tech/{name}.json': json.dumps({'pools': [{'rolls': 1, 'entries': [{'type': 'item', 'name': f'minecraft:{what}', 'weight': 1, 'functions': functions}]}]}) for name, (what, functions) in LOOT.items()}
    return {'players': ['BDSSweep', 'BDSGuest', 'BDSAnchor'], 'after': keep, 'files': {**tables, 'structures/tech/gear.mcstructure': gear()}, 'shared': {'mode': os.environ.get('MODE', 'left')},
            'properties': {'difficulty': 'easy'}}
