"""Does BDS take a world with the village records our server saves, and what does it change in them? (Session M13, "A world of ours in BDS".)

    python tools/bds-sweep/village_world.py make SERVER_EXE FOLDER [--minutes 21]    our server makes the world, no BDS
    python tools/bds-sweep/village_world.py bds FOLDER COPY [--ticks 200]            BDS plays a copy of it, called COPY
    python tools/bds-sweep/village_world.py ours SERVER_EXE FOLDER COPY              our server plays that copy again
    python tools/bds-sweep/village_world.py dump WORLD                               every `VILLAGE_` record and every villager, golem and cat, a leaf a line
    python tools/bds-sweep/village_world.py diff WORLD WORLD

`make`: a flat world with 20 beds, 10 villagers, 10 job sites and a bell, and 200 blocks east of it a second village of one villager and one bed. The first
villager has the only job site for a while and becomes a fletcher; a player sells it sticks up to its second tier, hits another villager three times, and then stands
between the villages for a day. `FOLDER/console.log` keeps what the server said. Scripted clients come from `BDS_SWEEP_BIN` (`bds-sweep-client.exe`).
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import technical_wire  # noqa: E402

REPO = HERE.parents[1]
CLIENT = Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'release')).resolve() / 'bds-sweep-client.exe'
PLAYER = 'BDSSweep'
PORT = 19260
LEVEL = 'village-world'
# The first free block over the ground of our `super_flat` (a flat world of BDS is free from -60 on).
Y = 4
JOBS = ['fletching_table', 'cartography_table', 'smithing_table', 'stonecutter_block', 'composter', 'barrel', 'smoker', 'blast_furnace', 'loom', 'brewing_stand']
# The second village, and where the player stands: within 128 blocks of both.
FAR, BETWEEN = 200, 100


class Ours:
    """Our server in a folder of its own, driven over its console; stopped by `stop`."""

    def __init__(self, exe: Path, folder: Path, level: str) -> None:
        self.exe, self.folder, self.level, self.lines = exe, folder, level, queue.Queue()

    def __enter__(self) -> 'Ours':
        config = self.folder / 'unastar.toml'
        if not config.exists():
            # The server writes its template and the settings go into it.
            process = subprocess.Popen([str(self.exe)], cwd=self.folder, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 60
            while not config.exists() and time.monotonic() < deadline and process.poll() is None:
                time.sleep(0.2)
            process.kill()
            process.wait()
            shutil.rmtree(self.folder / 'worlds', ignore_errors=True)
        text = config.read_text(encoding='utf-8')
        for key, value in {'bind_address': f'"127.0.0.1:{PORT}"', 'online_mode': 'false', 'allow_list': 'false', 'level_name': f'"{self.level}"', 'kind': '"super_flat"',
                           'difficulty': '"peaceful"', 'storage_provider': '"level_db"', 'tick_distance': '12', 'max_chunk_radius': '14'}.items():
            text, count = re.subn(rf'(?m)^{key} = .*$', f'{key} = {value}', text, count=1)
            if not count:
                raise RuntimeError(f'no {key} in {config}')
        # A flat world has no seed.
        config.write_text(re.sub(r'(?m)^seed = .*\n', '', text), encoding='utf-8', newline='\n')
        self.process = subprocess.Popen([str(self.exe)], cwd=self.folder, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                                        encoding='utf-8', errors='replace', bufsize=1)
        threading.Thread(target=self.read, daemon=True).start()
        return self

    def read(self) -> None:
        with (self.folder / 'console.log').open('a', encoding='utf-8') as log:
            for line in self.process.stdout:
                log.write(f'{time.strftime("%H:%M:%S")} {line}')
                log.flush()
                self.lines.put(line)

    def wait_for(self, pattern: str, timeout: float) -> str | None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                line = self.lines.get(timeout=0.5)
            except queue.Empty:
                if self.process.poll() is not None:
                    raise RuntimeError(f'the server ended with {self.process.returncode}, see {self.folder / "console.log"}')
                continue
            if re.search(pattern, line):
                return line
        return None

    def say(self, *lines: str, pause: float = 0.05) -> None:
        for line in lines:
            self.process.stdin.write(line + '\n')
            self.process.stdin.flush()
            time.sleep(pause)

    def __exit__(self, *_exc) -> None:
        if self.process.poll() is None:
            try:
                self.say('stop')
                self.process.wait(timeout=60)
            except (OSError, subprocess.TimeoutExpired):
                print('it did not stop by itself and was ended')
                self.process.kill()
                self.process.wait()


def client(address: str, log: Path) -> subprocess.Popen:
    """The player; its packets go into the folder named like its log."""
    out = log.open('w', encoding='utf-8')
    capture = log.with_suffix('') / PLAYER
    shutil.rmtree(capture, ignore_errors=True)
    return subprocess.Popen([str(CLIENT), '--addr', address, '--name', PLAYER, '--capture-dir', str(capture)], stdout=out, stderr=subprocess.STDOUT)


def bed(x: int, z: int) -> list[str]:
    half = lambda x, head: f'setblock {x} {Y} {z} bed ["direction"=3,"head_piece_bit"={head},"occupied_bit"=false]'  # noqa: E731
    return [half(x + 1, 'true'), half(x, 'false'), half(x + 1, 'true')]


def order(text: str) -> str:
    return f'tellraw {PLAYER} ' + json.dumps({'rawtext': [{'text': f'bds-sweep:{text} ;'}]})


def present(server: Ours, *names: str) -> None:
    """Every villager of these names is there; `make` takes half an hour and is of no use without one."""
    time.sleep(2)
    for name in names:
        while not server.lines.empty():
            server.lines.get()
        server.say(f'testfor @e[name={name}]')
        if not server.wait_for(rf'(?i)found.*\b{name}\b', 5):
            raise RuntimeError(f'no villager {name}')


def make(exe: Path, folder: Path, minutes: float) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    with Ours(exe, folder, LEVEL) as server:
        server.wait_for(r'(?i)listening|started|ready', 60)
        player = client(f'127.0.0.1:{PORT}', folder / 'client.log')
        try:
            time.sleep(12)
            villager = lambda name, x, z: f'summon villager {x} {Y} {z} 0 0 minecraft:spawn_from_village {name}'  # noqa: E731
            # `domobspawning` stays on: without it no golem and no cat comes, on BDS as on ours. Peaceful keeps the monsters away.
            server.say(f'op {PLAYER}', 'gamerule doweathercycle false', 'time set 0', f'gamemode survival {PLAYER}', f'tp {PLAYER} -8.5 {Y} -2.5')
            time.sleep(8)
            # The fletcher alone first, so that it takes this table.
            server.say(*bed(-14, -9), f'setblock 4 {Y} -8 {JOBS[0]}', villager('v0', -12, -6))
            present(server, 'v0')
            time.sleep(38)
            server.say(*[f'replaceitem entity {PLAYER} slot.inventory {n} stick 64' for n in range(4)], order('select 4'), f'tp {PLAYER} @e[name=v0]')
            time.sleep(2)
            # Eight trades, one a click: BDS refuses two at once, and so does ours. A trade is worth 2 and the second tier begins at 10.
            for screen in range(4):
                server.say(f'tp {PLAYER} @e[name=v0]', order('interact-named v0'))
                time.sleep(1.5)
                for _ in range(2):
                    server.say(order(f'request auto offer:0 1 ; consume 32 inventory:{9 + screen} ; take 1 created:50@self hotbar:8 ;'))
                    time.sleep(1)
                server.say(order('close-inventory'))
                time.sleep(3)
            answers = [re.search(r'result: (\w+)', line)[1] for line in technical_wire.dump(folder / 'client', 'ItemStackResponse', PLAYER) if 'result: ' in line]
            print('the trades were answered', answers, flush=True)
            if answers.count('Success') < 6:
                raise RuntimeError('too few trades for the second tier')
            for n in range(1, 20):
                server.say(*bed(-14 + 3 * (n % 5), -9 + 2 * (n // 5)))
            for n in range(1, 10):
                server.say(f'setblock {4 + 2 * (n % 5)} {Y} {-8 + 6 * (n // 5)} {JOBS[n]}', villager(f'v{n}', -13 + 3 * (n % 5), 1 + 2 * (n // 5)))
            server.say(f'setblock 0 {Y} 6 bell')
            time.sleep(3)
            present(server, *[f'v{n}' for n in range(10)])
            for _ in range(3):
                server.say(f'tp {PLAYER} @e[name=v5]', order('attack-named v5'))
                time.sleep(2)
            # The second village: seen once from near, then from between.
            server.say(f'tp {PLAYER} {FAR}.5 {Y} 6.5')
            time.sleep(8)
            server.say(*bed(FAR, 0), villager('alone', FAR, 3))
            time.sleep(8)
            present(server, 'alone')
            server.say(f'tp {PLAYER} {BETWEEN}.5 {Y} 0.5')
            until = time.monotonic() + 60 * minutes
            while time.monotonic() < until:
                time.sleep(60)
                server.say('time query daytime', 'testfor @e[type=iron_golem]', 'testfor @e[type=cat]', 'testfor @e[type=villager_v2]')
                if player.poll() is not None:
                    raise RuntimeError(f'the client left, see {folder / "client.log"}')
        finally:
            player.terminate()
            player.wait()
            time.sleep(3)
    print('made', folder / 'worlds' / LEVEL)


def visit_fletcher(say) -> None:
    """The first villager's trade screen, for the client's capture."""
    for line in (f'tp {PLAYER} @e[name=v0]', order('interact-named v0')):
        say(line)
        time.sleep(1.5)
    say(order('close-inventory'))
    time.sleep(1)


def bds(folder: Path, copy: str, ticks: int) -> None:
    import bds_runtime
    world = bds_runtime.SERVER / 'worlds' / copy
    shutil.rmtree(world, ignore_errors=True)
    shutil.copytree(folder / 'worlds' / LEVEL, world)
    log = folder / f'{copy}.log'
    properties = bds_runtime.base_properties(copy, level_type='FLAT', gamemode='survival', difficulty='peaceful', view_distance=14, tick_distance=12,
                                             content_log_console_output_enabled='true', default_player_permission_level='operator', max_players=4)
    try:
        with bds_runtime.Bds(properties, log, endstone=False) as server:
            player = client(bds_runtime.ADDR, folder / f'{copy}-client.log')
            try:
                server.wait_for(r'Player Spawned', 60)
                server.command(f'tp {PLAYER} {BETWEEN}.5 {Y} 0.5')
                time.sleep(ticks / 20)
                for line in ('testfor @e[type=iron_golem]', 'testfor @e[type=cat]', 'testfor @e[type=villager_v2]'):
                    server.command(line)
                time.sleep(1)
                visit_fletcher(server.command)
            finally:
                player.terminate()
                player.wait()
        shutil.rmtree(folder / 'worlds' / copy, ignore_errors=True)
        shutil.copytree(world, folder / 'worlds' / copy)
    finally:
        shutil.rmtree(world, ignore_errors=True)
    print('played', folder / 'worlds' / copy)


def ours(exe: Path, folder: Path, copy: str) -> None:
    again = f'{copy}-ours'
    shutil.rmtree(folder / 'worlds' / again, ignore_errors=True)
    shutil.copytree(folder / 'worlds' / copy, folder / 'worlds' / again)
    with Ours(exe, folder, again) as server:
        player = client(f'127.0.0.1:{PORT}', folder / f'{again}-client.log')
        try:
            time.sleep(20)
            server.say(f'op {PLAYER}', f'tp {PLAYER} {BETWEEN}.5 {Y} 0.5')
            time.sleep(20)
            server.say('testfor @e[type=iron_golem]', 'testfor @e[type=cat]', 'testfor @e[type=villager_v2]')
            time.sleep(2)
            visit_fletcher(server.say)
        finally:
            player.terminate()
            player.wait()
    print('played', folder / 'worlds' / again)


def dump(world: Path) -> dict[str, list[str]]:
    """Every village record by its key and every actor of a village by its name, a leaf a line; where an actor is and how it moves is left out."""
    found = {}
    for key, value in sorted(leveldb_read.read_db(world / 'db').items()):
        if key.startswith(b'VILLAGE_'):
            found[key.decode()] = le_nbt.flat(le_nbt.read(value)[1])
        elif key.startswith(b'actorprefix'):
            tag = le_nbt.read(value)[1]
            record = le_nbt.plain(tag)
            if record.get('identifier') in ('minecraft:villager_v2', 'minecraft:iron_golem', 'minecraft:cat'):
                found[f'{record["identifier"][10:]} {record.get("CustomName") or record.get("UniqueID")}'] = [
                    line for line in le_nbt.flat(tag) if not re.match(r'(Pos|Motion|Rotation|FallDistance|BodyRot|OnGround|Air)\b', line)]
    return found


def diff(one: Path, two: Path) -> None:
    first, second = dump(one), dump(two)
    for key in sorted(first.keys() | second.keys()):
        if key not in second or key not in first:
            print(f'{key}: only in the {"first" if key in first else "second"} ({len(first.get(key) or second.get(key))} leaves)')
            continue
        a, b = (dict(line.split(': ', 1) for line in side[key]) for side in (first, second))
        changed = [f'  {leaf}: {a.get(leaf, "-")} -> {b.get(leaf, "-")}' for leaf in dict.fromkeys([*a, *b]) if a.get(leaf) != b.get(leaf)]
        print(f'{key}: {len(changed)} of {len(a.keys() | b.keys())} leaves differ', *changed, sep='\n')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=['make', 'bds', 'ours', 'dump', 'diff'])
    parser.add_argument('what', nargs='+')
    parser.add_argument('--minutes', type=float, default=21)
    parser.add_argument('--ticks', type=int, default=200)
    args = parser.parse_args()
    if args.command == 'make':
        make(Path(args.what[0]).resolve(), Path(args.what[1]).resolve(), args.minutes)
    elif args.command == 'bds':
        bds(Path(args.what[0]).resolve(), args.what[1], args.ticks)
    elif args.command == 'ours':
        ours(Path(args.what[0]).resolve(), Path(args.what[1]).resolve(), args.what[2])
    elif args.command == 'dump':
        for key, leaves in dump(Path(args.what[0])).items():
            print(key, *leaves, sep='\n  ')
    else:
        diff(Path(args.what[0]), Path(args.what[1]))


if __name__ == '__main__':
    main()
