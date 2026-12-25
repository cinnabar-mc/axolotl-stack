"""Which animals of a saved world are in the game, second by second, while nobody is there and while the player stands here and there? (`village_world.py native` leaves 18 that spawned by themselves.)

    python tools/bds-sweep/animals_kept.py ours|bds FOLDER WORLD [SERVER_EXE] [--places='nobody:SECONDS X,Z:SECONDS ...']

The server opens a copy, `FOLDER/worlds/WORLD-kept-ours` or `-bds`. BDS is asked for each animal's id and place (`querytarget`) and every one is told by its place in the saved world;
ours only for how many of a kind there are (`testfor`). Printed: when who came and went, and how far the player was from it.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import actors_world  # noqa: E402
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import village_world as shared  # noqa: E402

KINDS = ('cow', 'sheep', 'pig', 'chicken', 'donkey', 'horse')


def saved(world: Path) -> dict[int, tuple[str, float, float]]:
    out = {}
    for key, value in leveldb_read.read_db(world / 'db').items():
        if key.startswith(b'actorprefix'):
            actor = le_nbt.plain(le_nbt.read(value)[1])
            if actor['identifier'][10:] in KINDS:
                out[actor['UniqueID']] = (actor['identifier'][10:], actor['Pos'][0], actor['Pos'][2])
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('which', choices=['ours', 'bds'])
    parser.add_argument('folder', type=Path)
    parser.add_argument('world')
    parser.add_argument('exe', nargs='?', type=Path)
    parser.add_argument('--places', type=str.split, default='nobody:8 0,0:8 100,0:12 140,0:12 170,0:12 201,0:12'.split())
    args = parser.parse_args()
    folder = args.folder.resolve()
    name = f'{args.world}-kept-{args.which}'
    animals = saved(folder / 'worlds' / args.world)

    def play(server: shared.Ours | shared.Theirs, address: str, _y: int) -> None:
        start, there, at, seen = time.monotonic(), None, None, {}

        def told(change: str, which) -> None:
            if which in animals:
                kind, x, z = animals[which]
                far = f', the player {math.dist((x, z), at):.0f} away' if at else ''
                print(f'{time.monotonic() - start:6.1f} s  {change} {kind} at {x:.0f} {z:.0f}{far}', flush=True)
            else:
                print(f'{time.monotonic() - start:6.1f} s  {change} {which}', flush=True)

        def look() -> None:
            nonlocal there
            now = set()
            for kind in KINDS:
                server.drain()
                server.say(f'{"querytarget" if args.which == "bds" else "testfor"} @e[type={kind}]')
                line = server.wait_for(r'(?i)found|no targets|uniqueId', 3) or ''
                if 'uniqueId' in line:
                    # One answer, a few lines long.
                    text = line + ''.join(server.wait_for('', 0.05) or '' for _ in range(80))
                    now |= {int(number) for number in re.findall(r'"uniqueId"\s*:\s*"?(-?\d+)', text)}
                elif found := re.search(r'(?i)found (.*)', line):
                    now |= {f'{kind} {n + 1}' for n in range(len(found[1].split(',')))}
            for which in sorted(now - (there or set()), key=str):
                told('there:', which)
            for which in sorted((there or set()) - now, key=str):
                told('GONE:', which)
            there = now
            seen.update(dict.fromkeys(now))

        player = None
        try:
            for place in args.places:
                where, seconds = place.split(':')
                if where != 'nobody':
                    if not player:
                        player = shared.client(address, folder / f'{name}-client.log')
                        server.wait_for(r'(?i)spawned|joined', 20)
                    at = tuple(float(n) + 0.5 for n in where.split(','))
                    server.say(f'tp {shared.PLAYER} {at[0]} {shared.ground(args.world) + 1} {at[1]}')
                print(f'{time.monotonic() - start:6.1f} s  -- {"nobody is there" if where == "nobody" else f"the player at {where}"}', flush=True)
                until = time.monotonic() + float(seconds)
                while time.monotonic() < until:
                    look()
        finally:
            if player:
                player.terminate()
                player.wait()
            time.sleep(2)
        print('never in the game:', [f'{kind} at {x:.0f} {z:.0f}' for number, (kind, x, z) in animals.items() if number not in seen] if args.which == 'bds' else 'not told by ours')
    actors_world.run(args.which, folder, args.exe and args.exe.resolve(), name, args.world, play, 'peaceful')
    left = saved(folder / 'worlds' / name)
    print('in the world saved then:', len(animals.keys() & left.keys()), 'of', len(animals), 'gone:', [f'{kind} at {x:.0f} {z:.0f}' for number, (kind, x, z) in animals.items() if number not in left])
    print(json.dumps(sorted(animals.values())))


if __name__ == '__main__':
    main()
