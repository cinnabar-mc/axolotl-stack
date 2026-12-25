"""How BDS 1.26.51 handles the Nether and the End, measured on plain BDS with
`bds-sweep-client` players (findings: docs/research/dimensions-bds-1.26.51.md).

    python tools/bds-sweep/dimensions.py travel [--out DIR]

Every subcommand starts BDS on a fresh world of its own in the runtime of
`BDS_RUNTIME` / `BDS_PORT`, plays its steps from the console and keeps, outside
the repository, each client's `NAME/packets.jsonl`, `bds.log` and `phases.json`
in `<runtime>/captures/dimensions-<subcommand>-<UTC>/`. The step names reach
the captures as chat lines (`bds-sweep:mark LABEL`), so a packet's place
between two marks is known. `exchange CAPTURE` prints what went over the wire
between marks, runs of the same packet folded.
"""

from __future__ import annotations

import argparse
import datetime as dt
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import player_script  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
LEVEL = 'bds-sweep-dimensions'
CLIENT = REPO / 'target' / 'debug' / 'bds-sweep-client.exe'
DUMP = REPO / 'target' / 'debug' / 'bds-sweep-dump.exe'
SEED = 12345
PLAYER, OBSERVER = 'BDSSweep', 'BDSObserver'
# Fixed identities: a player that leaves and joins again keeps its data.
UUIDS = {PLAYER: '11111111-2222-4333-8444-555555555501', OBSERVER: '11111111-2222-4333-8444-555555555502'}
# BDS refuses a second login from one address right after another.
LOGIN_GAP_S = 6.5
# How a console command reaches a dimension.
IN = {'overworld': '', 'nether': 'execute in nether run ', 'the_end': 'execute in the_end run '}
# Any answer of /testforblock.
ANSWERED = r'outside of the world|did not match|Successfully found|The block at'
QUIET = ['gamerule domobspawning false', 'gamerule randomtickspeed 0', 'gamerule commandblockoutput false']


class Session(player_script.Run):
    """One BDS session on a world of its own."""

    def __init__(self, label: str, out: Path | None = None, *, world_from: Path | None = None,
                 snapshot: bool = False, **properties: object):
        stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
        directory = (out or bds_runtime.RUNTIME / 'captures' / f'dimensions-{label}-{stamp}').resolve()
        directory.mkdir(parents=True, exist_ok=True)
        self.world = bds_runtime.SERVER / 'worlds' / LEVEL
        self.world_from, self.snapshot = world_from, snapshot
        values = {**player_script.DEFAULTS, 'level-seed': SEED, 'view-distance': 6, 'tick-distance': 4, **properties}
        values = bds_runtime.base_properties(LEVEL, **{k.replace('-', '_'): v for k, v in values.items()})
        super().__init__(directory, CLIENT, bds_runtime.Bds(values, directory / 'bds.log', endstone=False))
        self.last_login = 0.0

    def __enter__(self) -> 'Session':
        if self.world.exists():
            shutil.rmtree(self.world)
        if self.world_from:
            shutil.copytree(self.world_from, self.world)
        self.bds.__enter__()
        self.record('server-started')
        return self

    def __exit__(self, *exc) -> None:
        self.close()
        self.bds.__exit__(*exc)
        if self.world.exists():
            if self.snapshot:
                shutil.rmtree(self.out / 'world', ignore_errors=True)
                shutil.copytree(self.world, self.out / 'world')
            shutil.rmtree(self.world)
        print(f'output {self.out}')

    def join(self, name: str) -> None:
        time.sleep(max(0.0, self.last_login + LOGIN_GAP_S - time.monotonic()))
        self.launch(name, UUIDS.get(name))
        self.last_login = time.monotonic()

    def cmd(self, *lines: str) -> None:
        for line in lines:
            self.step(['cmd', line])

    def order(self, name: str, text: str) -> None:
        self.step(['order', name, text])

    def mark(self, label: str) -> None:
        """A line every client's capture holds at this point."""
        self.record('mark', label=label)
        self.bds.command(player_script.tellraw('@a', f'mark {label}'))

    def ask(self, line: str, pattern: str, timeout: float = 60.0) -> re.Match[str]:
        """A console command and its answer: only lines printed after it count."""
        while not self.bds.lines.empty():
            self.bds.history.append(self.bds.lines.get_nowait())
        seen, self.bds.history = self.bds.history, []
        try:
            self.record('cmd', line=line)
            self.bds.command(line)
            return self.bds.wait_for(pattern, timeout)
        finally:
            self.bds.history = seen + self.bds.history

    def load(self, dimension: str, x: int, z: int, radius: int = 2, timeout: float = 90.0) -> None:
        """Keep a circle of chunks loaded, and wait until they are."""
        name = f'{dimension}_{x}_{z}'.replace('-', 'm')
        self.cmd(f'{IN[dimension]}tickingarea add circle {x} 60 {z} {radius} {name} true')
        reach = 16 * (radius - 1)
        corners = [(0, 0), (-reach, -reach), (reach, reach), (-reach, reach), (reach, -reach)]
        self.await_loaded(dimension, [(x + dx, z + dz) for dx, dz in corners], timeout)

    def load_chunks(self, dimension: str, x0: int, z0: int, x1: int, z1: int) -> None:
        """Keep a rectangle of at most 100 chunks loaded."""
        name = f'{dimension}_{x0}_{z0}'.replace('-', 'm')
        self.cmd(f'{IN[dimension]}tickingarea add {x0 * 16} 0 {z0 * 16} {x1 * 16 + 15} 0 {z1 * 16 + 15} {name} true')

    def await_loaded(self, dimension: str, spots: list[tuple[int, int]], timeout: float = 90.0) -> None:
        """Wait until the blocks at these x, z can be tested."""
        deadline = time.monotonic() + timeout
        for x, z in spots:
            while 'outside of the world' in self.ask(f'{IN[dimension]}testforblock {x} 0 {z} minecraft:barrier',
                                                     ANSWERED).string:
                if time.monotonic() > deadline:
                    raise TimeoutError(f'{dimension} {x},{z} did not load')
                time.sleep(0.5)


def travel(args: argparse.Namespace) -> None:
    """Overworld to Nether to End and back by `/tp`, seen by the player and by
    an observer, with the answer given, late and never; a death in the Nether;
    a rejoin there."""
    with Session('travel', args.out) as s:
        s.cmd(*QUIET, 'gamerule dodaylightcycle true', 'weather rain 100000')
        s.join(OBSERVER)
        s.join(PLAYER)
        s.load('overworld', 0, 0)
        s.load('nether', 100, 100)
        s.load('the_end', 200, 200)
        platform = 'fill {0} {1} {2} {3} {1} {4} minecraft:stone'
        room = 'fill {0} {1} {2} {3} {4} {5} minecraft:air'
        s.cmd('execute in nether run ' + room.format(92, 70, 92, 108, 76, 108),
              'execute in nether run ' + platform.format(92, 69, 92, 108, 108),
              'execute in the_end run ' + platform.format(192, 99, 192, 208, 208),
              'tp BDSSweep 0.5 -60 0.5 0 0', 'tp BDSObserver 4.5 -60 0.5 90 0',
              'summon armor_stand Marker 2 -60 4',
              'execute in nether run summon armor_stand MarkerN 102 70 104',
              'execute in the_end run summon armor_stand MarkerE 202 100 204',
              f'give {PLAYER} diamond_sword', f'effect {PLAYER} night_vision 1000 0 true')
        time.sleep(4)

        def trip(label: str, place: str, wait: float = 8.0, who: str = PLAYER) -> None:
            s.mark(label)
            s.cmd(f'execute as {who} in {place.split()[0]} run tp @s {place.split(None, 1)[1]}')
            time.sleep(wait)

        # At once, with and without the loading screen reports.
        s.order(PLAYER, 'dimension-ack now')
        trip('ow-nether', 'nether 100.5 70 100.5 0 0')
        trip('nether-end', 'the_end 200.5 100 200.5 0 0')
        trip('end-ow', 'overworld 0.5 -60 0.5 0 0')
        s.order(PLAYER, 'loading-screen off')
        trip('ow-nether-noscreen', 'nether 100.5 70 100.5 0 0')
        trip('nether-ow-noscreen', 'overworld 0.5 -60 0.5 0 0')
        s.order(PLAYER, 'loading-screen on')
        # Answered when the blocks have arrived.
        s.order(PLAYER, 'dimension-ack loaded')
        trip('ow-nether-loaded', 'nether 100.5 70 100.5 0 0')
        trip('nether-ow-loaded', 'overworld 0.5 -60 0.5 0 0')
        # Never answered: 40 s, then an answer.
        s.order(PLAYER, 'dimension-ack never')
        trip('ow-nether-never', 'nether 100.5 70 100.5 0 0', 15)
        s.mark('never-hurt')
        s.cmd(f'damage {PLAYER} 1 entity_attack')
        time.sleep(3)
        s.mark('never-walk')
        s.order(PLAYER, 'move 1 0')
        time.sleep(2)
        s.order(PLAYER, 'move 0 0')
        s.mark('never-query')
        s.cmd(f'querytarget {PLAYER}')
        time.sleep(18)
        s.mark('never-done')
        s.order(PLAYER, 'dimension-done')
        time.sleep(8)
        s.mark('never-done-query')
        s.cmd(f'querytarget {PLAYER}')
        time.sleep(1)
        # A second change before the first is answered.
        trip('nether-end-never', 'the_end 200.5 100 200.5 0 0', 3)
        trip('end-ow-pending', 'overworld 0.5 -60 0.5 0 0', 5)
        s.mark('pending-done')
        s.order(PLAYER, 'dimension-done')
        time.sleep(5)
        s.order(PLAYER, 'dimension-ack now')
        # The observer waits in the Nether for the player.
        trip('observer-nether', 'nether 104.5 70 100.5 90 0', who=OBSERVER)
        trip('ow-nether-watched', 'nether 100.5 70 100.5 0 0')
        s.mark('requests')
        for order in ['subchunks-in 0 6 -4 6 1 1', 'subchunks-in 1 6 0 6 1 1', 'subchunks-in 1 6 -1 6 1 1',
                      'subchunks-in 1 6 8 6 1 1', 'subchunks-in 2 6 0 6 1 1', 'subchunks-in 1 90 0 90 1 1',
                      'subchunks-in 7 6 0 6 1 1']:
            s.order(PLAYER, order)
            time.sleep(0.5)
        # A death in the Nether, seen by the observer there.
        s.mark('death-nether')
        s.cmd(f'kill {PLAYER}')
        time.sleep(10)
        # A far, unloaded place.
        trip('ow-nether-far', 'nether 2000.5 70 2000.5 0 0', 10)
        trip('back-near', 'nether 100.5 70 100.5 0 0', 5)
        # Weather and time while there.
        s.mark('weather-clear')
        s.cmd('weather clear')
        time.sleep(2)
        s.mark('weather-thunder')
        s.cmd('weather thunder 100000')
        time.sleep(2)
        s.mark('time-set')
        s.cmd('time set 13000')
        time.sleep(2)
        s.mark('difficulty')
        s.cmd('difficulty hard')
        time.sleep(2)
        # Leave and join again in the Nether.
        s.mark('quit-nether')
        s.step(['quit', PLAYER])
        time.sleep(1)
        shutil.move(s.out / PLAYER, s.out / f'{PLAYER}-1')
        s.join(PLAYER)
        time.sleep(8)
        s.mark('end')
        time.sleep(1)


# Chunk rectangles (x0, z0, x1, z1) of the reference world: 16 x 16 around
# each origin, and patches further out for other biomes and islands.
TERRAIN = {
    'nether': [(-8, -8, 7, -3), (-8, -2, 7, 3), (-8, 4, 7, 7), (40, 40, 47, 47), (-60, 20, -53, 27)],
    'the_end': [(-8, -8, 7, -3), (-8, -2, 7, 3), (-8, 4, 7, 7), (64, 0, 73, 7), (-80, -70, -73, -63)],
}


def terrain(args: argparse.Namespace) -> None:
    """The Nether and the End BDS generates at the seed, saved."""
    with Session('terrain', args.out, snapshot=True, level_type='DEFAULT') as s:
        s.cmd(*QUIET, 'gamerule dofiretick false')
        areas = [(dimension, *area) for dimension, areas in TERRAIN.items() for area in areas]
        for area in areas:
            s.load_chunks(*area)
        for dimension, x0, z0, x1, z1 in areas:
            s.await_loaded(dimension, [(x * 16, z * 16) for x in range(x0, x1 + 1) for z in range(z0, z1 + 1)], 400)
        # BDS saves a chunk for certain only once a block in it changed: its
        # top layer, set to glass and back (the Nether's is all bedrock at
        # y 127, the End's air at y 255).
        for dimension, x0, z0, x1, z1 in areas:
            y, block = {'nether': (127, 'bedrock'), 'the_end': (255, 'air')}[dimension]
            s.cmd(*(f'{IN[dimension]}fill {x0 * 16} {y} {z0 * 16} {x1 * 16 + 15} {y} {z1 * 16 + 15} {name}'
                    for name in ('glass', block)))
        s.await_loaded('nether', [(0, 0)])
        s.cmd('tickingarea remove_all', 'execute in nether run tickingarea remove_all',
              'execute in the_end run tickingarea remove_all')
        time.sleep(30)


# What a frame test builds, relative to the frame's bottom left inner cell,
# with the frame's width along `axis`.
def frame(s: Session, dimension: str, at: tuple[int, int, int], axis: str, width: int, height: int, *,
          block: str = 'obsidian', corners: bool = True, swaps: dict[tuple[int, int], str] | None = None) -> None:
    """A portal frame around `width` x `height` cells; `swaps` replaces frame
    or inner cells (across, up)."""
    def spot(across: int, up: int) -> str:
        x, y, z = at
        return f'{x + across} {y + up} {z}' if axis == 'x' else f'{x} {y + up} {z + across}'

    run = IN[dimension]
    s.cmd(f'{run}fill {spot(-1, -1)} {spot(width, height)} {block}', f'{run}fill {spot(0, 0)} {spot(width - 1, height - 1)} air')
    if not corners:
        s.cmd(*(f'{run}setblock {spot(a, u)} air' for a in (-1, width) for u in (-1, height)))
    s.cmd(*(f'{run}setblock {spot(a, u)} {name}' for (a, u), name in (swaps or {}).items()))


# Frame tests: name, axis, width, height, options, where fire is set (across,
# up), or another way to light it.
FRAMES = [
    *((f'{w}x{h}', 'x', w, h, {}, (0, 0)) for w, h in
      [(1, 3), (2, 2), (2, 3), (3, 2), (3, 3), (4, 5), (2, 21), (21, 3), (21, 21), (22, 3), (2, 22), (22, 22)]),
    ('2x3-z', 'z', 2, 3, {}, (0, 0)),
    ('4x5-z', 'z', 4, 5, {}, (1, 0)),
    ('no-corners', 'x', 2, 3, {'corners': False}, (0, 0)),
    ('no-corners-z', 'z', 3, 4, {'corners': False}, (0, 0)),
    ('crying', 'x', 2, 3, {'block': 'crying_obsidian'}, (0, 0)),
    ('one-crying-side', 'x', 2, 3, {'swaps': {(-1, 1): 'crying_obsidian'}}, (0, 0)),
    ('crying-corner', 'x', 2, 3, {'swaps': {(-1, -1): 'crying_obsidian'}}, (0, 0)),
    ('gap-side', 'x', 2, 3, {'swaps': {(2, 1): 'air'}}, (0, 0)),
    ('gap-top', 'x', 2, 3, {'swaps': {(1, 3): 'stone'}}, (0, 0)),
    ('fire-right', 'x', 4, 5, {}, (3, 0)),
    ('fire-middle', 'x', 4, 5, {}, (2, 2)),
    ('fire-top', 'x', 4, 5, {}, (1, 4)),
    ('fire-side', 'x', 4, 5, {}, (0, 3)),
    ('torch-inside', 'x', 4, 5, {'swaps': {(2, 0): 'torch'}}, (0, 0)),
    ('stone-inside', 'x', 4, 5, {'swaps': {(2, 2): 'stone'}}, (0, 0)),
    ('water-inside', 'x', 2, 3, {'swaps': {(1, 2): 'water'}}, (0, 0)),
    ('fire-inside', 'x', 3, 3, {'swaps': {(2, 0): 'fire'}}, (0, 0)),
    ('soul-fire', 'x', 2, 3, {}, 'soul_fire'),
    ('lightning', 'x', 2, 3, {}, 'lightning'),
    ('dispensed-flint', 'x', 2, 3, {}, 'flint_and_steel'),
    ('dispensed-charge', 'x', 2, 3, {}, 'fire_charge'),
    ('lava', 'x', 2, 3, {'swaps': {(0, 0): 'lava'}}, 'lava'),
    ('portal-alone', 'x', 2, 3, {'corners': False, 'swaps': {(-1, 1): 'air', (1, 1): 'portal'}}, None),
    ('portal-set', 'x', 2, 3, {'swaps': {(0, 0): 'portal ["portal_axis"="x"]'}}, None),
]


def frames(args: argparse.Namespace) -> None:
    """Which obsidian frames light, by what, and what breaks a lit portal;
    read from the saved world by `frames-table`."""
    with Session('frames', args.out, snapshot=True) as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        s.load_chunks('overworld', 0, 0, 9, 9)
        s.load_chunks('nether', 0, 0, 1, 1)
        s.load_chunks('the_end', 60, 60, 61, 61)
        s.await_loaded('overworld', [(x * 16, z * 16) for x in range(10) for z in range(10)])
        s.await_loaded('nether', [(0, 0), (31, 31)])
        s.await_loaded('the_end', [(960, 960), (991, 991)])
        for name, axis, width, height, options, light in FRAMES:
            place(s, 'overworld', frame_cell(name), axis, width, height, options, light)
        s.cmd('execute in nether run fill 2 60 2 29 70 29 air')
        place(s, 'nether', (4, 61, 4), 'x', 2, 3, {}, (0, 0))
        place(s, 'nether', (4, 61, 10), 'z', 2, 3, {}, (0, 0))
        place(s, 'the_end', (964, 100, 964), 'x', 2, 3, {}, (0, 0))
        time.sleep(3)
        # One more lit frame per way to break it.
        for index, (what, line) in enumerate(BREAKS):
            at = break_cell(index)
            place(s, 'overworld', at, 'x', 2, 3, {}, (0, 0))
        time.sleep(3)
        for index, (what, line) in enumerate(BREAKS):
            x, y, z = break_cell(index)
            s.cmd(re.sub(r'\{(\S+) (\S+) (\S+)\}', lambda m: f'{x + int(m[1])} {y + int(m[2])} {z + int(m[3])}', line))
        time.sleep(5)


BREAKS = [
    ('none', 'testforblock {0 0 0} portal'),
    ('corner', 'setblock {-1 -1 0} air'),
    ('side', 'setblock {-1 1 0} air'),
    ('top', 'setblock {1 3 0} air'),
    ('bottom', 'setblock {0 -1 0} air'),
    ('side-crying', 'setblock {-1 1 0} crying_obsidian'),
    ('side-stone', 'setblock {2 0 0} stone'),
    ('portal-air', 'setblock {1 1 0} air'),
    ('portal-stone', 'setblock {1 1 0} stone'),
    ('portal-water', 'setblock {0 2 0} water'),
    ('water-beside', 'setblock {0 0 1} water'),
    ('water-flows', 'setblock {0 1 2} flowing_water'),
    ('stone-beside', 'setblock {0 0 1} stone'),
    ('axis-z-inside', 'setblock {0 0 0} portal ["portal_axis"="z"]'),
    ('axis-unknown-inside', 'setblock {0 0 0} portal ["portal_axis"="unknown"]'),
]


def frame_cell(name: str) -> tuple[int, int, int]:
    """Bottom left inner cell of a frame test: rows 5 blocks apart, 28 wide columns."""
    index = [case[0] for case in FRAMES].index(name)
    return 3 + 28 * (index % 5), -60, 4 + 16 * (index // 5)


def break_cell(index: int) -> tuple[int, int, int]:
    return 4 + 9 * index, -60, 150


def place(s: Session, dimension: str, at: tuple[int, int, int], axis: str, width: int, height: int,
          options: dict, light: object) -> None:
    frame(s, dimension, at, axis, width, height, **options)
    x, y, z = at
    run = IN[dimension]
    if isinstance(light, tuple):
        across, up = light
        x, y, z = (x + across, y + up, z) if axis == 'x' else (x, y + up, z + across)
        s.cmd(f'{run}setblock {x} {y} {z} fire')
    elif light == 'soul_fire':
        s.cmd(f'{run}setblock {x} {y} {z} soul_fire')
    elif light == 'lightning':
        s.cmd(f'{run}summon lightning_bolt {x} {y} {z}')
    elif light in ('flint_and_steel', 'fire_charge'):
        s.cmd(f'{run}setblock {x} {y} {z + 1} dispenser ["facing_direction"=2]',
              f'{run}replaceitem block {x} {y} {z + 1} slot.container 0 {light}',
              f'{run}setblock {x + 1} {y} {z + 1} redstone_block')


# Actors put into a lit portal, by summon id; `item` is dropped by a loot
# table. The second wave fights or destroys, so it goes alone.
TRAVELLERS = [
    ['item', 'xp_orb', 'armor_stand', 'minecart', 'chest_minecart', 'hopper_minecart', 'tnt_minecart',
     'command_block_minecart', 'boat', 'chest_boat', 'cow', 'pig', 'chicken', 'sheep', 'villager_v2', 'iron_golem',
     'snow_golem', 'creeper', 'skeleton', 'zombie', 'enderman', 'piglin', 'piglin_brute', 'zombie_pigman', 'blaze',
     'hoglin', 'strider', 'bat', 'bee', 'horse', 'wolf', 'slime', 'magma_cube', 'shulker', 'arrow', 'snowball', 'tnt',
     'ender_crystal', 'allay', 'camel', 'cod', 'squid', 'wandering_trader', 'vex', 'evocation_illager'],
    ['ghast', 'happy_ghast', 'ravager', 'elder_guardian', 'warden'], ['wither'], ['ender_dragon'],
]


def travellers(args: argparse.Namespace) -> None:
    """Which actors a nether portal takes, how soon, and whether they come
    back."""
    with Session('travellers', args.out, snapshot=True) as s:
        s.cmd(*QUIET, 'gamerule tntexplodes false', 'gamerule mobgriefing false')
        s.load_chunks('overworld', 0, 0, 9, 9)
        s.load_chunks('nether', -2, -2, 5, 5)
        s.await_loaded('overworld', [(x * 16, z * 16) for x in range(10) for z in range(10)])
        s.await_loaded('nether', [(x * 16, z * 16) for x in range(-2, 6) for z in range(-2, 6)], 200)
        for wave, kinds in enumerate(TRAVELLERS):
            s.mark(f'wave{wave}')
            for index, kind in enumerate(kinds):
                x, z = 6 + 16 * (index % 9), 8 + 16 * (index // 9) + 96 * (wave > 0)
                place(s, 'overworld', (x, -60, z), 'x', 2, 3, {}, (0, 0))
            time.sleep(2)
            for index, kind in enumerate(kinds):
                x, z = 6 + 16 * (index % 9), 8 + 16 * (index // 9) + 96 * (wave > 0)
                if kind == 'item':
                    s.cmd(f'loot spawn {x + 1}.0 -60 {z}.5 loot "entities/cow"')
                else:
                    s.cmd(f'summon {kind} N_{kind} {x + 1}.0 -60 {z}.5')
            for step in range(80 if wave == 0 else 20):
                for dimension in ('overworld', 'nether'):
                    s.ask(f'{IN[dimension]}testfor @e[type=!player]', r'Found|No targets')
                time.sleep(0.25)
            for kind in kinds:
                for dimension in ('overworld', 'nether'):
                    s.ask(f'{IN[dimension]}querytarget @e[type={kind}]', r'Target data|No targets|ERROR')
            s.cmd('kill @e[type=!player]', 'execute in nether run kill @e[type=!player]')
            time.sleep(1)
            s.cmd('kill @e[type=!player]', 'execute in nether run kill @e[type=!player]')
            time.sleep(1)


# ---------------------------------------------------------------- reading


LINE = re.compile(r'^(\d+) (\d+) (c2s|s2c) (\S+) (.*)$')


def packets(capture: Path, *options: str) -> list[tuple[int, int, str, str, str]]:
    """The decoded packets of a capture: input tick, milliseconds, direction,
    name, fields (`bds-sweep-dump`)."""
    path = capture if capture.is_file() else capture / 'packets.jsonl'
    out = subprocess.run([str(DUMP), str(path), '--input-tick', *options], capture_output=True, check=True)
    rows = []
    for line in out.stdout.decode('utf-8', 'replace').splitlines():
        if match := LINE.match(line):
            tick, ms, way, name, fields = match.groups()
            rows.append((int(tick), int(ms), way, name.removesuffix('Packet'), fields))
    return rows


MARK = re.compile(r'bds-sweep:mark ([\w-]+)')
NOISE = {'PlayerAuthInput', 'NetworkStackLatency'}


def exchange(args: argparse.Namespace) -> None:
    """Prints a capture between marks, runs of one packet folded."""
    label, run = None, None
    rows = packets(args.capture)
    hide = NOISE | set(filter(None, (args.hide or '').split(',')))
    start = 0

    def flush() -> None:
        nonlocal run
        if run:
            tick, ms, way, name, fields, count, last = run
            many = f' x{count} (to {last - start} ms)' if count > 1 else ''
            print(f'  {ms - start:6} t{tick} {way} {name}{many} {fields[:args.width]}')
        run = None

    for tick, ms, way, name, fields in rows:
        if name == 'Text' and (match := MARK.search(fields)):
            flush()
            label, start = match[1], ms
            if not args.mark or label in args.mark.split(','):
                print(f'== {label} (t{tick}, {ms} ms)')
            continue
        if args.mark and label not in args.mark.split(',') or name in hide:
            continue
        if run and run[2:4] == (way, name) and not args.unfold:
            run = (*run[:5], run[5] + 1, ms)
            continue
        flush()
        run = (tick, ms, way, name, fields, 1, ms)
    flush()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name, run in {'travel': travel, 'terrain': terrain, 'frames': frames,
                      'travellers': travellers}.items():
        command = commands.add_parser(name, help=run.__doc__)
        command.add_argument('--out', type=Path)
        command.set_defaults(run=run)
    command = commands.add_parser('exchange', help=exchange.__doc__)
    command.add_argument('capture', type=Path)
    command.add_argument('--mark', help='only these marks (comma separated)')
    command.add_argument('--hide', help='packets to leave out (comma separated)')
    command.add_argument('--unfold', action='store_true')
    command.add_argument('--width', type=int, default=220)
    command.set_defaults(run=exchange)
    args = parser.parse_args()
    args.run(args)
    return 0


if __name__ == '__main__':
    sys.exit(main())
