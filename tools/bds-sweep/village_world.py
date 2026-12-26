"""What does each server make of the villages the other one saved? (Session M13, "A world of ours in BDS", and the way back.)

    python tools/bds-sweep/village_world.py make SERVER_EXE FOLDER [--minutes 21]    our server makes the world, no BDS
    python tools/bds-sweep/village_world.py native FOLDER [--minutes 21] [--steps]   BDS makes the same one, called `native`; with --steps `native-steps`, and copies of it after each step
    python tools/bds-sweep/village_world.py bds FOLDER COPY [--ticks 200] [--of WORLD] [--patch WHAT ...]    BDS plays a copy of it (or of WORLD), called COPY
    python tools/bds-sweep/village_world.py ours SERVER_EXE FOLDER COPY              our server plays that copy again
    python tools/bds-sweep/village_world.py dump WORLD                               every `VILLAGE_` record and every villager, golem and cat, a leaf a line
    python tools/bds-sweep/village_world.py diff WORLD WORLD                         what the second one has of the first: by record, leaf by leaf
    python tools/bds-sweep/village_world.py sum WORLD WORLD                          the same by kind of record and name of leaf, with how often and one example
    python tools/bds-sweep/village_world.py commit FOLDER COPY [COPY ...]            the villages of these worlds as `measured/technical/village_takeover.json`

`FOLDER` is one outside the repository. `make` and `native`: a flat world with 20 beds, 10 villagers, 10 job sites and a bell, and 200 blocks east of it a second village of one villager and one bed. The first
villager has the only job site for a while and becomes a fletcher; a player sells it sticks up to its second tier, hits another villager three times, and then stands
between the villages for a day. `FOLDER/console.log` keeps what the server said. `--patch` changes the copy first, to find what BDS misses in it: `dwelling` writes the village's id into each of its actors (`DwellingUniqueID`), `players` puts eleven players
with standings from -30 to 30 in its first village, `bad-past`, `bad-future`, `good-past` and `good-future` set `BDTime` and `GDTime` before or after now. Scripted clients come from `BDS_SWEEP_BIN` (`bds-sweep-client.exe`).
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
# The same player at every start: BDS knows one by this id.
SELF = '11111111-2222-4333-8444-666666666600'
PORT = int(os.environ.get('OURS_PORT', '19260'))
LEVEL = 'village-world'
NATIVE = 'native'


def ground(copy: str) -> int:
    """The first free block over the ground: our `super_flat` ends at 3, a flat world of BDS at -61."""
    return -60 if copy.startswith(NATIVE) else 4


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
            # The server writes its template and the settings go into it. The world it makes on the way goes again, but none that was there before.
            before = {world.name for world in (self.folder / 'worlds').glob('*')}
            process = subprocess.Popen([str(self.exe)], cwd=self.folder, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 60
            while not config.exists() and time.monotonic() < deadline and process.poll() is None:
                time.sleep(0.2)
            process.kill()
            process.wait()
            for world in [world for world in (self.folder / 'worlds').glob('*') if world.name not in before]:
                shutil.rmtree(world, ignore_errors=True)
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

    def drain(self) -> None:
        while not self.lines.empty():
            self.lines.get()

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


class Theirs:
    """The console of a running BDS, spoken to like ours."""

    def __init__(self, bds) -> None:
        self.bds = bds

    def drain(self) -> None:
        while not self.bds.lines.empty():
            self.bds.lines.get()
        self.bds.history.clear()

    def wait_for(self, pattern: str, timeout: float) -> str | None:
        try:
            return self.bds.wait_for(pattern, timeout).string
        except TimeoutError:
            return None

    def say(self, *lines: str, pause: float = 0.05) -> None:
        for line in lines:
            self.bds.command(line)
            time.sleep(pause)


def client(address: str, log: Path) -> subprocess.Popen:
    """The player; its packets go into the folder named like its log."""
    out = log.open('w', encoding='utf-8')
    capture = log.with_suffix('') / PLAYER
    shutil.rmtree(capture, ignore_errors=True)
    return subprocess.Popen([str(CLIENT), '--addr', address, '--name', PLAYER, '--capture-dir', str(capture), '--uuid', SELF], stdout=out, stderr=subprocess.STDOUT)


def bed(x: int, y: int, z: int) -> list[str]:
    half = lambda x, head: f'setblock {x} {y} {z} bed ["direction"=3,"head_piece_bit"={head},"occupied_bit"=false]'  # noqa: E731
    return [half(x + 1, 'true'), half(x, 'false'), half(x + 1, 'true')]


def order(text: str) -> str:
    return f'tellraw {PLAYER} ' + json.dumps({'rawtext': [{'text': f'bds-sweep:{text} ;'}]})


def present(server: Ours | Theirs, *names: str) -> None:
    """Every villager of these names is there; `make` takes half an hour and is of no use without one."""
    time.sleep(2)
    for name in names:
        server.drain()
        server.say(f'testfor @e[name={name}]')
        if not server.wait_for(rf'(?i)found.*\b{name}\b', 5):
            raise RuntimeError(f'no villager {name}')


def make(exe: Path, folder: Path, minutes: float) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    with Ours(exe, folder, LEVEL) as server:
        server.wait_for(r'(?i)listening|started|ready', 60)
        settle(server, f'127.0.0.1:{PORT}', folder / 'client.log', ground(LEVEL), minutes)
    print('made', folder / 'worlds' / LEVEL)


def native(folder: Path, minutes: float, steps: bool) -> None:
    import bds_runtime
    name = f'{NATIVE}-steps' if steps else NATIVE
    world = bds_runtime.SERVER / 'worlds' / name

    def keep(step: str) -> None:
        """The world as it is now: BDS writes everything out and holds still while it is copied."""
        if not steps:
            return
        server.drain()
        server.say('save hold')
        for _ in range(40):
            server.say('save query', pause=0.5)
            if server.wait_for(r'ready to be copied', 0.5):
                break
        else:
            raise RuntimeError('BDS did not hold its world')
        shutil.rmtree(folder / 'worlds' / f'{name}-{step}', ignore_errors=True)
        shutil.copytree(world, folder / 'worlds' / f'{name}-{step}')
        server.say('save resume')
        time.sleep(1)

    shutil.rmtree(world, ignore_errors=True)
    try:
        with bds_runtime.Bds(properties(name), folder / f'{name}.log', endstone=False) as bds:
            server = Theirs(bds)
            settle(server, bds_runtime.ADDR, folder / f'{name}-client.log', ground(NATIVE), minutes, keep)
        shutil.rmtree(folder / 'worlds' / name, ignore_errors=True)
        shutil.copytree(world, folder / 'worlds' / name)
    finally:
        shutil.rmtree(world, ignore_errors=True)
    print('made', folder / 'worlds' / name)


def settle(server: Ours | Theirs, address: str, log: Path, y: int, minutes: float, keep=lambda step: None) -> None:
    """Both villages, the trades and the blows, and then a player between them for so many minutes."""
    player = client(address, log)
    try:
        time.sleep(12)
        villager = lambda name, x, z: f'summon villager {x} {y} {z} 0 0 minecraft:spawn_from_village {name}'  # noqa: E731
        # `domobspawning` stays on: without it no golem and no cat comes, on BDS as on ours. Peaceful keeps the monsters away.
        server.say(f'op {PLAYER}', 'gamerule doweathercycle false', 'time set 0', f'gamemode survival {PLAYER}', f'tp {PLAYER} -8.5 {y} -2.5')
        time.sleep(8)
        # The fletcher alone first, so that it takes this table. Everybody stands between the beds and the tables: on BDS a villager beside its bed found none 16 blocks away.
        server.say(*bed(-14, y, -9), f'setblock 4 {y} -8 {JOBS[0]}', villager('v0', -4, -6))
        present(server, 'v0')
        server.say(order('select 4'))
        # Until it has its work: a villager without any opens no screen.
        until, again = time.monotonic() + 300, time.monotonic() + 60
        while not technical_wire.dump(log, 'UpdateTrade', PLAYER):
            if time.monotonic() > until:
                raise RuntimeError('the first villager took no work in five minutes')
            if time.monotonic() > again:
                # One in ten is a nitwit and never takes any.
                again += 60
                server.say('kill @e[name=v0]', f'tp {PLAYER} -8.5 {y} -2.5')
                time.sleep(2)
                server.say(villager('v0', -4, -6))
            time.sleep(8)
            server.say(f'tp {PLAYER} @e[name=v0]', order('interact-named v0'))
            time.sleep(2)
            server.say(order('close-inventory'))
        keep('1-one-villager')
        server.say(*[f'replaceitem entity {PLAYER} slot.inventory {n} stick 64' for n in range(4)], f'tp {PLAYER} @e[name=v0]')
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
        answers = [re.search(r'result: (\w+)', line)[1] for line in technical_wire.dump(log, 'ItemStackResponse', PLAYER) if 'result: ' in line]
        print('the trades were answered', answers, flush=True)
        if answers.count('Success') < 6:
            raise RuntimeError('too few trades for the second tier')
        keep('2-after-the-trades')
        time.sleep(5)
        keep('3-five-seconds-later')
        for n in range(1, 20):
            server.say(*bed(-14 + 3 * (n % 5), y, -9 + 2 * (n // 5)))
        for n in range(1, 10):
            server.say(f'setblock {4 + 2 * (n % 5)} {y} {-8 + 6 * (n // 5)} {JOBS[n]}', villager(f'v{n}', -4 + n % 5, 1 + 2 * (n // 5)))
        server.say(f'setblock 0 {y} 6 bell')
        time.sleep(3)
        present(server, *[f'v{n}' for n in range(10)])
        keep('4-ten-villagers')
        for blow in range(3):
            server.say(f'tp {PLAYER} @e[name=v5]', order('attack-named v5'))
            time.sleep(2)
            keep(f'5-blow-{blow + 1}')
        # The second village: seen once from near, then from between.
        server.say(f'tp {PLAYER} {FAR}.5 {y} 6.5')
        time.sleep(8)
        server.say(*bed(FAR, y, 0), villager('alone', FAR, 3))
        time.sleep(8)
        present(server, 'alone')
        server.say(f'tp {PLAYER} {BETWEEN}.5 {y} 0.5')
        until = time.monotonic() + 60 * minutes
        while time.monotonic() < until:
            time.sleep(60)
            server.say('time query daytime', 'testfor @e[type=iron_golem]', 'testfor @e[type=cat]', 'testfor @e[type=villager_v2]')
            if player.poll() is not None:
                raise RuntimeError(f'the client left, see {log}')
    finally:
        player.terminate()
        player.wait()
        time.sleep(3)


def properties(level: str) -> dict:
    import bds_runtime
    return bds_runtime.base_properties(level, level_type='FLAT', gamemode='survival', difficulty='peaceful', view_distance=14, tick_distance=12,
                                       content_log_console_output_enabled='true', default_player_permission_level='operator', max_players=4)


def visit_fletcher(say) -> None:
    """The first villager's trade screen, for the client's capture."""
    for line in (f'tp {PLAYER} @e[name=v0]', order('interact-named v0')):
        say(line)
        time.sleep(1.5)
    say(order('close-inventory'))
    time.sleep(1)


STANDINGS = [-30, -20, -15, -10, -5, -1, 1, 5, 10, 20, 30]


def patch(world: Path, what: list[str]) -> None:
    import leveldb_append
    records = {key: le_nbt.read(value)[1] for key, value in leveldb_read.read_db(world / 'db').items() if key.startswith((b'VILLAGE_', b'actorprefix'))}
    changes = {}

    def put(key: bytes, name: str, tag: tuple) -> None:
        kind, fields = changes.get(key, records[key])
        changes[key] = (kind, [field for field in fields if field[0] != name] + [(name, tag)])

    home = {}
    for key, tag in records.items():
        if key.endswith(b'_DWELLERS'):
            for role in le_nbt.plain(tag)['Dwellers']:
                home |= {actor['ID']: key.decode().split('_')[-2] for actor in role['actors']}
    for key, tag in records.items():
        if 'dwelling' in what and key.startswith(b'actorprefix') and (village := home.get(le_nbt.plain(tag).get('UniqueID'))):
            put(key, 'DwellingUniqueID', (le_nbt.STRING, village))
        if key.endswith(b'_PLAYERS') and 'players' in what and le_nbt.plain(tag)['Players']:
            put(key, 'Players', (le_nbt.LIST, (le_nbt.COMPOUND, [[('ID', (le_nbt.LONG, 1000 + n)), ('S', (le_nbt.INT, standing))] for n, standing in enumerate(STANDINGS)])))
        if key.endswith(b'_INFO'):
            now = le_nbt.plain(tag)['Tick']
            for name, field, ahead in (('bad', 'BDTime', 12_000), ('good', 'GDTime', 120_000)):
                for when, tick in (('past', now - 10), ('future', now + ahead)):
                    if f'{name}-{when}' in what:
                        put(key, field, (le_nbt.LONG, tick))
    leveldb_append.write(world / 'db', {key: le_nbt.write('', tag) for key, tag in changes.items()})
    print('patched', len(changes), 'records:', *what)


def bds(folder: Path, copy: str, ticks: int, of: str, what: list[str]) -> None:
    import bds_runtime
    world = bds_runtime.SERVER / 'worlds' / copy
    shutil.rmtree(world, ignore_errors=True)
    shutil.copytree(folder / 'worlds' / of, world)
    if what:
        patch(world, what)
    log = folder / f'{copy}.log'
    try:
        with bds_runtime.Bds(properties(copy), log, endstone=False) as server:
            player = client(bds_runtime.ADDR, folder / f'{copy}-client.log')
            try:
                server.wait_for(r'Player Spawned', 60)
                server.command(f'tp {PLAYER} {BETWEEN}.5 {ground(of)} 0.5')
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
            server.say(f'op {PLAYER}', f'tp {PLAYER} {BETWEEN}.5 {ground(copy)} 0.5')
            time.sleep(20)
            server.say('testfor @e[type=iron_golem]', 'testfor @e[type=cat]', 'testfor @e[type=villager_v2]')
            time.sleep(2)
            visit_fletcher(server.say)
        finally:
            player.terminate()
            player.wait()
    print('played', folder / 'worlds' / again)


def dump(world: Path) -> dict[str, list[str]]:
    """Every village record by its key and every actor of a village by its name, a leaf a line; where an actor is, how it moves and the key it is stored under are left out."""
    found = {}
    for key, value in sorted(leveldb_read.read_db(world / 'db').items()):
        if key.startswith(b'VILLAGE_'):
            found[key.decode()] = le_nbt.flat(le_nbt.read(value)[1])
        elif key.startswith(b'actorprefix'):
            tag = le_nbt.read(value)[1]
            record = le_nbt.plain(tag)
            if record.get('identifier') in ('minecraft:villager_v2', 'minecraft:iron_golem', 'minecraft:cat'):
                found[f'{record["identifier"][10:]} {record.get("CustomName") or record.get("UniqueID")}'] = [
                    line for line in le_nbt.flat(tag) if not re.match(r'(Pos|Motion|Rotation|FallDistance|BodyRot|OnGround|Air|internalComponents)\b', line)]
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


def sum_up(one: Path, two: Path) -> None:
    """By kind of record (`INFO`, `POI`, `villager_v2`, ...) and leaf without its numbers: how many leaves are the same, changed, gone and new, and an example of each.
    Lists are compared by what they hold, not by place: POI by its villager and kind, dwellers by their id, offers by what they give."""
    first, second = (named(dump(side)) for side in (one, two))
    table: dict[tuple[str, str], dict] = {}
    for key in dict.fromkeys([*first, *second]):
        kind = key.rsplit('_', 1)[-1] if key.startswith('VILLAGE_') else key.split()[0]
        a, b = first.get(key), second.get(key)
        if a is None or b is None:
            row = table.setdefault((kind, '(the whole record)'), {})
            row.setdefault('gone' if b is None else 'new', []).append(key)
            continue
        for leaf in dict.fromkeys([*a, *b]):
            row = table.setdefault((kind, re.sub(r'\[[^\]]*\]', '[]', leaf)), {})
            what = 'same' if a.get(leaf) == b.get(leaf) else 'gone' if leaf not in b else 'new' if leaf not in a else 'changed'
            row.setdefault(what, []).append(f'{leaf}: {a.get(leaf, "-")} -> {b.get(leaf, "-")}')
    for (kind, leaf), row in sorted(table.items()):
        counts = ', '.join(f'{len(row[what])} {what}' for what in ('same', 'changed', 'gone', 'new') if what in row)
        example = next((row[what][0] for what in ('changed', 'gone', 'new') if what in row), '')
        print(f'{kind} | {leaf} | {counts}' + (f' | {example}' if example else ''))


def named(records: dict[str, list[str]]) -> dict[str, dict[str, str]]:
    """The leaves of each record by path, where a list's number gives way to what tells its elements apart."""
    out = {}
    for key, lines in records.items():
        leaves = dict(line.split(': ', 1) for line in lines)
        names: dict[str, str] = {}
        for path, value in leaves.items():
            if found := re.match(r'(.*Dwellers\[\d+\]\.actors\[)\d+(\])\.ID$', path):
                names[path[:-3]] = f'{found[1]}{value.split()[-1]}{found[2]}'
            elif found := re.match(r'(POI\[)\d+(\])\.VillagerID$', path):
                names[path[:-11]] = f'{found[1]}{value.split()[-1]}{found[2]}'
            elif found := re.match(r'(Players\[)\d+(\])\.ID$', path):
                names[path[:-3]] = f'{found[1]}{value.split()[-1]}{found[2]}'
        out[key] = {next((new + path[len(old):] for old, new in names.items() if path.startswith(old + '.')), path): value for path, value in leaves.items()}
    return out


def villages(world: Path) -> dict:
    """The villages of a world and who lives there, by name: what each villager claims, what the village thinks of players, and its times from the tick it was saved at.
    Of an actor that two servers saved, the record a chunk lists counts; `unlisted` is how many no chunk lists."""
    records = leveldb_read.read_db(world / 'db')
    listed = {value[at:at + 8] for key, value in records.items() if key.startswith(b'digp') for at in range(0, len(value), 8)}
    actors = {key[11:]: le_nbt.plain(le_nbt.read(value)[1]) for key, value in records.items() if key.startswith(b'actorprefix')}
    here = {actor['UniqueID']: actor for key, actor in actors.items() if key in listed}
    name = lambda number: here[number].get('CustomName') or here[number]['identifier'][10:] if number in here else 'not listed'  # noqa: E731
    found: dict[str, dict] = {}
    for key, value in records.items():
        if key.startswith(b'VILLAGE_'):
            *_, number, about = key.decode().split('_')
            found.setdefault(number, {})[about] = le_nbt.plain(le_nbt.read(value)[1])
    spot = lambda instance: None if instance['Skip'] else [instance['Name'], instance['X'], instance['Y'], instance['Z']]  # noqa: E731
    out = {}
    for number, about in sorted(found.items(), key=lambda pair: pair[1]['INFO']['X0']):
        info = about['INFO']
        homes = {name(actor['ID']): here.get(actor['ID'], {}).get('DwellingUniqueID') == number for role in about['DWELLERS']['Dwellers'] for actor in role['actors']}
        out[f'village {len(out)}'] = {
            'bounds': [info[axis] for axis in ('X0', 'Y0', 'Z0', 'X1', 'Y1', 'Z1')], 'BDTime ahead': info['BDTime'] - info['Tick'], 'GDTime ahead': info['GDTime'] - info['Tick'],
            'standings': [player['S'] for player in about['PLAYERS']['Players']],
            'dwellers by role': [sorted(name(actor['ID']) for actor in role['actors']) for role in about['DWELLERS']['Dwellers']],
            'name their village themselves': sum(homes.values()),
            'bed, bell, job site': {name(entry['VillagerID']): [spot(instance) for instance in entry['instances']] for entry in about['POI']['POI']},
        }
    everybody = [actor for actor in here.values() if actor['identifier'] in ('minecraft:villager_v2', 'minecraft:iron_golem', 'minecraft:cat')]
    kinds = {kind: sum(actor['identifier'] == f'minecraft:{kind}' for actor in everybody) for kind in ('villager_v2', 'iron_golem', 'cat')}
    return {**out, 'in the world': kinds, 'actor records': len(actors), 'unlisted': len(actors) - len(here)}


def commit(folder: Path, copies: list[str]) -> None:
    import backlog_tables
    table = {copy: villages(folder / 'worlds' / copy) for copy in copies}
    text = '{\n' + ',\n'.join(f' {json.dumps(copy)}: {json.dumps(row)}' for copy, row in table.items()) + '\n}\n'
    backlog_tables.commit('technical_village_takeover', 'technical/village_takeover.json', text, len(table), [folder / 'worlds' / copy for copy in copies],
                          'tools/bds-sweep/village_world.py: two villages our server made and saved (`village-world`), and what copies of that world hold after BDS 1.26.51 had them open for 200 ticks (`copy200`; '
                          '`copy200again`: a second time) or 6,000 (`copy6000`). `p_dwelling`: with the village\'s id written into each of its actors first; `p_bad`, `p_future`, `p_good`: that, and eleven players with standings '
                          'from -30 to 30, with `BDTime` or `GDTime` past or to come. `native...`: BDS made the village itself, `...-ours`: our server had it open last')
    print(text)


def main() -> None:
    sys.stdout.reconfigure(encoding='utf-8', errors='backslashreplace')
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=['make', 'native', 'bds', 'ours', 'dump', 'diff', 'sum', 'commit'])
    parser.add_argument('what', nargs='+')
    parser.add_argument('--minutes', type=float, default=21)
    parser.add_argument('--ticks', type=int, default=200)
    parser.add_argument('--steps', action='store_true')
    parser.add_argument('--of', default=LEVEL)
    parser.add_argument('--patch', nargs='*', default=[])
    args = parser.parse_args()
    if args.command == 'make':
        make(Path(args.what[0]).resolve(), Path(args.what[1]).resolve(), args.minutes)
    elif args.command == 'native':
        native(Path(args.what[0]).resolve(), args.minutes, args.steps)
    elif args.command == 'bds':
        bds(Path(args.what[0]).resolve(), args.what[1], args.ticks, args.of, args.patch)
    elif args.command == 'ours':
        ours(Path(args.what[0]).resolve(), Path(args.what[1]).resolve(), args.what[2])
    elif args.command == 'commit':
        commit(Path(args.what[0]).resolve(), args.what[1:])
    elif args.command == 'dump':
        for key, leaves in dump(Path(args.what[0])).items():
            print(key, *leaves, sep='\n  ')
    else:
        {'diff': diff, 'sum': sum_up}[args.command](Path(args.what[0]), Path(args.what[1]))


if __name__ == '__main__':
    main()
