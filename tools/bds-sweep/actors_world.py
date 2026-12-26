"""Which actors one server saves come back whole in the other? (With `village_world.py`, the two-way test of saved worlds.)

    python tools/bds-sweep/actors_world.py make ours|bds FOLDER [SERVER_EXE]                 a flat world with every actor of `ZOO` twice: `FOLDER/worlds/zoo-ours` or `zoo-bds`
    python tools/bds-sweep/actors_world.py open ours|bds FOLDER WORLD [SERVER_EXE]           the server opens a copy of WORLD for 20 seconds: `WORLD-then-ours` or `WORLD-then-bds`
    python tools/bds-sweep/actors_world.py compare FOLDER WORLD COPY                         what each actor kept of its record, and whether it was in the game
    python tools/bds-sweep/actors_world.py count FOLDER WORLD ...                            records and lists: every actor once, under which key, who rides whom, whose lead holds
    python tools/bds-sweep/actors_world.py state FOLDER WORLD ...                            what the records say about vehicles, paintings, pets, effects, wool, sizes and timers
    python tools/bds-sweep/actors_world.py owners FOLDER WORLD                               BDS and pets whose `OwnerNew` names nobody: do they answer a player's hand, and what is saved

Between the two sets 130 actors come and go, so that on BDS the second set's ids are past the 127th. FOLDER is one outside the repository. A scripted client (`BDS_SWEEP_BIN`)
tames, dyes, leads and drops. `open` asks for each actor by its name or kind and keeps the answers in `FOLDER/COPY.json`.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import village_world as shared  # noqa: E402

PLAYER = shared.PLAYER
SETS = {1: 0, 2: 14}
# name: (kind, spawn event, console lines with {e} for the actor and {p} for its place, what the player holds as it clicks at it and how often).
# An event such as `ageable_grow_up` alone leaves out what makes a wolf wild or a sheep dyeable: those come as the game spawns them, a child now and then.
ZOO: dict[str, tuple] = {
    'Rex': ('wolf', '', [], [('bone', 24), ('red_dye', 1)]),
    'Tom': ('cat', '', [], [('cod', 24), ('blue_dye', 1)]),
    'Bella': ('horse', 'minecraft:spawn_tame_adult', ['replaceitem entity {e} slot.saddle 0 saddle', 'replaceitem entity {e} slot.armor 0 iron_horse_armor'], []),
    'Grey': ('donkey', 'minecraft:spawn_tame_adult', ['replaceitem entity {e} slot.saddle 0 saddle'], [('chest', 1)]),
    'Dolly': ('llama', 'minecraft:spawn_tame_adult', ['replaceitem entity {e} slot.armor.body 0 red_carpet'], [('chest', 1)]),
    'Woolly': ('sheep', '', [], [('blue_dye', 1), ('shears', 1)]),
    'Porky': ('pig', 'minecraft:spawn_adult', [], [('saddle', 1)]),
    'Calf': ('cow', 'minecraft:entity_born', [], []),
    'Bessie': ('cow', '', [], [('lead', 1)]),
    'Zed': ('zombie', 'minecraft:as_adult', ['replaceitem entity {e} slot.armor.head 0 iron_helmet', 'replaceitem entity {e} slot.weapon.mainhand 0 iron_sword', 'effect {e} speed 1000 1', 'tag {e} add marked', 'damage {e} 5'], []),
    'Blob': ('slime', 'spawn_medium', [], []),
    'Reynard': ('fox', '', ['replaceitem entity {e} slot.weapon.mainhand 0 emerald'], []),
    'Ally': ('allay', '', [], [('diamond', 1)]),
    'Axel': ('axolotl', '', [], []),
    'Coppy': ('copper_golem', '', [], []),
    'Stand': ('armor_stand', '', [f'replaceitem entity {{e}} slot.{slot} 0 {item}' for slot, item in (
        ('armor.head', 'iron_helmet'), ('armor.chest', 'iron_chestplate'), ('armor.legs', 'iron_leggings'), ('armor.feet', 'iron_boots'), ('weapon.mainhand', 'diamond_sword'))], []),
    'Cart': ('chest_minecart', '', ['replaceitem entity {e} slot.inventory 3 emerald 7', 'replaceitem entity {e} slot.inventory 26 stone 64'], []),
    'Hop': ('hopper_minecart', '', ['replaceitem entity {e} slot.inventory 2 gold_ingot 5'], []),
    'Boat': ('boat', '', [], []),
    'Crystal': ('ender_crystal', '', [], []),
    'Rolf': ('pig', 'minecraft:spawn_adult', [], []),
    'Mine': ('minecart', '', [], []),
    'Cluck': ('chicken', 'minecraft:spawn_adult', [], []),
    'Jock': ('zombie', 'minecraft:as_baby', [], []),
}
# Who sits in or on what, once all are there.
RIDES = {'Porky': 'Boat', 'Rolf': 'Mine', 'Jock': 'Cluck'}
NAMELESS = ('chest_minecart', 'hopper_minecart', 'boat', 'ender_crystal', 'minecart')
# Filled once the player's chest is on.
CHESTED = {'Grey': 'diamond 3', 'Dolly': 'apple 9'}
NOISE = re.compile(r'(Pos|Motion|Rotation|FallDistance|BodyRot|OnGround|Air|internalComponents|Attributes|definitions|TimeStamp|UniqueID|boundX|boundY|boundZ|LastDimensionId)\b')


def spot(n: int, which: int) -> tuple[int, int]:
    """The corner of an actor's cell of two by two blocks."""
    return 4 * n, SETS[which]


def fill(server: shared.Ours | shared.Theirs, y: int, which: int) -> None:
    say = server.say
    z = SETS[which]
    end = 4 * len(ZOO) - 1
    if which == 1:
        # A wall around everything: ground the other server makes later may lie 64 blocks higher, and who runs over that edge falls out of the world.
        for low, high in (((-10, -10), (125, -10)), ((-10, 34), (125, 34)), ((-10, -10), (-10, 34)), ((125, -10), (125, 34))):
            say(f'fill {low[0]} {y} {low[1]} {high[0]} {y + 3} {high[1]} glass')
    # One wall of glass, and a cell in it for each.
    for x in range(-1, end, 32):
        say(f'fill {x} {y} {z - 1} {min(x + 31, end)} {y + 2} {z + 2} glass')
    for n in range(len(ZOO)):
        x, z = spot(n, which)
        say(f'fill {x} {y} {z} {x + 1} {y + 2} {z + 1} air')
    time.sleep(1)
    order = lambda text: say(shared.order(text))  # noqa: E731
    order('select 0')
    for n, (name, (kind, event, lines, clicks)) in enumerate(ZOO.items()):
        x, z = spot(n, which)
        if name == 'Woolly':
            say(f'fill {x} {y - 1} {z} {x + 1} {y - 1} {z + 1} stone')
        name = f'{name}{which}'
        # Not every kind has an event to name; `/summon KIND NAME PLACE` needs none.
        say(f'summon {kind} {x + 1} {y} {z + 1} 0 0 {event} {name}' if event else f'summon {kind} {name} {x + 1} {y} {z + 1}')
        # On BDS a cart, a boat and a crystal take no name.
        here = f'@e[type={kind},x={x + 1},y={y},z={z + 1},r=2,c=1]' if kind in NAMELESS else f'@e[name={name}]'
        # Over the wall, right above it.
        say(f'tp {PLAYER} {x + 1} {y + 3} {z - 0.5:.1f}')
        time.sleep(0.6)
        say(*[line.format(e=here, p=f'{x} {y} {z}') for line in lines])
        for item, times in clicks:
            say(f'replaceitem entity {PLAYER} slot.hotbar 0 {item} {64 if times > 1 else 1}')
            time.sleep(0.4)
            for _ in range(times):
                order(f'interact-named {name}')
                time.sleep(0.15)
        if name.startswith('Bessie'):
            # Tied up beside itself before the player goes on.
            say(f'setblock {x} {y} {z} oak_fence')
            time.sleep(0.4)
            order(f'use-on {x} {y} {z} 1')
            time.sleep(0.4)
        if name[:-1] in CHESTED:
            time.sleep(0.5)
            say(f'replaceitem entity {here} slot.inventory 1 {CHESTED[name[:-1]]}')
    # What has no name: a pig in the boat, a frame and a painting, a dropped stack, a stack with a name's worth of data, an orb, an arrow.
    n = len(ZOO)
    x, z = 4 * n + 2, SETS[which]
    for rider, mount in RIDES.items():
        say(f'ride @e[name={rider}{which}] start_riding @e[type={ZOO[mount][0]},x={4 * list(ZOO).index(mount) + 1},y={y},z={z + 1},r=3,c=1]')
    say(f'fill {x} {y} {z + 3} {x + 6} {y + 3} {z + 3} stone', f'tp {PLAYER} {x + 3} {y} {z + 1} 0 0')
    time.sleep(0.6)
    for item, at in (('frame', x + 1), ('glow_frame', x + 2), ('painting', x + 4)):
        say(f'replaceitem entity {PLAYER} slot.hotbar 0 {item}')
        time.sleep(0.4)
        order(f'use-on {at} {y + 1} {z + 3} 2')
        time.sleep(0.4)
    for item, at in (('diamond_sword', x + 1), ('clock', x + 2)):
        say(f'replaceitem entity {PLAYER} slot.hotbar 0 {item}')
        time.sleep(0.4)
        order(f'use-on {at} {y + 1} {z + 2} 2')
        time.sleep(0.4)
    # A painting and a frame on each side of a pillar, so that every direction is there.
    px, pz = x + 14, z
    say(f'fill {px} {y} {pz} {px + 1} {y + 3} {pz + 1} stone')
    for side, (dx, dz, yaw) in {2: (0, -2, 0), 3: (0, 3, 180), 4: (-2, 0, -90), 5: (3, 0, 90)}.items():
        say(f'tp {PLAYER} {px + dx + 0.5} {y} {pz + dz + 0.5} {yaw} 0')
        time.sleep(0.6)
        for item, height in (('painting', 1), ('frame', 3)):
            say(f'replaceitem entity {PLAYER} slot.hotbar 0 {item}')
            time.sleep(0.4)
            order(f'use-on {px + (side == 5)} {y + height} {pz + (side == 3)} {side}')
            time.sleep(0.4)
    say(f'tp {PLAYER} {x + 3} {y} {z + 1} 0 0')
    time.sleep(0.6)
    say(f'replaceitem entity {PLAYER} slot.hotbar 0 stick 9')
    time.sleep(0.5)
    order('drop hotbar 0 9')
    say(f'summon xp_orb {x} {y} {z}', f'summon arrow {x + 5} {y + 2} {z}')
    time.sleep(1)


def make(which: str, folder: Path, exe: Path | None) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    name = f'zoo-{which}'

    def play(server: shared.Ours | shared.Theirs, address: str, y: int) -> None:
        player = shared.client(address, folder / f'{name}-client.log')
        try:
            time.sleep(12)
            server.say(f'op {PLAYER}', 'gamerule domobspawning false', 'gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'gamerule mobgriefing false', 'difficulty easy', 'time set midnight',
                       f'gamemode creative {PLAYER}', f'tp {PLAYER} 0 {y + 3} 0')
            time.sleep(5)
            fill(server, y, 1)
            for n in range(130):
                server.say(f'summon armor_stand filler 0 {y} 40', pause=0.02)
            time.sleep(1)
            server.say('kill @e[name=filler]')
            time.sleep(1)
            fill(server, y, 2)
            asked = ask(server)
            (folder / f'{name}.json').write_text(json.dumps(asked, indent=1), encoding='utf-8')
            print('in the game:', sum(asked.values()), 'of', len(asked), 'missing', [one for one, there in asked.items() if not there])
        finally:
            player.terminate()
            player.wait()
            time.sleep(3)
    run(which, folder, exe, name, None, play)
    print('made', folder / 'worlds' / name)


def ask(server: shared.Ours | shared.Theirs) -> dict[str, bool]:
    found = {}
    for one in [*(f'{name}{which}' for which in SETS for name, (kind, *_) in ZOO.items() if kind not in NAMELESS), *NAMELESS, 'item', 'xp_orb', 'arrow', 'painting']:
        server.drain()
        server.say(f'testfor @e[{"name" if one[0].isupper() else "type"}={one}]')
        line = server.wait_for(r'(?i)found|no targets', 5) or ''
        found[one] = 'found' in line.lower()
    return found


def open_copy(which: str, folder: Path, world: str, exe: Path | None) -> None:
    name = f'{world}-then-{which}'

    def play(server: shared.Ours | shared.Theirs, address: str, _y: int) -> None:
        y = -60 if world.startswith('zoo-bds') else 4
        player = shared.client(address, folder / f'{name}-client.log')
        try:
            time.sleep(12)
            server.say(f'op {PLAYER}', f'tp {PLAYER} {2 * len(ZOO)} {y + 3} 6')
            time.sleep(8)
            asked = ask(server)
            (folder / f'{name}.json').write_text(json.dumps(asked, indent=1), encoding='utf-8')
            print('in the game:', sum(asked.values()), 'of', len(asked), 'missing', [one for one, there in asked.items() if not there])
            shear(server, y)
            hand(server)
        finally:
            player.terminate()
            player.wait()
            time.sleep(3)
    run(which, folder, exe, name, world, play)
    print('opened', folder / 'worlds' / name)


def count(folder: Path, worlds: list[str]) -> None:
    """One line a world: its actor records, those a chunk lists, those none does, list entries without a record, ids two listed records have, how many are stored under BDS's key
    for their id, and by the ids in their records which riders and leads find their other end."""
    for world in worlds:
        db = leveldb_read.read_db(folder / 'worlds' / world / 'db')
        actors = {key[11:]: le_nbt.plain(le_nbt.read(value)[1]) for key, value in db.items() if key.startswith(b'actorprefix')}
        listed = [value[at:at + 8] for key, value in db.items() if key.startswith(b'digp') for at in range(0, len(value), 8)]
        here = {key: actors[key] for key in listed if key in actors}
        ids = [actor['UniqueID'] for actor in here.values()]
        rule = lambda number: ((-(number >> 32)) & 0xffffffff).to_bytes(4, 'big') + (number & 0xffffffff).to_bytes(4, 'big')  # noqa: E731
        links = [link['entityID'] for actor in here.values() for link in actor.get('LinksTag', [])]
        leads = [actor['LeasherID'] for actor in here.values() if actor.get('LeasherID', -1) not in (-1, 0)]
        print(f'{world}: {len(actors)} records, {len(set(listed))} listed, {len(actors.keys() - set(listed))} unlisted, {len(set(listed) - actors.keys())} listed without a record, {len(listed) - len(set(listed))} listed twice, '
              f'{len(ids) - len(set(ids))} ids twice, {sum(key == rule(actor["UniqueID"]) for key, actor in here.items())} under BDS\'s key, riders {sum(link in ids for link in links)} of {len(links)}, leads {sum(lead in ids for lead in leads)} of {len(leads)}')


# What is written into `OwnerNew` first; the others keep theirs. A pet sits down or stands up at its owner's empty hand, and at nobody else's.
# `SWAP=1`: another pet keeps the right owner.
OWNERS = {'Rex1': -1, 'Rex2': 123_456_789_012, 'Tom2': -4_294_000_000} if os.environ.get('SWAP') else {'Rex1': -4_294_000_000, 'Tom1': 123_456_789_012, 'Tom2': -1}


PETS = ('Rex1', 'Tom1', 'Rex2', 'Tom2')


def hand(server: shared.Ours | shared.Theirs) -> None:
    """The player's empty hand at each pet, once."""
    server.say(f'gamemode creative {PLAYER}', f'clear {PLAYER}', shared.order('select 0'))
    for name in PETS:
        # To the pet: one that does not sit has followed its owner out of its pen.
        server.say(f'tp {PLAYER} @e[name={name}]')
        time.sleep(3)
        server.say(f'tp {PLAYER} @e[name={name}]', shared.order(f'interact-named {name}'))
        time.sleep(2)


def shear(server: shared.Ours | shared.Theirs, y: int) -> None:
    """Shears at both sheep, on stone: on grass they had their wool back within seconds, and the next server could not show what it keeps."""
    server.say(f'gamemode creative {PLAYER}', f'clear {PLAYER}', shared.order('select 0'))
    for which in SETS:
        x, z = spot(list(ZOO).index('Woolly'), which)
        server.say(f'fill {x} {y - 1} {z} {x + 1} {y - 1} {z + 1} stone', f'replaceitem entity {PLAYER} slot.hotbar 0 shears', f'tp {PLAYER} @e[name=Woolly{which}]')
        time.sleep(1.5)
        server.say(shared.order(f'interact-named Woolly{which}'))
        time.sleep(0.5)


def state(folder: Path, worlds: list[str]) -> None:
    """What the saved worlds of a chain say about everything that was once lost on the way: who is there, vehicles with their height and rider, paintings by side, owners and sitting, effects, wool, size, timers."""
    for world in worlds:
        floor = -60 if world.startswith('zoo-bds') else 4
        db = leveldb_read.read_db(folder / 'worlds' / world / 'db')
        listed = {value[at:at + 8] for key, value in db.items() if key.startswith(b'digp') for at in range(0, len(value), 8)}
        actors = [le_nbt.plain(le_nbt.read(value)[1]) for key, value in db.items() if key.startswith(b'actorprefix') and key[11:] in listed]
        named = {actor['CustomName']: actor for actor in actors if actor.get('CustomName')}
        names = {actor['UniqueID']: actor.get('CustomName') or actor['identifier'][10:] for actor in actors}
        want = [f'{name}{which}' for which in SETS for name, (kind, *_) in ZOO.items() if kind not in NAMELESS]
        kinds = lambda kind: [actor for actor in actors if actor['identifier'] == f'minecraft:{kind}']  # noqa: E731
        print(f'== {world}: {sum(name in named for name in want)} of {len(want)}, missing {[name for name in want if name not in named]}')
        print('   vehicles', [(kind, round(actor['Pos'][1] - floor, 3), [names.get(link['entityID'], 'nobody') for link in actor.get('LinksTag', [])]) for kind in NAMELESS if kind != 'ender_crystal' for actor in kinds(kind)])
        print('   paintings [Direction, Dir]', sorted([actor.get('Direction'), actor.get('Dir'), actor.get('Motif')] for actor in kinds('painting')), 'loose', [actor['Item']['Name'] for actor in kinds('item')])
        print('   pets', {name: [named[name].get(field) for field in ('OwnerNew', 'OwnerUUID', 'Sitting', 'IsTamed', 'Color')] for name in PETS if name in named})
        for name, fields in {'Zed': ('ActiveEffects',), 'Woolly': ('Sheared', 'Color'), 'Blob': ('Size', 'Variant'), 'Coppy': ('TimeStamp', 'TimerRemaining', 'TimerSpan', 'CustomNameVisible')}.items():
            show = lambda value: [(e['Id'], e['Amplifier'], e['Duration']) for e in value] if isinstance(value, list) else value  # noqa: E731
            print('  ', name, [{field: show(named[f'{name}{which}'].get(field)) for field in fields} for which in SETS if f'{name}{which}' in named], end='')
        print()


def owners(folder: Path, world: str) -> None:
    import leveldb_append
    patched = f'{world}-owners'
    shutil.rmtree(folder / 'worlds' / patched, ignore_errors=True)
    shutil.copytree(folder / 'worlds' / world, folder / 'worlds' / patched)
    changes = {}
    for key, value in leveldb_read.read_db(folder / 'worlds' / patched / 'db').items():
        if key.startswith(b'actorprefix'):
            kind, fields = le_nbt.read(value)[1]
            name = le_nbt.plain((kind, fields)).get('CustomName')
            if name in OWNERS:
                changes[key] = le_nbt.write('', (kind, [(field, (le_nbt.LONG, OWNERS[name]) if field == 'OwnerNew' else tag) for field, tag in fields]))
    leveldb_append.write(folder / 'worlds' / patched / 'db', changes)

    def play(server: shared.Ours | shared.Theirs, address: str, y: int) -> None:
        player = shared.client(address, folder / f'{patched}-client.log')
        try:
            time.sleep(12)
            hand(server)
        finally:
            player.terminate()
            player.wait()
            time.sleep(3)
    copy = f'{patched}-then-bds'
    run('bds', folder, None, copy, patched, play)
    before, after = records(folder / 'worlds' / patched), records(folder / 'worlds' / copy)
    for name in PETS:
        print(name, {field: (before[name].get(field), after.get(name, {}).get(field, 'gone')) for field in ('OwnerNew', 'Sitting', 'IsTamed')})


def run(which: str, folder: Path, exe: Path | None, name: str, of: str | None, play, difficulty: str = 'easy') -> None:
    kept = folder / 'worlds' / name
    shutil.rmtree(kept, ignore_errors=True)
    if which == 'ours':
        if of:
            shutil.copytree(folder / 'worlds' / of, kept)
        with shared.Ours(exe, folder, name) as server:
            server.wait_for(r'(?i)listening|started|ready', 60)
            play(server, f'127.0.0.1:{shared.PORT}', 4)
        return
    import bds_runtime
    world = bds_runtime.SERVER / 'worlds' / name
    shutil.rmtree(world, ignore_errors=True)
    if of:
        shutil.copytree(folder / 'worlds' / of, world)
    try:
        with bds_runtime.Bds({**shared.properties(name), 'difficulty': difficulty}, folder / f'{name}.log', endstone=False) as bds:
            play(shared.Theirs(bds), bds_runtime.ADDR, -60)
        shutil.copytree(world, kept)
    finally:
        shutil.rmtree(world, ignore_errors=True)


def records(world: Path) -> dict[str, dict[str, str]]:
    """The leaves of every actor a chunk lists, by its name, or by its kind and the set it stands in; frames are blocks and come with them."""
    db = leveldb_read.read_db(world / 'db')
    listed = {value[at:at + 8] for key, value in db.items() if key.startswith(b'digp') for at in range(0, len(value), 8)}
    found: dict[str, dict[str, str]] = {}

    def add(name: str, tag: tuple) -> None:
        while name in found:
            name += "'"
        found[name] = dict(line.split(': ', 1) for line in le_nbt.flat(tag) if not NOISE.match(line))

    for key, value in db.items():
        if key.startswith(b'actorprefix') and key[11:] in listed:
            tag = le_nbt.read(value)[1]
            record = le_nbt.plain(tag)
            kind = record['identifier'][10:]
            add(f'{kind} of set {1 if record["Pos"][2] < 8 else 2}' if kind in NAMELESS or not record.get('CustomName') else record['CustomName'], tag)
        elif len(key) == 9 and key[8] == 49:
            at = 0
            while at < len(value):
                _, tag, at = le_nbt.read(value, at)
                record = le_nbt.plain(tag)
                if 'Frame' in record.get('id', ''):
                    add(f'{record["id"]} of set {1 if record["z"] < 8 else 2}', tag)
    return found


def compare(folder: Path, world: str, copy: str) -> None:
    sys.stdout.reconfigure(encoding='utf-8', errors='backslashreplace')
    before, after = records(folder / 'worlds' / world), records(folder / 'worlds' / copy)
    asked = json.loads((folder / f'{copy}.json').read_text(encoding='utf-8'))
    for name in sorted(before.keys() | after.keys()):
        if name not in before or name not in after:
            print(f'{name}: {"GONE" if name in before else "new"}')
            continue
        a, b = before[name], after[name]
        lost = [f'{leaf}: {value}' for leaf, value in a.items() if leaf not in b]
        changed = [f'{leaf}: {value} -> {b[leaf]}' for leaf, value in a.items() if leaf in b and b[leaf] != value]
        print(f'{name}: {"in the game" if asked.get(name, True) else "NOT IN THE GAME"}, {len(a) - len(lost) - len(changed)} of {len(a)} leaves the same, {len(b.keys() - a.keys())} new'
              + ''.join(f'\n    lost {line}' for line in lost) + ''.join(f'\n    changed {line}' for line in changed))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=['make', 'open', 'compare', 'count', 'state', 'owners'])
    parser.add_argument('what', nargs='+')
    args = parser.parse_args()
    if args.command == 'compare':
        compare(Path(args.what[0]).resolve(), *args.what[1:3])
        return
    if args.command in ('count', 'state'):
        {'count': count, 'state': state}[args.command](Path(args.what[0]).resolve(), args.what[1:])
        return
    if args.command == 'owners':
        owners(Path(args.what[0]).resolve(), args.what[1])
        return
    which, folder, *rest = args.what
    exe = Path(rest.pop()).resolve() if which == 'ours' else None
    if args.command == 'make':
        make(which, Path(folder).resolve(), exe)
    else:
        open_copy(which, Path(folder).resolve(), rest[0], exe)


if __name__ == '__main__':
    main()
