"""When a world sends its wandering trader, and what its record holds after each look (session M13, "Sent by the world").

    python tools/bds-sweep/trader_visits.py --out FILE [--looks DAYS,COMING,ONLINE,TIMES_...] [--stay SECONDS] [--ahead TICKS] [--near bell|bed|home|village|'far bell'] [--second SECONDS]
    python tools/bds-sweep/trader_visits.py --out FILE --commit     writes crates/unastar-data/data/measured/technical/trader_visits.json

A world looks for a trader once in 24,000 ticks. Its record `schedulerWT` says when (`nextWTSpawnCheckTick`), how many days it counted (`daysSinceLastWTSpawn`) and
whether one is on its way (`isSpawningWT`). Here every look is a copy of the same flat world with that record written so that the look comes a few seconds after the
player: BDS starts on it, the player stands at its spawn, the traders are asked for, and the record is read out of the stopped world. A look is one line of FILE:
its DAYS, COMING and ONLINE, how long the player stayed (`--stay`, until one is there) and what stands near it, the traders and llamas with their places from the player's, and the record as it is then. FILE grows: a stopped run goes on.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import le_nbt  # noqa: E402
import level_data  # noqa: E402
import leveldb_append  # noqa: E402
import leveldb_read  # noqa: E402

LEVEL, KEY = 'bds-sweep-visits', b'schedulerWT'
CLIENT = Path(os.environ.get('BDS_SWEEP_BIN', 'target/release')).resolve() / 'bds-sweep-client.exe'
PLAYER = 'BDSSweep'
# From the start of BDS on: the player is in the world by then.
AHEAD = 160
LOOKS = '3,1,1,2 3,0,0,3 3,1,0,2 0,0,1,5 3,0,1,40 100,0,1,20'


def record(world: Path) -> dict | None:
    value = leveldb_read.read_db(world / 'db').get(KEY)
    return value and le_nbt.plain(le_nbt.read(value)[1])


def session(world: Path, log: Path, act, online: bool) -> object:
    properties = bds_runtime.base_properties(LEVEL, level_type='FLAT', gamemode='survival', difficulty='normal', default_player_permission_level='operator')
    with bds_runtime.Bds(properties, log, endstone=False) as bds:
        player = None
        if online:
            out = log.with_name('client.log').open('a', encoding='utf-8')
            player = subprocess.Popen([str(CLIENT), '--addr', bds_runtime.ADDR, '--name', PLAYER], stdout=out, stderr=subprocess.STDOUT)
        try:
            if online:
                bds.wait_for(r'Player Spawned', 60)
            return act(bds)
        finally:
            if player:
                player.terminate()
                player.wait()


def places(bds: bds_runtime.Bds, kind: str) -> list[list[float]]:
    """Where every actor of a kind is: BDS says where it teleports each to."""
    while not bds.lines.empty():
        bds.history.append(bds.lines.get_nowait())
    seen = len(bds.history)
    bds.command(f'execute as @e[type={kind}] at @s run tp @s ~ ~ ~')
    # A line that comes after the answers.
    bds.command('time query day')
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline and not any('ay is' in line or 'Day' in line for line in bds.history[seen:]):
        time.sleep(0.05)
        while not bds.lines.empty():
            bds.history.append(bds.lines.get_nowait())
    return [[float(number) for number in found.groups()] for line in bds.history[seen:] if (found := re.search(r'Teleported .+? to (-?[\d.]+), (-?[\d.]+), (-?[\d.]+)', line))]


NEAR = {
    '': [],
    'bell': ['setblock 6 -60 6 bell'],
    'bed': ['setblock 6 -60 6 bed ["direction"=3,"head_piece_bit"=false]', 'setblock 7 -60 6 bed ["direction"=3,"head_piece_bit"=true]'],
}
NEAR['home'] = NEAR['bed'] + ['summon villager 5 -60 8']
# The bell beside the bed, and far from it: where does the trader come then?
NEAR['village'] = NEAR['home'] + ['setblock 9 -60 6 bell']
NEAR['far bell'] = NEAR['home'] + ['setblock 36 -60 6 bell']


def look(base: Path, world: Path, log: Path, days: int, coming: int, online: int, stay: float, near: str, ahead: int) -> dict:
    shutil.rmtree(world, ignore_errors=True)
    shutil.copytree(base, world)
    now = le_nbt.get(level_data.read_level_dat(world / 'level.dat')[1], 'currentTick')[1]
    written = (le_nbt.COMPOUND, [('daysSinceLastWTSpawn', (le_nbt.INT, days)), ('isSpawningWT', (le_nbt.BYTE, coming)), ('nextWTSpawnCheckTick', (le_nbt.LONG, now + ahead))])
    leveldb_append.write(world / 'db', {KEY: le_nbt.write('', written)})

    def act(bds: bds_runtime.Bds) -> dict:
        started, came = time.monotonic(), None
        for line in NEAR[near]:
            bds.command(line)
        if not stay:
            time.sleep(ahead / 20 + 1)
        while time.monotonic() - started < stay:
            if places(bds, 'wandering_trader'):
                came = round(time.monotonic() - started, 1)
                break
            time.sleep(0.5)
        [at] = (places(bds, 'player') or [[0, 0, 0]]) if online else [[0, 0, 0]]
        from_player = lambda kind: [[round(a - b, 2) for a, b in zip(place, at)] for place in places(bds, kind)]  # noqa: E731
        return {**({'stay': stay, 'near': near, 'came after': came} if stay else {}), 'traders': from_player('wandering_trader'), 'llamas': from_player('trader_llama'), 'at': at}

    seen = session(world, log, act, bool(online))
    after = record(world)
    if after:
        after['nextWTSpawnCheckTick'] -= now
    return {'days': days, 'coming': coming, 'online': online, **({'ahead': ahead} if ahead != AHEAD else {}), **seen, 'after': after, 'played': le_nbt.get(level_data.read_level_dat(world / 'level.dat')[1], 'currentTick')[1] - now}


def second(world: Path, log: Path, stay: float) -> dict:
    """The same world once more, with a trader in it and another one announced whose look is far off: who is there, second by second."""
    now = le_nbt.get(level_data.read_level_dat(world / 'level.dat')[1], 'currentTick')[1]
    kind, fields = le_nbt.read(leveldb_read.read_db(world / 'db')[KEY])[1]
    changed = {'daysSinceLastWTSpawn': (le_nbt.INT, 3), 'isSpawningWT': (le_nbt.BYTE, 1), 'nextWTSpawnCheckTick': (le_nbt.LONG, now + 200_000)}
    leveldb_append.write(world / 'db', {KEY: le_nbt.write('', (kind, [(name, changed.get(name, tag)) for name, tag in fields]))})
    before = record(world)

    def act(bds: bds_runtime.Bds) -> list:
        started, rows = time.monotonic(), []
        while time.monotonic() - started < stay:
            there = [len(places(bds, 'wandering_trader')), len(places(bds, 'trader_llama'))]
            if not rows or rows[-1][1:] != there:
                rows.append([round(time.monotonic() - started, 1), *there])
            time.sleep(0.5)
        return rows

    rows = session(world, log, act, True)
    after = record(world)
    for one in (before, after):
        one['nextWTSpawnCheckTick'] -= now
    ids = sorted((actor['identifier'][10:], actor['UniqueID']) for key, value in leveldb_read.read_db(world / 'db').items() if key.startswith(b'actorprefix')
                 and (actor := le_nbt.plain(le_nbt.read(value)[1]))['identifier'] in ('minecraft:wandering_trader', 'minecraft:trader_llama'))
    return {'record before': before, 'seconds, traders, llamas': rows, 'record after': after, 'saved then': ids}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--looks', default=LOOKS)
    parser.add_argument('--stay', type=float, default=0)
    parser.add_argument('--commit', action='store_true')
    parser.add_argument('--second', type=float, default=0, help='with a trader there: announce another one and watch for so many seconds')
    parser.add_argument('--ahead', type=int, default=AHEAD, help='ticks to the next look')
    parser.add_argument('--near', choices=NEAR, default='')
    args = parser.parse_args()
    if args.commit:
        import backlog_tables
        looks = [json.loads(line) for line in args.out.read_text(encoding='utf-8').splitlines()]
        text = '{\n "looks": [\n' + ',\n'.join('  ' + json.dumps(look) for look in looks) + '\n ]\n}\n'
        backlog_tables.commit('technical_trader_visits', 'technical/trader_visits.json', text, len(looks), [args.out],
                              'tools/bds-sweep/trader_visits.py: a flat world whose record `schedulerWT` was written before each start: `days` without a trader, `coming`: one is announced, the next look `ahead` ticks away (160 without it). '
                              '`online`: a player at the spawn point; `near`: what was put there (`home`: a bed and a villager, `village`: with a bell 9 blocks away, `far bell`: 36). `stay`: how many seconds the traders were asked for, '
                              '`came after`: when one was there. Places from the player\'s. `after`: the record BDS saved, its next look counted from the start, `played` ticks later')
        print(len(looks), 'looks,', len(text) // 1024, 'KB')
        return
    args.out.parent.mkdir(parents=True, exist_ok=True)
    worlds = bds_runtime.SERVER / 'worlds'
    base, world, log = worlds / f'{LEVEL}-base', worlds / LEVEL, args.out.with_suffix('.log')
    try:
        if not base.exists():
            shutil.rmtree(world, ignore_errors=True)

            def rules(bds: bds_runtime.Bds) -> None:
                for line in ('gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'time set noon'):
                    bds.command(line)
                time.sleep(2)
            session(world, log, rules, True)
            print('a fresh world holds', record(world), flush=True)
            shutil.copytree(world, base)
        done = [json.loads(line) for line in args.out.read_text(encoding='utf-8').splitlines()] if args.out.exists() else []
        for text in re.split(r'[ _]', args.looks):
            days, coming, online, times = map(int, text.split(','))
            for _ in range(times - sum((one['days'], one['coming'], one['online'], one.get('stay', 0), one.get('near', ''), one.get('ahead', AHEAD)) == (days, coming, online, args.stay, args.near, args.ahead) and bool(args.second) == ('second' in one) for one in done)):
                row = look(base, world, log, days, coming, online, args.stay, args.near, args.ahead)
                if args.second and row['traders']:
                    row['second'] = second(world, log, args.second)
                with args.out.open('a', encoding='utf-8') as out:
                    out.write(json.dumps(row) + '\n')
                print(json.dumps(row), flush=True)
    finally:
        shutil.rmtree(world, ignore_errors=True)
        shutil.rmtree(base, ignore_errors=True)


if __name__ == '__main__':
    main()
