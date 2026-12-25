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
import json
import math
import os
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
BUILT = Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'debug'))
CLIENT = BUILT / 'bds-sweep-client.exe'
DUMP = BUILT / 'bds-sweep-dump.exe'
SEED = 12345
PLAYER, OBSERVER, WATCHER = 'BDSSweep', 'BDSObserver', 'BDSWatcher'
# Fixed identities: a player that leaves and joins again keeps its data.
UUIDS = {name: f'11111111-2222-4333-8444-55555555550{i}' for i, name in enumerate(
    [PLAYER, OBSERVER, WATCHER, 'Crimson', 'Wastes', 'SoulSand', 'Basalt', 'Warped'], 1)}
# BDS refuses a second login from one address right after another.
LOGIN_GAP_S = 6.5
# How a console command reaches a dimension.
IN = {'overworld': '', 'nether': 'execute in nether run ', 'the_end': 'execute in the_end run '}
# Any answer of /testforblock.
ANSWERED = r'outside of the world|did not match|Successfully found|The block at'
# Any answer of /querytarget.
TARGETS = r'Target data|No targets|ERROR'
# Orders looked up in the client's log (Session.order).
CHECKED = {'dimension-ack', 'dimension-done', 'dimension-stay', 'loading-screen', 'screen-start', 'screen-done', 'credits-done'}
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
        # Before the old world goes: it may be the one a running session uses.
        if bds_runtime.bds_processes():
            raise RuntimeError(f'a BDS runs from {bds_runtime.SERVER}: one session at a time')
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
        """An order by chat. A client skips one it does not understand in silence,
        so those that a result hangs on are looked up in its log."""
        if text.split()[0] not in CHECKED:
            self.step(['order', name, text])
            return
        start = (self.out / f'{name}.log').stat().st_size
        # The full stop keeps the message's end off the last word.
        self.step(['order', name, f'{text} .'])
        if not logged(self, name, r'\border \w', start, 5):
            raise RuntimeError(f'{name} did not take the order {text}')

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
    """The exchange of a dimension change (Q1): Overworld to Nether to End and
    back, twice, by `/tp`, with one onlooker at the start and one at the
    target."""
    with Session('travel', args.out) as s:
        stage(s)
        for lap in (1, 2):
            trip(s, f'ow-nether-{lap}', PLAYER, NETHER)
            trip(s, f'nether-end-{lap}', PLAYER, END)
            trip(s, f'end-ow-{lap}', PLAYER, HOME)
        # The same with the target loaded by nobody.
        trip(s, 'ow-nether-far', PLAYER, 'nether 2000.5 70 2000.5 0 0')
        trip(s, 'nether-near', PLAYER, NETHER)
        # A change of place without one of dimension, for comparison.
        trip(s, 'nether-nether', PLAYER, 'nether 2000.5 70 2000.5 0 0')
        trip(s, 'nether-ow', PLAYER, HOME)
        s.mark('end')
        time.sleep(1)


HOME, NETHER, END = 'overworld 0.5 -60 0.5 0 0', 'nether 0.5 100 0.5 0 0', 'the_end 500.5 100 500.5 0 0'


def stage(s: Session, *, onlookers: bool = True) -> None:
    """The player of Q1: noon, rain, a helmet, Speed II, 13 health, a spawn
    point; `BDSObserver` 5 blocks away and `BDSWatcher` at the target."""
    s.cmd(*QUIET, 'gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'gamerule naturalregeneration false',
          'time set noon', 'weather rain 1000000')
    s.load('overworld', 0, 0)
    s.load('nether', 0, 0)
    s.load('the_end', 500, 500)
    # Closed in: the rock around may hold lava.
    s.cmd('execute in nether run fill -9 98 -9 9 107 9 glass', 'execute in nether run fill -8 100 -8 8 106 8 air',
          'execute in nether run fill -8 99 -8 8 99 8 stone',
          'execute in the_end run fill 492 99 492 508 99 508 stone', 'execute in the_end run setblock 516 255 500 stone')
    for name in ([OBSERVER, WATCHER] if onlookers else []) + [PLAYER]:
        s.join(name)
        # Clients without dimensions skip refused sub-chunks after this.
        s.order(name, 'subchunks 0 0 0 0 1')
    s.cmd('tp BDSObserver 5.5 -60 0.5 90 0', f'execute as {WATCHER} in nether run tp @s 5.5 100 0.5 90 0',
          f'tp {PLAYER} 0.5 -60 0.5 0 0', f'spawnpoint {PLAYER} 10 -60 10', f'effect {PLAYER} speed 600 1',
          f'replaceitem entity {PLAYER} slot.armor.head 0 iron_helmet', f'give {PLAYER} diamond_sword',
          f'damage {PLAYER} 7 void')
    time.sleep(6)


def trip(s: Session, label: str, who: str, place: str, wait: float = 8.0) -> None:
    dimension, spot = place.split(None, 1)
    s.mark(label)
    s.cmd(f'execute as {who} in {dimension} run tp @s {spot}')
    time.sleep(wait)


def answer(s: Session, when: str) -> None:
    """When the player answers dimension changes from now on."""
    s.order(PLAYER, f'dimension-ack {when}')


def answers(args: argparse.Namespace) -> None:
    """Clients that answer a dimension change badly (Q3)."""
    with Session('answers', args.out) as s:
        stage(s)

        def poke(label: str) -> None:
            """Whether BDS hurts the player, moves it, and knows where it is."""
            s.mark(f'{label}-hurt')
            s.cmd(f'damage {PLAYER} 1 entity_attack')
            time.sleep(2)
            s.mark(f'{label}-walk')
            s.order(PLAYER, 'move 1 0')
            time.sleep(1.5)
            s.order(PLAYER, 'move 0 0')
            s.mark(f'{label}-query')
            s.cmd(f'querytarget {PLAYER}')
            time.sleep(1)

        # (a) Never answered, for a minute; then an answer after all.
        answer(s, 'never')
        trip(s, 'a-never', PLAYER, NETHER, 6)
        poke('a')
        s.mark('a-old-dimension-requests')
        s.order(PLAYER, 'subchunks-in 0 0 -4 0 1 1')
        s.order(PLAYER, 'subchunks-in 1 0 6 0 1 1')
        time.sleep(45)
        s.mark('a-late')
        s.order(PLAYER, 'dimension-done')
        time.sleep(5)
        poke('a-late')
        # A second change while the first waits for its answer.
        trip(s, 'a-end', PLAYER, END, 3)
        trip(s, 'a-end-home', PLAYER, HOME, 5)
        s.mark('a-end-done')
        s.order(PLAYER, 'dimension-done')
        time.sleep(5)
        # (b) After 200 ticks.
        answer(s, '200')
        trip(s, 'b-late', PLAYER, NETHER, 16)
        answer(s, 'now')
        trip(s, 'b-home', PLAYER, HOME)
        # (c) The acknowledgement without a loading screen.
        s.order(PLAYER, 'loading-screen off')
        trip(s, 'c-no-screen', PLAYER, NETHER)
        trip(s, 'c-home', PLAYER, HOME)
        # (d) A loading screen without the acknowledgement.
        answer(s, 'never')
        s.order(PLAYER, 'loading-screen on')
        trip(s, 'd-no-ack', PLAYER, NETHER, 3)
        s.order(PLAYER, 'screen-done')
        time.sleep(8)
        poke('d')
        s.order(PLAYER, 'dimension-done')
        time.sleep(3)
        answer(s, 'now')
        # The answer once the blocks are there, as a client that loads first.
        answer(s, 'loaded')
        trip(s, 'loaded-home', PLAYER, HOME)
        trip(s, 'loaded', PLAYER, NETHER)
        answer(s, 'now')
        # Requests that name another dimension, or lie outside of this one.
        for label, order in {'req-overworld': '0 0 -4 0', 'req-own': '1 0 0 0', 'req-below': '1 0 -1 0',
                             'req-top': '1 0 7 0', 'req-above': '1 0 8 0', 'req-end': '2 0 0 0', 'req-far': '1 90 0 90',
                             'req-unknown': '7 0 0 0'}.items():
            s.mark(label)
            s.order(PLAYER, f'subchunks-in {order} 1 1')
            time.sleep(1)
        # (e) Inputs that keep the old position.
        s.order(PLAYER, 'dimension-stay on')
        trip(s, 'e-stay', PLAYER, HOME, 6)
        s.mark('e-query')
        s.cmd(f'querytarget {PLAYER}')
        time.sleep(1)
        s.order(PLAYER, 'dimension-stay off')
        trip(s, 'e-after', PLAYER, NETHER)
        # (f), (g) An acknowledgement, a loading screen, without any travel.
        s.mark('f-ack')
        s.order(PLAYER, 'loading-screen off')
        s.order(PLAYER, 'dimension-done')
        time.sleep(3)
        poke('f')
        s.mark('g-screen')
        s.order(PLAYER, 'screen-start')
        time.sleep(5)
        poke('g')
        s.mark('g-end')
        s.order(PLAYER, 'screen-done')
        time.sleep(3)
        s.mark('end')
        time.sleep(1)


# Chunk rectangles (x0, z0, x1, z1) of the reference world: 16 x 16 around
# each origin, and patches further out for other biomes and islands.
TERRAIN = {
    'nether': [(-8, -8, 7, -3), (-8, -2, 7, 3), (-8, 4, 7, 7), (40, 40, 47, 47), (-60, 20, -53, 27)],
    'the_end': [(-8, -8, 7, -3), (-8, -2, 7, 3), (-8, 4, 7, 7), (64, 0, 73, 7), (-80, -70, -73, -63)],
}


def generate(s: Session, areas: list[tuple[str, int, int, int, int]], at_once: int = 5) -> None:
    """Have BDS generate and save rectangles of chunks (dimension, x0, z0, x1, z1;
    both ends in), a few ticking areas at a time."""
    strips = []
    for dimension, x0, z0, x1, z1 in areas:
        deep = 100 // (x1 - x0 + 1)
        strips += [(dimension, x0, z, x1, min(z + deep - 1, z1)) for z in range(z0, z1 + 1, deep)]
    for first in range(0, len(strips), at_once):
        batch = strips[first:first + at_once]
        for area in batch:
            s.load_chunks(*area)
        for dimension, x0, z0, x1, z1 in batch:
            s.await_loaded(dimension, [(x * 16, z * 16) for x in range(x0, x1 + 1) for z in range(z0, z1 + 1)], 400)
        # BDS saves a chunk for certain only once a block in it changed: its
        # top layer, set to glass and back (the Nether's is all bedrock at
        # y 127, the End's air at y 255).
        for dimension, x0, z0, x1, z1 in batch:
            y, block = {'nether': (127, 'bedrock'), 'the_end': (255, 'air')}[dimension]
            s.cmd(*(f'{IN[dimension]}fill {x0 * 16} {y} {z0 * 16} {x1 * 16 + 15} {y} {z1 * 16 + 15} {name}'
                    for name in ('glass', block)))
        s.await_loaded(batch[0][0], [(batch[0][1] * 16, batch[0][2] * 16)])
        s.cmd('tickingarea remove_all', 'execute in nether run tickingarea remove_all',
              'execute in the_end run tickingarea remove_all')
        time.sleep(3)


def terrain(args: argparse.Namespace) -> None:
    """The Nether and the End BDS generates at the seed, saved."""
    with Session('terrain', args.out, snapshot=True, level_type='DEFAULT') as s:
        s.cmd(*QUIET, 'gamerule dofiretick false')
        generate(s, [(dimension, *area) for dimension, areas in TERRAIN.items() for area in areas], at_once=10)
        time.sleep(27)


def regions(args: argparse.Namespace) -> None:
    """Chosen rectangles of chunks at any seed, saved for `region_fixture.py`."""
    with Session('regions', args.out, world_from=args.world, snapshot=True, level_type='DEFAULT', level_seed=args.seed) as s:
        s.cmd(*QUIET, 'gamerule dofiretick false')
        generate(s, args.region)
        time.sleep(20)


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
# table. At most 25 a wave: BDS cuts a longer /querytarget answer. The last
# waves fight or destroy, so they go alone.
TRAVELLERS = [
    ['item', 'xp_orb', 'armor_stand', 'minecart', 'chest_minecart', 'hopper_minecart', 'tnt_minecart',
     'command_block_minecart', 'boat', 'chest_boat', 'arrow', 'snowball', 'tnt', 'ender_crystal', 'cow', 'pig',
     'villager_v2', 'horse', 'wolf', 'cod', 'ender_pearl', 'thrown_trident', 'fireworks_rocket'],
    ['chicken', 'iron_golem', 'snow_golem', 'creeper', 'skeleton', 'zombie', 'enderman', 'piglin', 'piglin_brute',
     'zombie_pigman', 'blaze', 'hoglin', 'strider', 'bat', 'bee', 'slime', 'magma_cube', 'shulker', 'allay', 'camel',
     'squid', 'vex'],
    ['ghast', 'happy_ghast', 'ravager', 'elder_guardian', 'warden'], ['wither'], ['ender_dragon'],
]


def travellers(args: argparse.Namespace) -> None:
    """Which actors a nether portal takes, how soon, and whether they come
    back: with no portal in the Nether, with one, and with a player online."""
    with Session('travellers', args.out, snapshot=True, gamemode='creative') as s:
        s.cmd(*QUIET, 'gamerule tntexplodes false', 'gamerule mobgriefing false')
        s.load_chunks('overworld', 0, 0, 9, 9)
        s.load_chunks('nether', -2, -2, 5, 5)
        s.await_loaded('overworld', [(x * 16, z * 16) for x in range(10) for z in range(10)])
        s.await_loaded('nether', [(x * 16, z * 16) for x in range(-2, 6) for z in range(-2, 6)], 200)

        def wave(label: str, kinds: list[str], polls: int) -> None:
            spots = {kind: (6 + 16 * (i % 9), 8 + 16 * (i // 9)) for i, kind in enumerate(kinds)}
            # Fire set into a lit portal breaks it: empty the frames first.
            for x, z in spots.values():
                s.cmd(f'fill {x} -60 {z} {x + 1} -58 {z} air', f'setblock {x} -60 {z} fire')
            time.sleep(2)
            s.mark(label)
            s.cmd(f'testforblock 0 0 0 stone ["wave"="{label}"]')
            for kind, (x, z) in spots.items():
                s.cmd(f'loot spawn {x + 1}.0 -60 {z}.5 loot "entities/cow"' if kind == 'item' else
                      f'summon {kind} N_{kind} {x + 1}.0 -60 {z}.5')
                s.ask(f'querytarget @e[type={kind}]', TARGETS)
            for _ in range(polls):
                s.ask('querytarget @e[type=!player]', TARGETS)
                time.sleep(0.2)
            for _ in range(2):
                s.cmd('kill @e[type=!player]')
                time.sleep(1)

        for i in range(27):
            frame(s, 'overworld', (6 + 16 * (i % 9), -60, 8 + 16 * (i // 9)), 'x', 2, 3)
        few = ['item', 'armor_stand', 'cow', 'minecart']
        wave('no-portal', few, 12)
        s.cmd('execute in nether run fill 0 60 0 20 70 12 air', 'execute in nether run fill 0 60 0 20 60 12 stone')
        place(s, 'nether', (8, 61, 5), 'x', 2, 3, {}, (0, 0))
        wave('portal', few, 12)
        s.join(PLAYER)
        s.cmd(f'tp {PLAYER} 72 -50 72')
        time.sleep(3)
        for number, kinds in enumerate(TRAVELLERS):
            wave(f'wave{number}', kinds, 90 if number == 0 else 25)


def logged(s: Session, name: str, pattern: str, start: int, timeout: float) -> re.Match[str] | None:
    """Waits for a line of a client's log after byte `start`."""
    log, deadline = s.out / f'{name}.log', time.monotonic() + timeout
    while time.monotonic() < deadline:
        with log.open('rb') as file:
            file.seek(start)
            if match := re.search(pattern, file.read().decode('utf-8', 'replace')):
                return match
        time.sleep(0.05)
    return None


ARRIVED = r'server teleport tick=\d+ position=\[(\S+), (\S+), (\S+)\] mode=Respawn'


def enter(s: Session, label: str, dimension: str, spot: str, timeout: float = 20.0) -> tuple[float, float, float] | None:
    """Puts the player into a portal; where it comes out (its eyes)."""
    start = (s.out / f'{PLAYER}.log').stat().st_size
    s.mark(label)
    s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {spot}')
    match = logged(s, PLAYER, ARRIVED, start, timeout)
    place_ = tuple(float(v) for v in match.groups()) if match else None
    s.record('arrival', label=label, eyes=place_)
    return place_


def lit(s: Session, dimension: str, at: tuple[int, int, int], axis: str = 'x', width: int = 2) -> None:
    """A lit portal in a room of its own, floored with stone."""
    x, y, z = at
    s.cmd(f'{IN[dimension]}fill {x - 3} {y - 1} {z - 3} {x + 4 + width} {y + 4} {z + 4 + width} air',
          f'{IN[dimension]}fill {x - 3} {y - 1} {z - 3} {x + 4 + width} {y - 1} {z + 4 + width} stone')
    place(s, dimension, at, axis, width, 3, {}, (0, 0))


def put_out(s: Session, dimension: str, at: tuple[float, float, float]) -> None:
    x, y, z = (int(v // 1) for v in at)
    y = max(y, {'overworld': -60, 'nether': 3}[dimension])
    s.cmd(f'{IN[dimension]}fill {x - 5} {y - 5} {z - 5} {x + 5} {y + 5} {z + 5} air replace portal')


# Portals in the Nether around the ideal point of a portal at (800, 70, 800),
# as offsets from (100, 70, 100); BDS picks one or builds another.
LINKS = {
    'none': [],
    **{f'x{d}': [(d, 0, 0)] for d in (10, 16, 17, 60, 127, 128, 129, 130, -127, -128, -129, -130)},
    **{f'z{d}': [(0, 0, d)] for d in (17, 127, 128, 129, -128, -129)},
    'diagonal90': [(90, 0, 90)], 'diagonal127': [(127, 0, 127)],
    'up40': [(0, 40, 0)], 'down60': [(0, -60, 0)],
    'x20-xm20': [(20, 0, 0), (-20, 0, 0)], 'xm20-x20': [(-20, 0, 0), (20, 0, 0)],
    'x20-z20': [(20, 0, 0), (0, 0, 20)], 'z20-x20': [(0, 0, 20), (20, 0, 0)],
    'up20-down20': [(0, 20, 0), (0, -20, 0)], 'down20-up20': [(0, -20, 0), (0, 20, 0)],
    'x20-x8up40': [(20, 0, 0), (8, 40, 0)], 'x30-x20z20': [(30, 0, 0), (20, 0, 20)],
}


def links(args: argparse.Namespace) -> None:
    """Which existing portal a player comes out of (Q5)."""
    with Session('links', args.out, snapshot=True, gamemode='creative') as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        if args.way in ('both', 'in'):
            s.load_chunks('nether', -4, 5, 15, 7)
            s.load_chunks('nether', 5, -3, 7, 15)
            s.load_chunks('nether', 13, 13, 15, 15)
            s.await_loaded('nether', [(x * 16, 100) for x in range(-4, 16)] + [(100, z * 16) for z in range(-3, 16)] + [(230, 230)], 200)
            link_cases(s, 'overworld', (800, 70, 800), 'nether', (100, 70, 100))
        if args.way in ('both', 'out'):
            s.cmd('execute in nether run tickingarea remove_all')
            s.load_chunks('overworld', 41, 49, 60, 51)
            s.load_chunks('overworld', 49, 41, 51, 60)
            s.load_chunks('overworld', 57, 57, 60, 60)
            s.await_loaded('overworld', [(x * 16, 800) for x in range(41, 61)] + [(800, z * 16) for z in range(41, 61)] + [(927, 927)], 200)
            link_cases(s, 'nether', (100, 70, 100), 'overworld', (800, 70, 800))


def link_cases(s: Session, source: str, at: tuple[int, int, int], target: str, ideal: tuple[int, int, int]) -> None:
    if PLAYER not in s.clients:
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
    x, y, z = at
    s.cmd(f'execute as {PLAYER} in {source} run tp @s {x} {y + 6} {z}')
    time.sleep(4)
    lit(s, source, at)
    for name, offsets in LINKS.items():
        for offset in offsets:
            lit(s, target, tuple(a + b for a, b in zip(ideal, offset)))
        time.sleep(1.5)
        out = enter(s, f'{source}-{name}', source, f'{x + 1} {y} {z + 0.5}', 25)
        print(name, offsets, '->', out and tuple(round(a - b, 3) for a, b in zip(out, ideal)), flush=True)
        if out:
            put_out(s, target, out)
        for offset in offsets:
            put_out(s, target, tuple(a + b + 1 for a, b in zip(ideal, offset)))
        s.cmd(f'execute as {PLAYER} in {source} run tp @s {x} {y + 6} {z + 3}')
        time.sleep(1.5)


# Where new portals are built: spots in the Nether, 28 blocks apart over the
# chunks of the reference world, and the height of the Overworld portal.
BUILDS = [(x, [70, -60, 110, 40, 200, 70, 31][i % 7], z)
          for i, (x, z) in enumerate((x, z) for x in range(-112, 113, 28) for z in range(-112, 113, 28))]


def builds(args: argparse.Namespace) -> None:
    """Where BDS builds a portal when the other side has none (Q5): the
    Nether of the seed `terrain` saved untouched."""
    first, count = args.part
    with Session(f'builds{first}', args.out, snapshot=True, gamemode='creative') as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        for x, y, z in BUILDS[first:first + count]:
            s.cmd(f'execute as {PLAYER} in overworld run tp @s {8 * x + 20} -60 {8 * z}')
            s.await_loaded('overworld', [(8 * x, 8 * z)])
            time.sleep(0.7)
            lit(s, 'overworld', (8 * x, y, 8 * z))
            time.sleep(0.4)
            out = enter(s, f'build_{x}_{y}_{z}'.replace('-', 'm'), 'overworld', f'{8 * x + 1} {y} {8 * z + 0.5}', 25)
            print((x, y, z), '->', out and tuple(round(a, 3) for a in out), flush=True)
            time.sleep(0.4)
            if out:
                put_out(s, 'nether', out)


# Where in a portal the player comes out: the source's axis and width, the
# entry (along the width, up, and across it), the yaw, and the target's axis and width.
PLACES = [
    *(('x', 4, (a, 0.0, 0.5), 0, 'x', 4) for a in (0.3, 1.2, 1.9, 2.4, 3.7)),
    *(('x', 4, (a, 0.0, 0.5), 0, 'z', 4) for a in (0.3, 2.4, 3.7)),
    *(('z', 4, (a, 0.0, 0.5), 0, 'x', 4) for a in (0.3, 2.4, 3.7)),
    ('z', 4, (1.5, 0.0, 0.5), 0, 'z', 4), ('x', 2, (0.4, 0.0, 0.5), 30, 'x', 5), ('x', 5, (4.6, 0.0, 0.5), 30, 'x', 2),
    ('x', 2, (0.4, 0.0, 0.5), 30, 'z', 21), ('x', 21, (18.5, 0.0, 0.5), -45, 'x', 21), ('x', 3, (0.5, 1.0, 0.2), 170, 'x', 3),
    ('x', 3, (2.5, 0.0, 0.8), 170, 'z', 3),
]


def places(args: argparse.Namespace) -> None:
    """The place and the look of a player coming out of a portal, and which
    of two portals above and below it takes (Q5)."""
    at, ideal = (800, 70, 800), (100, 70, 100)
    spots = PLACES if args.what in ('spots', 'both') else []
    with Session('places', args.out, gamemode='creative') as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        s.load_chunks('nether', 3, 3, 9, 9)
        s.await_loaded('nether', [(x * 16, z * 16) for x in range(3, 10) for z in range(3, 10)], 200)
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'tp {PLAYER} 800 -60 806')
        time.sleep(4)
        for number, (axis, width, (along, up, across), yaw, to_axis, to_width) in enumerate(spots):
            lit(s, 'overworld', at, axis, width)
            lit(s, 'nether', ideal, to_axis, to_width)
            time.sleep(1.2)
            x, z = (800 + along, 800 + across) if axis == 'x' else (800 + across, 800 + along)
            out = enter(s, f'place{number}', 'overworld', f'{x} {70 + up} {z} {yaw} 10')
            print(PLACES[number], '->', out and tuple(round(a - b, 3) for a, b in zip(out, ideal)), flush=True)
            s.cmd(f'execute as {PLAYER} in overworld run tp @s 800 -60 806')
            for dimension, centre in (('overworld', at), ('nether', ideal)):
                x, y, z = centre
                s.cmd(f'{IN[dimension]}fill {x - 3} {y - 1} {z - 3} {x + 25} {y + 4} {z + 25} air')
            time.sleep(1.2)
        lit(s, 'overworld', at)
        for up, down in () if args.what == 'spots' else ((24, 20), (25, 20), (26, 20), (27, 20), (28, 20), (30, 20)):
            lit(s, 'nether', (100, 70 - down, 100))
            if up < 1000:
                lit(s, 'nether', (100, 70 + up, 100))
            time.sleep(1.2)
            for y in (70 - down, 70 + up):
                s.cmd(f'execute in nether run testforblock 100 {y} 100 portal')
            out = enter(s, f'up{up}-down{down}', 'overworld', '801 70 800.5')
            print(f'up {up}, down {down}', '->', out and round(out[1] - 71.62, 2), flush=True)
            put_out(s, 'nether', (101, 71 - down, 100))
            put_out(s, 'nether', (101, 71 + up, 100))
            s.cmd(f'execute as {PLAYER} in overworld run tp @s 800 -60 806')
            time.sleep(1.2)


def waits(args: argparse.Namespace) -> None:
    """How long a player waits in a portal, and when it may use one again
    (Q6). Read with `exchange --only ChangeDimension,MovePlayer`."""
    inside, beside = '7 -60 8.5', '7 -60 12.5'
    with Session('waits', args.out) as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        for rule in ('playersNetherPortalDefaultDelay', 'playersNetherPortalCreativeDelay'):
            s.cmd(f'gamerule {rule}')
        s.load_chunks('overworld', 0, 0, 1, 1)
        s.load_chunks('nether', -1, -1, 0, 0)
        s.await_loaded('overworld', [(0, 0), (31, 31)])
        s.await_loaded('nether', [(-16, -16), (15, 15)])
        place(s, 'overworld', (6, -60, 8), 'x', 2, 3, {}, (0, 0))
        lit(s, 'nether', (0, 70, 1))
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'effect {PLAYER} resistance 10000 4 true')
        there = f'execute as {PLAYER} in nether run tp @s'
        home = f'execute as {PLAYER} in overworld run tp @s'

        def go(label: str, mode: str, wait: float, *extra: str) -> None:
            s.cmd(f'{home} {beside}', f'gamemode {mode} {PLAYER}')
            time.sleep(1)
            for order in extra:
                s.order(PLAYER, order)
            time.sleep(0.3)
            s.mark(label)
            s.cmd(f'{home} {inside}')
            time.sleep(wait)

        if args.what == 'more':
            # Out for longer at half the wait, on foot and in a minecart.
            for ticks in (5, 10, 20, 30, 40, 60):
                go(f'out-{ticks}', 'survival', 2)
                s.cmd(f'{home} {beside}')
                time.sleep(ticks / 20)
                s.cmd(f'{home} {inside}')
                time.sleep(6)
            for ticks in (2, 3, 4, 5, 6, 8):
                go(f'again-{ticks}', 'creative', 1.5)
                s.cmd(f'{there} 1 70 4.5')
                time.sleep(ticks / 20)
                s.mark(f'again-{ticks}-in')
                s.cmd(f'{there} 1 70 1.5')
                time.sleep(2)
            for mode in ('survival', 'creative'):
                s.cmd(f'{home} {beside}', f'gamemode {mode} {PLAYER}')
                time.sleep(1)
                s.cmd('summon minecart 7 -60 12.5', f'ride {PLAYER} start_riding @e[type=minecart,c=1] teleport_rider')
                time.sleep(1)
                s.mark(f'minecart-{mode}')
                s.cmd('tp @e[type=minecart] 7 -60 8.5')
                time.sleep(7)
                s.cmd(f'querytarget {PLAYER}', 'querytarget @e[type=minecart]', f'ride {PLAYER} stop_riding')
                time.sleep(1)
                s.cmd('kill @e[type=minecart]')
            s.mark('end')
            time.sleep(0.5)
            return
        for lap in range(3):
            for mode in ('survival', 'creative', 'adventure'):
                go(f'{mode}-{lap}', mode, 6.5 if mode != 'creative' else 1.5)
        go('spectator', 'spectator', 6)
        go('sneaking', 'survival', 6.5, 'sneak on')
        s.order(PLAYER, 'sneak off')
        # Out for a moment at half the wait.
        go('interrupted', 'survival', 2)
        s.cmd(f'{home} {beside}', f'{home} {inside}')
        time.sleep(6.5)
        # Staying inside after the arrival.
        go('stay', 'creative', 32)
        for ticks in (1, 10, 100, 300):
            go(f'again-creative-{ticks}', 'creative', 1.5)
            s.cmd(f'{there} 1 70 4.5')
            time.sleep(ticks / 20)
            s.mark(f'again-creative-{ticks}-in')
            s.cmd(f'{there} 1 70 1.5')
            time.sleep(3)
        for ticks in (1, 100):
            go(f'again-survival-{ticks}', 'survival', 6.5)
            s.cmd(f'{there} 1 70 4.5')
            time.sleep(ticks / 20)
            s.mark(f'again-survival-{ticks}-in')
            s.cmd(f'{there} 1 70 1.5')
            time.sleep(7)
        # Leaving the server while waiting in the portal.
        go('left', 'survival', 2)
        s.step(['quit', PLAYER])
        shutil.move(s.out / PLAYER, s.out / f'{PLAYER}-1')
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.mark('joined')
        time.sleep(7)
        s.mark('end')
        time.sleep(0.5)


PEARL = '@e[type=ender_pearl]'


def where(s: Session, selector: str) -> tuple[int, float, float, float] | None:
    """The dimension and position of a selector's (first) target."""
    if 'Target data' not in s.ask(f'querytarget {selector}', TARGETS).string:
        return None
    text = ''
    while '"yRot"' not in text:
        text += s.bds.lines.get(timeout=10) + ' '
    s.bds.history.append(text)
    return int(re.search(r'"dimension" : (-?\d+)', text)[1]), *(
        round(float(re.search(rf'"{axis}" : (\S+)', text)[1].rstrip(',')), 3) for axis in 'xyz')


def bubbles(args: argparse.Namespace) -> None:
    """Whether bubbles or water hold up an ender pearl (Q7b): dropped straight
    down 40 blocks of a bubble column, of plain water and of a whirlpool, and
    thrown up from the bottom of the bubbles."""
    with Session('bubbles', args.out, snapshot=True, difficulty='peaceful') as s:
        s.cmd(*QUIET, 'gamerule falldamage false')
        s.join(OBSERVER)
        s.cmd(f'gamemode creative {OBSERVER}', f'tp {OBSERVER} 4.5 -60 4.5')
        s.join(PLAYER)
        for x, floor in ((20, 'soul_sand'), (30, 'stone'), (40, 'magma')):
            s.cmd(f'fill {x} -61 20 {x + 4} -19 24 glass', f'fill {x + 1} -60 21 {x + 3} -21 23 water',
                  f'fill {x + 1} -20 21 {x + 3} -19 23 air')
            # The floor last: soul sand under water that comes later makes no column.
            for i in range(9):
                s.cmd(f'setblock {x + 1 + i % 3} -61 {21 + i // 3} {floor}')
        time.sleep(6)
        for x, bubbling in ((22, True), (32, False), (42, True)):
            for y in (-60, -40, -21):
                if block_is(s, 'overworld', x, y, 22, 'bubble_column') != bubbling:
                    raise RuntimeError(f'the pool at x {x} is not what it should be at y {y}')
        for x, floor in ((20, 'soul_sand'), (30, 'stone'), (40, 'magma')):
            for lap in range(2):
                s.mark(f'{floor}-{lap}')
                up(s, f'overworld {x + 3.85} -18 22.5', '90 90')
                time.sleep(3.5)
                print(floor, 'pearl', where(s, PEARL), 'thrower', where(s, f'@a[name={PLAYER}]'), flush=True)
                s.cmd(f'kill {PEARL}')
        s.cmd(f'effect {PLAYER} water_breathing 100 0 true')
        s.mark('from-below')
        up(s, 'overworld 22.5 -59 22.5', '0 -90')
        time.sleep(4)
        s.mark('end')


# The stasis chamber: a glass pool 3 x 3 x 41 of bubbles, its surface at y -20 (a
# pearl dropped at full speed turns only after 27 blocks); a trapdoor over each
# cell of it in the layer above; a glass floor around.
LID = 'fill 7 -19 7 9 -19 9 trapdoor ["direction"=0,"open_bit"={0},"upside_down_bit"=false]'


def chamber(s: Session) -> None:
    s.cmd('fill 5 -61 5 11 -20 11 glass', 'fill 7 -60 7 9 -20 9 water', 'fill 5 -19 5 11 -14 11 air')
    for i in range(9):
        s.cmd(f'setblock {7 + i % 3} -61 {7 + i // 3} soul_sand')
    time.sleep(4)
    for y in (-60, -20):
        if not block_is(s, 'overworld', 8, y, 8, 'bubble_column'):
            raise RuntimeError(f'no bubble column at y {y}')


def stasis(args: argparse.Namespace) -> None:
    """An ender pearl held up by bubbles, and whom it pulls when a trapdoor
    closes on it (Q7b): the cases (a) to (h) of the question."""
    out = args.out
    me = f'@a[name={PLAYER}]'
    with Session('stasis', out, snapshot=True, difficulty='peaceful') as s:
        s.cmd(*QUIET, 'gamerule falldamage false', 'gamerule doimmediaterespawn true')
        s.load('nether', 0, 0)
        s.cmd('execute in nether run fill -4 69 -4 4 75 4 glass', 'execute in nether run fill -3 70 -3 3 74 3 air')
        s.join(OBSERVER)
        s.order(OBSERVER, 'subchunks 0 0 0 0 1')
        s.cmd(f'gamemode creative {OBSERVER}', f'tp {OBSERVER} 14.5 -60 14.5')
        s.join(PLAYER)
        time.sleep(1)
        chamber(s)

        def charge(label: str) -> None:
            """Drops a pearl into the open chamber."""
            s.mark(f'{label}-throw')
            s.cmd(LID.format('true'))
            up(s, 'overworld 9.85 -19 8.5', '90 90')
            time.sleep(7)
            if (pearl_at := where(s, PEARL)) is None:
                raise RuntimeError(f'{label}: the pearl did not stay')
            print(f'{label:16} floats at {pearl_at}', flush=True)

        def close(label: str, wait: float = 3.0) -> None:
            before = where(s, PEARL)
            s.mark(f'{label}-close')
            s.cmd(LID.format('false'))
            time.sleep(wait)
            print(f'{label:16} before {before} after {where(s, PEARL)} thrower {where(s, me)}', flush=True)
            s.mark(f'{label}-end')
            s.cmd(f'kill {PEARL}')

        away = f'tp {PLAYER} 28.5 -60 8.5'
        charge('a-20-away')
        s.cmd(away)
        time.sleep(30)
        close('a-20-away')
        charge('b-300-away')
        s.cmd(f'tp {PLAYER} 308.5 -60 8.5')
        time.sleep(4)
        close('b-300-away')
        charge('c-unloaded')
        s.cmd(f'tp {PLAYER} 700.5 -60 8.5', f'tp {OBSERVER} 720.5 -60 8.5')
        for _ in range(4):
            time.sleep(5)
            print('   nobody near: pearl', where(s, PEARL), flush=True)
        s.cmd(f'tp {OBSERVER} 14.5 -60 14.5')
        time.sleep(4)
        close('c-unloaded')
        charge('f-died')
        s.cmd(f'spawnpoint {PLAYER} 28 -60 8', f'kill {PLAYER}')
        time.sleep(4)
        close('f-died')
        charge('g-in-nether')
        s.cmd(f'execute as {PLAYER} in nether run tp @s 0.5 70 0.5')
        time.sleep(4)
        close('g-in-nether')
        s.cmd(f'execute as {PLAYER} in overworld run tp @s 28.5 -60 8.5')
        time.sleep(3)
        charge('h-and-back')
        s.cmd(f'execute as {PLAYER} in nether run tp @s 0.5 70 0.5')
        time.sleep(4)
        s.cmd(f'execute as {PLAYER} in overworld run tp @s 28.5 -60 8.5')
        time.sleep(4)
        close('h-and-back')
        charge('d-rejoined')
        s.cmd(away)
        time.sleep(1)
        s.step(['quit', PLAYER])
        shutil.move(s.out / PLAYER, s.out / f'{PLAYER}-1')
        print('   thrower offline: pearl', where(s, PEARL), flush=True)
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        time.sleep(3)
        close('d-rejoined')
        charge('e-restarted')
        s.cmd(away)
        time.sleep(1)
        out = s.out
    with Session('stasis-restarted', world_from=out / 'world', difficulty='peaceful') as s:
        s.join(OBSERVER)
        time.sleep(3)
        print('   restarted, thrower offline: pearl', where(s, PEARL), flush=True)
        s.join(PLAYER)
        time.sleep(4)
        before = where(s, PEARL)
        s.mark('e-restarted-close')
        s.cmd(LID.format('false'))
        time.sleep(3)
        print(f'e-restarted      before {before} after {where(s, PEARL)} thrower {where(s, me)}', flush=True)


def pearl_chunk(args: argparse.Namespace) -> None:
    """Whether a floating ender pearl keeps its chunk loaded when nobody is near
    (Q7b c): everybody goes 700 blocks away, and the console asks for a block
    in the pearl's chunk and in one 80 blocks from it. First without a pearl."""
    with Session('pearl-chunk', args.out, difficulty='peaceful') as s:
        s.cmd(*QUIET, 'gamerule falldamage false', 'gamerule doimmediaterespawn true')
        s.join(OBSERVER)
        s.cmd(f'gamemode creative {OBSERVER}', f'tp {OBSERVER} 14.5 -60 14.5')
        s.join(PLAYER)
        time.sleep(1)
        chamber(s)

        def loaded(x: int, z: int) -> str:
            return 'no' if 'outside of the world' in s.ask(f'testforblock {x} -62 {z} dirt', ANSWERED).string else 'yes'

        def leave(label: str, seconds: float) -> None:
            s.cmd(f'tp {OBSERVER} 720.5 -60 8.5', *([f'tp {PLAYER} 700.5 -60 8.5'] if PLAYER in s.clients else []))
            start = time.monotonic()
            while time.monotonic() - start < seconds:
                time.sleep(5)
                print(f'{label:14} {time.monotonic() - start:4.0f} s: loaded here {loaded(8, 8)}, 80 blocks away {loaded(8, 88)}; '
                      f'pearl {where(s, PEARL)}', flush=True)
            s.cmd(f'tp {OBSERVER} 14.5 -60 14.5')
            time.sleep(4)

        leave('no pearl', 45)
        s.cmd(LID.format('true'))
        up(s, 'overworld 9.85 -19 8.5', '90 90')
        time.sleep(7)
        print('floats at', where(s, PEARL), flush=True)
        leave('pearl', 60)
        s.step(['quit', PLAYER])
        shutil.move(s.out / PLAYER, s.out / f'{PLAYER}-1')
        leave('thrower gone', 60)


def pearl(args: argparse.Namespace) -> None:
    """Ender pearls that land while their thrower is elsewhere (Q7b). Thrown
    straight up from the superflat, a pearl flies for about 120 ticks: time to move the
    thrower before it lands where it was thrown."""
    out = args.out
    with Session('pearl', out, snapshot=True, difficulty='peaceful') as s:
        s.cmd(*QUIET, 'gamerule falldamage true', 'gamerule doimmediaterespawn true', 'gamerule naturalregeneration false')
        s.load('nether', 0, 0)
        # Closed in: the rock around may hold lava.
        s.cmd('execute in nether run fill -4 69 -4 9 119 9 glass', 'execute in nether run fill -3 70 -3 8 118 8 air')
        s.join(OBSERVER)
        s.cmd(f'gamemode creative {OBSERVER}', f'tp {OBSERVER} 4.5 -60 4.5')
        s.join(PLAYER)
        for name in (OBSERVER, PLAYER):
            s.order(name, 'subchunks 0 0 0 0 1')
        def case(label: str, *then: str, dimension: str = 'overworld', wait: float = 8.5, before: float = 0.0) -> None:
            spot = '8.5 -60 8.5' if dimension == 'overworld' else '4.5 70 4.5'
            s.cmd(f'effect {PLAYER} instant_health 1 10')
            s.mark(label)
            up(s, f'{dimension} {spot}', '0 -90')
            time.sleep(before)
            s.cmd(*then)
            time.sleep(1)
            flying = where(s, PEARL)
            time.sleep(wait - 1 - before)
            print(f'{label:20} in flight {flying} later {where(s, PEARL)} thrower {where(s, f"@a[name={PLAYER}]")}', flush=True)
            s.mark(f'{label}-end')
            s.cmd(f'kill {PEARL}', f'gamemode survival {PLAYER}')
            time.sleep(0.5)

        me = f'execute as {PLAYER} in'
        if args.what == 'all':
            case('still')
            case('20-away', f'tp {PLAYER} 28.5 -60 8.5')
            case('300-away', f'tp {PLAYER} 308.5 -60 8.5')
            case('creative', f'gamemode creative {PLAYER}', f'tp {PLAYER} 28.5 -60 8.5')
            case('spectator', f'gamemode spectator {PLAYER}', f'tp {PLAYER} 28.5 -60 8.5')
            s.cmd(f'spawnpoint {PLAYER} 28 -60 8')
            case('died-respawned', f'kill {PLAYER}')
            s.cmd('gamerule doimmediaterespawn false')
            case('to-nether', f'{me} nether run tp @s 0.5 70 0.5')
            case('there-and-back', f'{me} nether run tp @s 0.5 70 0.5', f'{me} overworld run tp @s 28.5 -60 8.5')
            case('there-2s-back', f'{me} nether run tp @s 0.5 70 0.5', 'say wait', before=0.0, wait=2)
            up(s, 'overworld 8.5 -60 8.5', '0 -90')
            s.mark('back-in-flight')
            s.cmd(f'{me} nether run tp @s 0.5 70 0.5')
            time.sleep(2.5)
            s.cmd(f'{me} overworld run tp @s 28.5 -60 8.5')
            time.sleep(6)
            print('there, 2 s, and back', where(s, PEARL), 'thrower', where(s, f'@a[name={PLAYER}]'), flush=True)
        s.cmd(f'spawnpoint {PLAYER} 28 -60 8')
        case('from-nether', f'{me} overworld run tp @s 28.5 -60 8.5', dimension='nether')
        case('in-nether', dimension='nether')
        case('nether-end', f'{me} the_end run tp @s 1000.5 100 1000.5', dimension='nether')
        if args.what == 'nether':
            return
        # The chunk unloads with the pearl in the air: nobody within 400 blocks.
        s.mark('unload')
        s.cmd('fill 7 300 7 9 300 9 glass', f'tp {PLAYER} 8.5 301 8.5')
        time.sleep(2)
        s.cmd('fill 7 300 7 9 300 9 glass')
        up(s, 'overworld 8.5 301 8.5', '180 -85')
        s.cmd(f'tp {PLAYER} 700.5 -60 8.5', f'tp {OBSERVER} 720.5 -60 8.5')
        for _ in range(5):
            print('nobody near', where(s, PEARL), flush=True)
            time.sleep(5)
        s.cmd(f'tp {OBSERVER} 4.5 -60 4.5')
        for _ in range(3):
            time.sleep(3)
            print('observer back', where(s, PEARL), 'thrower', where(s, f'@a[name={PLAYER}]'), flush=True)
        # Offline when it lands: thrown from the top of the world.
        s.mark('quit')
        s.cmd('fill 7 300 7 9 300 9 glass')
        s.cmd(f'tp {PLAYER} 8.5 301 8.5')
        time.sleep(3)
        s.cmd('fill 7 300 7 9 300 9 glass')
        up(s, 'overworld 8.5 301 8.5', '180 -80')
        s.step(['quit', PLAYER])
        shutil.move(s.out / PLAYER, s.out / f'{PLAYER}-1')
        print('offline', where(s, PEARL), flush=True)
        time.sleep(8)
        print('offline, landed', where(s, PEARL), flush=True)
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        time.sleep(2)
        print('joined again', where(s, f'@a[name={PLAYER}]'), flush=True)
        # In the air when the server stops: what is saved.
        s.mark('stop')
        up(s, 'overworld 8.5 -60 8.5', '0 -90')
        print('at the stop', where(s, PEARL), flush=True)
        out = s.out
    with Session('pearl-restarted', world_from=out / 'world', difficulty='peaceful') as s:
        s.join(OBSERVER)
        s.order(OBSERVER, 'subchunks 0 0 0 0 1')
        time.sleep(1)
        print('restarted', where(s, PEARL), flush=True)
        time.sleep(8)
        print('restarted, later', where(s, PEARL), flush=True)


def up(s: Session, spot: str, look: str) -> None:
    """The player throws a pearl from a spot, looking so."""
    dimension, place_ = spot.split(None, 1)
    s.cmd(f'gamemode survival {PLAYER}', f'execute as {PLAYER} in {dimension} run tp @s {place_} {look}')
    time.sleep(1.5)
    s.cmd(f'clear {PLAYER}', f'give {PLAYER} ender_pearl 16')
    time.sleep(0.5)
    s.order(PLAYER, 'subchunks 0 0 0 0 1')
    s.order(PLAYER, 'select 0')
    s.order(PLAYER, f'look {look}')
    time.sleep(0.25)
    s.order(PLAYER, 'use')
    time.sleep(0.3)


PLATE = {'overworld': (8, -61, 8), 'nether': (8, 70, 8), 'the_end': (1008, 70, 1008)}


def plates(s: Session, size: int = 7, height: int = 12) -> None:
    """A stone floor in open air in every dimension, 2 * size + 1 wide, loaded."""
    for dimension, (x, y, z) in PLATE.items():
        s.load(dimension, x, z)
        run = IN[dimension]
        if dimension == 'nether':
            # Closed in: the rock around may hold lava.
            s.cmd(f'{run}fill {x - size - 1} {y - 1} {z - size - 1} {x + size + 1} {y + height + 1} {z + size + 1} glass')
        s.cmd(f'{run}fill {x - size} {y + 1} {z - size} {x + size} {y + height} {z + size} air',
              f'{run}fill {x - size} {y} {z - size} {x + size} {y} {z + size} stone')


def block_is(s: Session, dimension: str, x: int, y: int, z: int, name: str) -> bool:
    answer = s.ask(f'{IN[dimension]}testforblock {x} {y} {z} {name}', ANSWERED).string
    return 'Successfully' in answer


def block_at(s: Session, dimension: str, x: int, y: int, z: int) -> str:
    """The display name of a block, from the answer to a wrong guess."""
    answer = s.ask(f'{IN[dimension]}testforblock {x} {y} {z} structure_void', ANSWERED).string
    return match[1] if (match := re.search(r'is (.*) \(expected', answer)) else answer


def rules(args: argparse.Namespace) -> None:
    """Lava, fire, water, burning undead and selectors per dimension (Q8, Q11,
    Q14, Q16), with an onlooker for the packets."""
    with Session('rules', args.out, difficulty='normal') as s:
        s.cmd('gamerule domobspawning false', 'gamerule commandblockoutput false', 'gamerule dodaylightcycle false',
              'gamerule doweathercycle false', 'time set noon', 'gamerule randomtickspeed 0', 'gamerule dofiretick true')
        plates(s)
        s.join(PLAYER)
        s.cmd(f'gamemode creative {PLAYER}')
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        for dimension, (x, y, z) in PLATE.items():
            run = IN[dimension]
            s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {x - 6} {y + 1} {z - 6} -45 30')
            time.sleep(3)
            # Lava: woken by a stone set on it. The packets have the ticks.
            s.mark(f'lava-{dimension}')
            s.cmd(f'{run}setblock {x} {y + 1} {z} lava', f'{run}setblock {x} {y + 2} {z} stone')
            time.sleep(13 if dimension != 'nether' else 6)
            far = 0
            for step in range(1, 8):
                if 'ava' in block_at(s, dimension, x + step, y + 1, z):
                    far = step
            print(dimension, 'lava reaches', far, flush=True)
            s.cmd(f'{run}fill {x - 7} {y + 1} {z - 7} {x + 7} {y + 2} {z + 7} air')
            # Water by command, by dispenser, from ice; a wet sponge by command.
            s.mark(f'water-{dimension}')
            s.cmd(f'{run}setblock {x - 4} {y + 1} {z} water', f'{run}setblock {x - 4} {y + 2} {z} stone')
            s.cmd(f'{run}setblock {x} {y + 1} {z} dispenser ["facing_direction"=3]',
                  f'{run}replaceitem block {x} {y + 1} {z} slot.container 0 water_bucket')
            time.sleep(1)
            s.cmd(f'{run}setblock {x + 1} {y + 1} {z} redstone_block')
            time.sleep(1.5)
            print(dimension, '/setblock water:', block_at(s, dimension, x - 4, y + 1, z), '| beside it',
                  block_at(s, dimension, x - 4, y + 1, z + 1), '| dispenser:', block_at(s, dimension, x, y + 1, z + 1), flush=True)
            s.cmd(f'{run}testfor @e[type=item]')
            s.mark(f'ice-{dimension}')
            s.cmd(f'{run}fill {x - 7} {y + 1} {z - 7} {x + 7} {y + 3} {z + 7} air')
            s.cmd(f'{run}setblock {x} {y + 1} {z} ice', f'{run}setblock {x + 1} {y + 1} {z} glowstone',
                  f'{run}setblock {x} {y + 1} {z + 4} ice', f'{run}setblock {x} {y + 1} {z + 4} air destroy',
                  f'{run}setblock {x - 4} {y + 1} {z} wet_sponge', 'gamerule randomtickspeed 300')
            time.sleep(4)
            s.cmd('gamerule randomtickspeed 0')
            print(dimension, 'ice by glowstone:', block_at(s, dimension, x, y + 1, z), '| destroyed:',
                  block_at(s, dimension, x, y + 1, z + 4), '| wet sponge:', block_at(s, dimension, x - 4, y + 1, z), flush=True)
            s.cmd(f'{run}fill {x - 7} {y + 1} {z - 7} {x + 7} {y + 3} {z + 7} air')
            # Fire on the blocks that keep it, after 45 s.
            s.mark(f'fire-{dimension}')
            for i, floor in enumerate(['stone', 'netherrack', 'bedrock', 'magma', 'end_stone', 'soul_sand']):
                s.cmd(f'{run}setblock {x - 6 + 2 * i} {y} {z} {floor}', f'{run}setblock {x - 6 + 2 * i} {y + 1} {z} fire')
            # Undead in the open at noon.
            for i, kind in enumerate(['zombie', 'skeleton', 'phantom']):
                s.cmd(f'{run}summon {kind} sun_{dimension}_{kind} {x - 4 + 3 * i} {y + 1} {z + 5}')
        time.sleep(40)
        for dimension, (x, y, z) in PLATE.items():
            print(dimension, 'fire after 45 s on', {floor: block_at(s, dimension, x - 6 + 2 * i, y + 1, z) for i, floor in
                  enumerate(['stone', 'netherrack', 'bedrock', 'magma', 'end_stone', 'soul_sand'])}, flush=True)
            for kind in ('zombie', 'skeleton', 'phantom'):
                print(dimension, kind, where(s, f'@e[name=sun_{dimension}_{kind}]'), flush=True)
        # Selectors: one cow named after its dimension in each.
        s.cmd('kill @e[type=!player]')
        time.sleep(1)
        for dimension, (x, y, z) in PLATE.items():
            s.cmd(f'{IN[dimension]}summon cow cow_{dimension} {x} {y + 1} {z}')
        s.cmd(f'execute as {PLAYER} in overworld run tp @s 2 -60 2')
        time.sleep(1)
        for prefix in ('', 'execute in overworld run ', 'execute in nether run ', 'execute in the_end run ',
                       f'execute as {PLAYER} at @s run ', f'execute as {PLAYER} at @s in nether run ',
                       'execute in nether positioned 8 71 8 run '):
            for selector in ('@e[type=cow]', '@e[type=cow,c=1]', '@e[type=cow,r=100]', '@e[type=cow,x=8,y=71,z=8,r=20]', '@a', '@p'):
                answer = s.ask(f'{prefix}testfor {selector}', r'Found|No targets|ERROR').string.split('] ', 1)[-1]
                print(f'{prefix or "(console) "}testfor {selector:32} {answer}', flush=True)
        # Positions carried into another dimension.
        s.cmd('tp BDSSweep 80 -60 160')
        for line in (f'execute as {PLAYER} at @s in nether run tp @s ~ ~130 ~',
                     f'execute as {PLAYER} at @s in overworld run tp @s ~ -60 ~',
                     f'execute in nether run tp {PLAYER} ~ ~100 ~', f'tp {PLAYER} 8 -60 8',
                     f'execute in nether run tp {PLAYER} 8 71 8', f'tp {PLAYER} @e[type=cow,name=cow_the_end]',
                     f'tp {PLAYER} @e[type=cow,name=cow_overworld]', f'tp @e[type=cow,name=cow_nether] {PLAYER}'):
            s.mark('tp')
            s.cmd(line)
            time.sleep(2)
            print(line, '->', where(s, f'@a[name={PLAYER}]'), flush=True)
        print('cow_nether is now at', where(s, '@e[name=cow_nether]'), flush=True)


def water(args: argparse.Namespace) -> None:
    """Ways to bring water into the Nether and the End without a player (Q8),
    each in a sealed cell of its own, read with the block states."""
    with Session('water', args.out, snapshot=True) as s:
        s.cmd('gamerule domobspawning false', 'gamerule randomtickspeed 0')
        plates(s)
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        for dimension, (x, y, z) in PLATE.items():
            run = IN[dimension]
            s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {x - 6} {y + 6} {z - 6} -45 30')
            time.sleep(2)
            # Five cells, 1 x 2 inside, along x; what goes in comes from the south.
            s.cmd(f'{run}fill {x - 6} {y + 1} {z - 1} {x + 6} {y + 3} {z + 2} glass')
            for i in range(5):
                s.cmd(f'{run}fill {x - 5 + 2 * i} {y + 1} {z} {x - 5 + 2 * i} {y + 2} {z} air')
            cells = [x - 5 + 2 * i for i in range(5)]
            s.mark(f'setblock-{dimension}')
            s.cmd(f'{run}setblock {cells[0]} {y + 1} {z} water', f'{run}setblock {cells[1]} {y + 1} {z} flowing_water')
            for cell, item in ((cells[2], 'water_bucket'), (cells[3], 'cod_bucket'), (cells[4], 'ice')):
                s.mark(f'dispense-{item}-{dimension}')
                s.cmd(f'{run}setblock {cell} {y + 1} {z + 1} dispenser ["facing_direction"=2]',
                      f'{run}replaceitem block {cell} {y + 1} {z + 1} slot.container 0 {item}')
                time.sleep(0.5)
                s.cmd(f'{run}setblock {cell} {y + 1} {z + 2} redstone_block')
                time.sleep(1.5)
            print(dimension, dict(zip(['/setblock water', '/setblock flowing_water', 'dispensed water bucket', 'dispensed cod bucket',
                                       'dispensed ice'], (block_at(s, dimension, cell, y + 1, z) for cell in cells))), flush=True)
            s.cmd(f'{run}setblock {cells[0]} {y + 2} {z} stone')
            time.sleep(1)


def elsewhere(args: argparse.Namespace) -> None:
    """Weather, clock and sleep of the Overworld for a player in the Nether
    (Q12, Q15), and what the queries answer there."""
    away = f'execute as {OBSERVER} in nether run tp @s 8 71 8'
    with Session('elsewhere', args.out, difficulty='peaceful') as s:
        s.cmd('gamerule domobspawning false', 'gamerule commandblockoutput false', 'gamerule randomtickspeed 0',
              'gamerule doweathercycle false', 'weather clear', 'time set noon')
        plates(s)
        s.join(OBSERVER)
        s.order(OBSERVER, 'subchunks 0 0 0 0 1')
        s.join(PLAYER)
        s.cmd('tp BDSSweep 0.5 -60 0.5 0 0', away)
        time.sleep(5)
        for label, line, wait in (('idle', 'say idle', 14), ('rain', 'weather rain 100000', 8), ('thunder', 'weather thunder 100000', 6),
                                  ('time', 'time set 14000', 4), ('time-add', 'time add 500', 4), ('nocycle', 'gamerule dodaylightcycle false', 4),
                                  ('cycle', 'gamerule dodaylightcycle true', 4), ('difficulty', 'difficulty easy', 3),
                                  ('home-in-rain', f'execute as {OBSERVER} in overworld run tp @s 8 -60 8', 5), ('away-in-rain', away, 5),
                                  ('clear', 'weather clear', 6), ('home-when-clear', f'execute as {OBSERVER} in overworld run tp @s 8 -60 8', 5),
                                  ('away-when-clear', away, 5), ('difficulty-back', 'difficulty peaceful', 1)):
            s.mark(label)
            s.cmd(line)
            time.sleep(wait)
        for dimension in PLATE:
            for query in ('weather query', 'time query daytime', 'time query gametime', 'time query day'):
                answer = s.ask(f'{IN[dimension]}{query}', r'Weather state|weather|Daytime|daytime|Day is|Time is|Game ?time|ERROR|INFO').string
                print(f'{IN[dimension] or "(console) "}{query}:', answer.split('] ', 1)[-1], flush=True)
        # A in bed at night, B in the Nether; then B home and awake; then both.
        s.cmd('setblock 2 -60 0 bed ["direction"=3,"head_piece_bit"=false]', 'gamerule playerssleepingpercentage 100')
        for label, who in (('sleep-b-in-nether', away), ('sleep-b-at-home', f'execute as {OBSERVER} in overworld run tp @s 8 -60 8')):
            s.cmd('time set 14000', who, f'tp {PLAYER} 0.5 -60 0.5 -90 0')
            time.sleep(3)
            s.mark(label)
            s.order(PLAYER, 'use-on 2 -60 0 1')
            time.sleep(9)
            print(label, s.ask('time query daytime', r'aytime|Time').string.split('] ', 1)[-1], flush=True)
            s.mark(f'{label}-up')
            s.order(PLAYER, 'stop-sleeping')
            time.sleep(2)


# A player in each Nether biome of the seed, on ground with a lot of floor 24 to
# 44 blocks around it; far enough apart not to share a spawn area.
WATCHTOWERS = {'Crimson': (-112, 88, -104), 'Wastes': (12, 63, -60), 'SoulSand': (-72, 46, 40), 'Basalt': (62, 95, 42),
               'Warped': (662, 48, 702)}


def spawning(args: argparse.Namespace) -> None:
    """What spawns by itself in each Nether biome (Q18): four minutes left
    alone, then with every mob removed each 20 s. Read by `spawned`."""
    with Session('spawning', args.out, difficulty='normal', gamemode='creative') as s:
        s.cmd('gamerule domobspawning false', 'gamerule commandblockoutput false', 'gamerule dofiretick false',
              'gamerule domobloot false', 'gamerule mobgriefing false')
        for name in WATCHTOWERS:
            s.join(name)
            s.order(name, 'subchunks 0 0 0 0 1')
            x, y, z = WATCHTOWERS[name]
            s.cmd(f'execute as {name} in nether run tp @s {x}.5 {y} {z}.5')
        time.sleep(8)
        for name, (x, y, z) in WATCHTOWERS.items():
            # A glass cell to stand in: nothing walks in, nothing burns.
            s.cmd(f'execute in nether run fill {x - 1} {y - 1} {z - 1} {x + 1} {y + 2} {z + 1} glass',
                  f'execute in nether run fill {x} {y} {z} {x} {y + 1} {z} air', f'execute as {name} in nether run tp @s {x}.5 {y} {z}.5')
        s.cmd('kill @e[type=!player]')
        time.sleep(3)
        s.mark('left-alone')
        s.cmd('gamerule domobspawning true')
        time.sleep(args.minutes * 24)
        s.mark('removed')
        deadline = time.monotonic() + args.minutes * 36
        while time.monotonic() < deadline:
            s.mark('kill')
            s.cmd('gamerule domobspawning false', 'kill @e[type=!player]')
            time.sleep(1.5)
            # The small cubes a killed magma cube leaves.
            s.cmd('kill @e[type=!player]')
            time.sleep(0.5)
            s.cmd('kill @e[type=!player]')
            time.sleep(0.5)
            s.mark('spawn')
            s.cmd('gamerule domobspawning true')
            time.sleep(17)
        s.mark('end')


# An end portal ring around (20, -60, 0): cell offsets and the way each frame faces.
RING = [(dx, dz, facing) for facing, cells in {
    'south': [(dx, -2) for dx in (-1, 0, 1)], 'north': [(dx, 2) for dx in (-1, 0, 1)],
    'east': [(-2, dz) for dz in (-1, 0, 1)], 'west': [(2, dz) for dz in (-1, 0, 1)]}.items() for dx, dz in cells]


def platform(s: Session) -> str:
    """The arrival platform and the three layers over it, as BDS names them:
    how many of each block, and where something else lies."""
    layers = []
    for y in range(48, 53):
        odd: dict[str, list] = {}
        for x in range(98, 103):
            for z in range(-2, 3):
                odd.setdefault(block_at(s, 'the_end', x, y, z), []).append((x, z))
        layers.append(f'y {y}: ' + ', '.join(f'{name} x{len(cells)}' + (f' {cells}' if len(cells) < 4 else '')
                                             for name, cells in odd.items()))
    return ' | '.join(layers)


def end(args: argparse.Namespace) -> None:
    """Into the End and out of it (Q20): the last eye, the arrival platform the
    first and the second time, the exit portal, the credits, the way back."""
    with Session('end', args.out, snapshot=True, difficulty='easy') as s:
        s.cmd(*QUIET, 'gamerule dodaylightcycle false', 'time set noon')
        s.load('overworld', 0, 0)
        s.load('the_end', 100, 0)
        s.join(OBSERVER)
        s.cmd('tp BDSObserver 26 -60 6 135 0')
        s.join(PLAYER)
        if args.old:
            s.order(OBSERVER, 'subchunks 0 0 0 0 1')
            s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'tp {PLAYER} 20.5 -60 4.5 180 40', f'give {PLAYER} ender_eye 4')
        for dx, dz, facing in RING[:-1]:
            s.cmd(f'setblock {20 + dx} -60 {dz} end_portal_frame ["minecraft:cardinal_direction"="{facing}","end_portal_eye_bit"=true]')
        dx, dz, facing = next(cell for cell in RING if cell[:2] == (0, 2))
        s.cmd(f'setblock {20 + dx} -60 {dz} end_portal_frame ["minecraft:cardinal_direction"="{facing}","end_portal_eye_bit"=false]')
        dx, dz, facing = RING[-1]
        s.cmd(f'setblock {20 + dx} -60 {dz} end_portal_frame ["minecraft:cardinal_direction"="{facing}","end_portal_eye_bit"=true]')
        time.sleep(2)
        s.mark('eye')
        s.order(PLAYER, 'select 0')
        s.order(PLAYER, 'use-on 20 -60 2 1')
        time.sleep(3)
        print('ring filled:', block_at(s, 'overworld', 20, -60, 0), block_at(s, 'overworld', 21, -60, 1), flush=True)

        def enter_end(label: str, look: str = '180 0') -> None:
            s.mark(label)
            s.cmd(f'execute as {PLAYER} in overworld run tp @s 20.5 -59 0.5 {look}')
            time.sleep(8)
            print(label, 'player', where(s, f'@a[name={PLAYER}]'), flush=True)
            print('   ', platform(s), flush=True)

        enter_end('first')
        run = IN['the_end']
        s.cmd(f'{run}setblock 98 48 -2 air', f'{run}setblock 102 48 2 dirt', f'{run}setblock 98 49 0 stone', f'{run}setblock 98 51 0 stone',
              f'{run}setblock 98 52 0 stone', f'{run}setblock 99 49 2 chest')
        s.cmd(f'execute as {PLAYER} in overworld run tp @s 20.5 -60 4.5')
        time.sleep(4)
        enter_end('second', '45 20')
        s.cmd(f'execute as {PLAYER} in overworld run tp @s 20.5 -60 4.5')
        time.sleep(3)
        s.mark('cow')
        s.cmd('summon cow through 20 -59 0')
        time.sleep(3)
        print('a cow through the portal', where(s, '@e[name=through]'), flush=True)
        # The dragon dies by command; the exit portal opens.
        enter_end('third')
        s.load('the_end', 0, 0, 4)
        time.sleep(5)
        print('dragon', where(s, '@e[type=ender_dragon]'), flush=True)
        # Their places are in bds.log: end_fixture.py reads them there.
        s.ask('querytarget @e[type=ender_crystal]', TARGETS)
        time.sleep(1)
        s.mark('dragon-dies')
        s.cmd('kill @e[type=ender_dragon]')
        time.sleep(25)
        top = next((y for y in range(75, 50, -1) if 'nd Portal' in block_at(s, 'the_end', 1, y, 0)), None)
        print('exit portal at y', top, flush=True)
        if top is None:
            return
        for label, before in (('exit-1', []), ('exit-2', []), ('exit-spawnpoint', [f'spawnpoint {PLAYER} 8 -60 8'])):
            s.cmd(*before, f'execute as {PLAYER} in the_end run tp @s 6.5 {top + 1} 0.5')
            time.sleep(4)
            s.mark(label)
            s.cmd(f'execute as {PLAYER} in the_end run tp @s 1.5 {top} 0.5')
            time.sleep(6)
            print(label, 'before the credits end', where(s, f'@a[name={PLAYER}]'), flush=True)
            s.mark(f'{label}-credits-done')
            s.order(PLAYER, 'credits-done')
            time.sleep(6)
            print(label, 'after', where(s, f'@a[name={PLAYER}]'), flush=True)


# BDS refuses /damage on the dragon that names no player as its source.
BOSS = '@e[type=ender_dragon]'


def pose(s: Session, selector: str) -> tuple[int, float, float, float, float] | None:
    """Dimension, position and yaw of a selector's (first) target."""
    if 'Target data' not in s.ask(f'querytarget {selector}', TARGETS).string:
        return None
    text = ''
    while '"yRot"' not in text:
        text += s.bds.lines.get(timeout=10) + ' '
    s.bds.history.append(text)
    number = r'(-?[\d.]+(?:e[-+]?\d+)?)'
    return int(re.search(r'"dimension" : (-?\d+)', text)[1]), *(
        float(re.search(rf'"{key}" : {number}', text)[1]) for key in ('x', 'y', 'z', 'yRot'))


def shoot(s: Session, eye: tuple[float, float, float], at: tuple[float, float, float]) -> None:
    """The player, with a bow in hand, draws it fully and shoots at a point."""
    dx, dy, dz = (b - a for a, b in zip(eye, at))
    flat = math.hypot(dx, dz)
    s.order(PLAYER, 'use')
    time.sleep(1.15)
    s.order(PLAYER, f'look {math.degrees(math.atan2(-dx, dz)):.2f} {-math.degrees(math.atan2(dy, flat)) - flat * 0.05:.2f}')
    time.sleep(0.12)
    s.order(PLAYER, 'release-item')
    time.sleep(0.25)


# Where an arrow is aimed at a dragon, along and across its yaw, and up: which
# end the head is at comes out of the damage.
PARTS = [('yaw', 6.5, 0.0, 2.0), ('against', -6.5, 0.0, 2.0), ('middle', 0.0, 0.0, 2.0), ('left', 0.0, 4.5, 2.5), ('right', 0.0, -4.5, 2.5)]


def dragon(args: argparse.Namespace) -> None:
    """The dragon fight from the first arrival (Q21): flight, healing by the
    crystals, their loss, arrows in flight and while it perches, its breath
    and three bottles, fireballs, the death. The marks say which."""
    with Session('dragon', args.out, snapshot=True, difficulty='normal') as s:
        s.cmd(*QUIET, 'gamerule mobgriefing true', 'gamerule naturalregeneration false')
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')  # BDS asks for none after a death
        if args.old:
            s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'effect {PLAYER} slow_falling 100000 0 true')
        s.load('the_end', 0, 0, 4)
        here = f'execute as {PLAYER} in the_end run tp @s'
        run = IN['the_end']
        s.mark('arrive')
        s.cmd(f'{here} 60.5 80 0.5 90 0')
        time.sleep(1.0)
        # A place to watch from, 60 blocks out.
        s.cmd(f'{run}fill 58 79 -2 62 79 2 glass', f'{here} 60.5 80 0.5 90 0')
        for _ in range(12):
            s.ask('querytarget @e[type=ender_crystal]', TARGETS)
            time.sleep(5)
        s.mark('hurt')
        s.cmd(f'damage {BOSS} 60 entity_attack entity {PLAYER}')
        time.sleep(20)
        for number in range(3):
            s.mark(f'crystal-{number}')
            s.cmd('execute in the_end positioned 0 90 0 run kill @e[type=ender_crystal,c=1]')
            time.sleep(4)
        s.cmd('kill @e[type=ender_crystal]')
        # Arrows in flight: from beside the exit portal, aimed ahead of it.
        s.cmd(f'clear {PLAYER}', f'give {PLAYER} bow', f'give {PLAYER} arrow 192', f'{run}fill 14 69 14 18 69 18 glass', f'{here} 16.5 70 16.5 0 0')
        time.sleep(3)
        s.order(PLAYER, 'select 0')
        eye = (16.5, 71.62, 16.5)
        deadline = time.monotonic() + 75
        shots = 0
        while time.monotonic() < deadline:
            first = pose(s, BOSS)
            time.sleep(0.2)
            second = pose(s, BOSS)
            if not first or not second:
                break
            speed = [(b - a) / 0.26 for a, b in zip(first[1:4], second[1:4])]
            far = math.dist(eye, second[1:4])
            if far > 45 or abs(second[1]) < 4 and abs(second[3]) < 4:
                time.sleep(0.5)
                continue
            ahead = 1.35 + far / 80
            s.mark(f'flying-{shots}')
            shoot(s, eye, tuple(p + v * ahead + up for p, v, up in zip(second[1:4], speed, (0, 1.5, 0))))
            shots += 1
        print('shots at the flying dragon', shots, flush=True)
        # Beside the exit portal: it lands, breathes, charges.
        s.mark('at-the-portal')
        s.cmd(f'{here} 16.5 70 16.5 135 0')
        perches, shot, bottles, deadline = 0, 0, 0, time.monotonic() + 240
        resting = False
        while time.monotonic() < deadline and perches < 4:
            place_ = pose(s, BOSS)
            if not place_:
                break
            now = math.hypot(place_[1], place_[3]) < 3 and place_[2] < 72
            if now and not resting:
                perches += 1
                s.mark(f'perch-{perches}')
            elif resting and not now:
                s.mark(f'off-{perches}')
            resting = now
            if not now:
                time.sleep(0.4)
                continue
            if perches % 2 == 0 and bottles < 3 and (cloud := pose(s, '@e[type=area_effect_cloud]')):
                s.mark('bottles')
                s.cmd(f'clear {PLAYER}', f'give {PLAYER} glass_bottle 4', f'{here} {cloud[1]:.2f} {cloud[2]:.2f} {cloud[3]:.2f} 0 60')
                time.sleep(1.0)
                for bottles in range(1, 4):
                    s.mark(f'bottle-{bottles}')
                    s.order(PLAYER, 'use')
                    time.sleep(0.8)
                s.cmd(f'clear {PLAYER}', f'give {PLAYER} bow', f'give {PLAYER} arrow 192', f'{here} 16.5 70 16.5 135 0')
                time.sleep(1)
                continue
            if perches % 2:
                name, along, across, height = PARTS[shot % len(PARTS)]
                yaw = math.radians(place_[4])
                fx, fz = -math.sin(yaw), math.cos(yaw)
                s.mark(f'perched-{shot}-{name}')
                shoot(s, eye, (place_[1] + fx * along + fz * across, place_[2] + height, place_[3] + fz * along - fx * across))
                shot += 1
            else:
                time.sleep(0.3)
        print('perches', perches, 'shots while it perched', shot, 'bottles', bottles, flush=True)
        s.mark('fireballs')
        s.cmd(f'{run}fill 38 70 38 42 70 42 obsidian', f'{here} 40.5 72 40.5 135 0')
        time.sleep(45)
        s.mark('percent')
        for _ in range(4):
            s.cmd(f'damage {BOSS} 7 entity_attack entity {PLAYER}')
            time.sleep(2.5)
        s.mark('dies')
        s.cmd(f'damage {BOSS} 400 entity_attack entity {PLAYER}')
        time.sleep(20)
        s.mark('dead')
        s.cmd('testfor @e[type=xp_orb]')
        time.sleep(5)


def perch(args: argparse.Namespace) -> None:
    """A dragon on its perch (Q21): full-draw arrows at both its ends, its
    middle and its wings, and three bottles from one breath cloud."""
    run, stand = IN['the_end'], (16.5, 70, 16.5)
    here = f'execute as {PLAYER} in the_end run tp @s'
    with Session('perch', args.out, difficulty='normal') as s:
        s.cmd(*QUIET, 'gamerule naturalregeneration false')
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')  # BDS asks for none after a death
        s.cmd(f'effect {PLAYER} resistance 100000 4 true')
        s.load('the_end', 0, 0, 4)
        s.cmd(f'{here} 16.5 80 16.5')
        time.sleep(1)
        # Bedrock: the dragon breaks what is softer.
        s.cmd(f'{run}fill 15 69 15 18 69 18 bedrock', f'{run}fill 5 65 5 9 65 9 bedrock', f'{run}fill 5 66 5 9 70 9 air')
        bow = [f'clear {PLAYER}', f'give {PLAYER} bow', f'give {PLAYER} arrow 192']
        s.cmd(*bow, f'{here} 16.5 70 16.5 135 0')
        s.order(PLAYER, 'select 0')
        eye = (stand[0], stand[1] + 1.62, stand[2])
        perches, shot, clouds, deadline, resting, missed = 0, 0, 0, time.monotonic() + args.minutes * 60, False, 0
        while time.monotonic() < deadline and (shot < 15 or clouds < 2):
            if not (place_ := pose(s, BOSS)):
                missed += 1
                if missed > 20:
                    break
                time.sleep(0.5)
                continue
            missed = 0
            now = math.hypot(place_[1], place_[3]) < 3 and place_[2] < 72
            if now and not resting:
                perches += 1
                s.mark(f'perch-{perches}')
                if perches % 2 == 0:
                    # Near enough for it to breathe at.
                    s.cmd(f'clear {PLAYER}', f'give {PLAYER} glass_bottle 5', f'{here} 7.5 66 7.5 135 -20')
            elif resting and not now:
                s.mark(f'off-{perches}')
                s.cmd(*bow, f'{here} 16.5 70 16.5 135 0')
            resting = now
            if not now:
                time.sleep(0.3)
                continue
            if perches % 2:
                name, along, across, height = PARTS[shot % len(PARTS)]
                yaw = math.radians(place_[4])
                fx, fz = -math.sin(yaw), math.cos(yaw)
                s.cmd(f'{here} {stand[0]} {stand[1]} {stand[2]}')
                s.mark(f'perched-{shot}-{name}')
                shoot(s, eye, (place_[1] + fx * along + fz * across, place_[2] + height, place_[3] + fz * along - fx * across))
                shot += 1
                continue
            cloud = pose(s, '@e[type=area_effect_cloud,c=1]')
            if cloud and math.hypot(cloud[1], cloud[3]) < 14 and cloud[2] < 68:
                clouds += 1
                time.sleep(0.5)
                s.cmd(f'{here} {cloud[1]:.2f} {cloud[2]:.2f} {cloud[3]:.2f} 0 60')
                time.sleep(0.8)
                for bottle in range(1, 5):
                    s.mark(f'cloud-{clouds}-bottle-{bottle}')
                    s.order(PLAYER, 'use')
                    time.sleep(0.7)
                while (cloud := pose(s, '@e[type=area_effect_cloud]')) and (pose(s, BOSS) or (0, 0, 99))[2] < 72:
                    time.sleep(1)
        print('perches', perches, 'shots', shot, 'clouds', clouds, flush=True)


def bottles(args: argparse.Namespace) -> None:
    """Glass bottles used in the cloud a dragon's fireball leaves (Q21): in the
    air looking down and level, on the floor from outside, then on the floor
    under the player until the cloud gives no more."""
    here = f'execute as {PLAYER} in the_end run tp @s'
    with Session('bottles', args.out, difficulty='normal') as s:
        s.cmd(*QUIET, 'gamerule naturalregeneration false')
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'effect {PLAYER} fire_resistance 100000 0 true')
        s.load('the_end', 0, 0, 4)
        s.cmd(f'{IN["the_end"]}fill 20 67 20 50 67 50 bedrock', f'{IN["the_end"]}fill 20 68 20 50 80 50 air', f'{here} 35.5 68 35.5 135 0')
        deadline = time.monotonic() + args.minutes * 60
        while time.monotonic() < deadline:
            time.sleep(0.5)
            at = pose(s, '@e[type=area_effect_cloud]')
            if not at or not (21 < at[1] < 50 and 21 < at[3] < 50 and 67.5 < at[2] < 69.5):
                if at and not where(s, '@e[type=dragon_fireball]'):
                    s.cmd('kill @e[type=area_effect_cloud]')
                continue
            # The dragon would throw more clouds, and the player out of this one.
            s.cmd(f'kill {BOSS}', 'gamerule mobgriefing false')
            time.sleep(12)
            x, y, z = at[1], 68, at[3]
            block = f'{math.floor(x)} {y - 1} {math.floor(z)}'
            for label, dx, look, order in (
                    ('down', 0, '0 80', 'use'), ('level', 0, '0 0', 'use'),
                    ('outside', 9, '90 40', f'use-on {math.floor(x) + 7} {y - 1} {math.floor(z)} 1'),
                    ('reach', 9, '90 20', f'use-on {math.floor(x) + 5} {y - 1} {math.floor(z)} 1'),
                    *((f'floor-{n}', 0, '0 80', f'use-on {block} 1') for n in range(14))):
                s.cmd(f'clear {PLAYER}', f'give {PLAYER} glass_bottle 3', f'{here} {x + dx} {y} {z} {look}')
                time.sleep(0.9)
                s.order(PLAYER, 'select 0')
                time.sleep(0.15)
                s.mark(label)
                s.order(PLAYER, order)
                time.sleep(0.6)
                print(label, s.ask(f'clear {PLAYER} dragon_breath 0 0', r'item|ERROR').string.split('] ', 1)[-1], flush=True)
            break
        s.mark('end')


def crystals(args: argparse.Namespace) -> None:
    """The End's crystals (Q21): whether they come with doMobSpawning on while
    the island is generated, where they stand, how fast they heal the dragon, and
    what it loses with one."""
    run = IN['the_end']
    with Session('crystals', args.out, snapshot=True, difficulty='normal') as s:
        s.cmd('gamerule commandblockoutput false', 'gamerule randomtickspeed 0', 'gamerule naturalregeneration false')
        s.load('the_end', 0, 0, 4)
        time.sleep(2)
        print('before a player came:', where(s, '@e[type=ender_crystal]'), flush=True)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'effect {PLAYER} slow_falling 100000 0 true')
        here = f'execute as {PLAYER} in the_end run tp @s'
        s.mark('arrive')
        s.cmd(f'{here} 30.5 80 0.5 90 0')
        time.sleep(1)
        s.cmd(f'{run}fill 28 79 -2 32 79 2 glass', f'{here} 30.5 80 0.5 90 0')
        time.sleep(4)
        s.cmd('gamerule domobspawning false', 'kill @e[type=enderman]')
        s.ask('querytarget @e[type=ender_crystal]', TARGETS)
        time.sleep(2)
        for number, hurt in enumerate((60, 100)):
            s.mark(f'heals-{number}')
            s.cmd(f'damage {BOSS} {hurt} entity_attack entity {PLAYER}')
            time.sleep(45)
        # One crystal after the other, from the nearest to the middle on.
        for number in range(4):
            s.cmd(f'damage {BOSS} 5 entity_attack entity {PLAYER}')
            s.mark(f'crystal-{number}')
            s.cmd('execute in the_end positioned 0 90 0 run kill @e[type=ender_crystal,c=1]')
            time.sleep(6)
        # One broken by the dragon's enemies: a blow from the player's side.
        s.mark('crystal-hit')
        s.cmd('execute in the_end positioned 0 90 0 run damage @e[type=ender_crystal,c=1] 1 entity_attack entity @a[c=1]')
        time.sleep(6)
        s.mark('crystal-blast')
        s.cmd('execute in the_end positioned 0 90 0 at @e[type=ender_crystal,c=1] run summon tnt ~ ~1 ~')
        time.sleep(8)
        s.cmd('kill @e[type=ender_crystal]')
        s.mark('no-crystals')
        s.cmd(f'damage {BOSS} 10 entity_attack entity {PLAYER}')
        time.sleep(15)
        s.mark('percent')
        for _ in range(4):
            s.cmd(f'damage {BOSS} 7 entity_attack entity {PLAYER}')
            time.sleep(2.5)
        s.mark('refused')
        for cause in ('entity_attack', 'fall', 'magic', 'void', 'override', 'entity_explosion'):
            print(cause, s.ask(f'damage {BOSS} 3 {cause}', r'pplied damage|Could not|ERROR').string.split('] ', 1)[-1], flush=True)
            time.sleep(0.6)
        s.mark('dies')
        s.cmd(f'damage {BOSS} 1000 entity_attack entity {PLAYER}')
        time.sleep(20)
        s.mark('dead')
        s.cmd('testfor @e[type=xp_orb]')
        time.sleep(5)
        s.mark('end')


def crystal_loss(args: argparse.Namespace) -> None:
    """What the dragon loses when a crystal it is near is destroyed (Q21): by a
    player's blow, by an arrow's damage, and by one that nobody sent."""
    causes = [f'1 entity_attack entity {PLAYER}', f'1 projectile entity {PLAYER}', '1 entity_attack']
    with Session('crystal-loss', args.out, difficulty='normal') as s:
        s.cmd('gamerule commandblockoutput false', 'gamerule randomtickspeed 0', 'gamerule naturalregeneration false')
        s.load('the_end', 0, 0, 4)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'execute as {PLAYER} in the_end run tp @s 0.5 110 30.5 180 0',
              f'gamemode spectator {PLAYER}', 'gamerule domobspawning false', 'kill @e[type=enderman]')
        time.sleep(5)
        s.cmd(f'damage {BOSS} 300 entity_attack entity {PLAYER}')
        near = f'execute as {BOSS} at @s run '
        for number in range(9):
            # Until a crystal is within 20 blocks of it.
            for _ in range(200):
                if s.ask(f'{near}testfor @e[type=ender_crystal,r=20]', r'Found|No targets').string.count('Found'):
                    break
                time.sleep(0.1)
            time.sleep(0.6)
            s.mark(f'loss-{number}-{causes[number % 3].split()[1]}{"" if PLAYER in causes[number % 3] else "-nobody"}')
            s.cmd(f'{near}damage @e[type=ender_crystal,c=1] {causes[number % 3]}')
            time.sleep(3)
        s.mark('end')
        time.sleep(1)


def dragon_far(args: argparse.Namespace) -> None:
    """What a dragon summoned away from 0, 0 flies around: in the End and in
    the Overworld, a minute each, from the packets of a player below it."""
    with Session('dragon-far', args.out, difficulty='normal') as s:
        s.cmd(*QUIET, 'gamerule mobgriefing false')
        s.load('the_end', 1008, 1008, 4)
        s.load('overworld', 400, 400, 4)
        s.join(PLAYER)
        s.cmd(f'gamemode creative {PLAYER}')
        for dimension, x, y, z in (('overworld', 400, -60, 400), ('the_end', 1008, 70, 1008)):
            run = IN[dimension]
            if dimension == 'the_end':
                s.cmd(f'{run}fill {x - 2} {y - 1} {z - 2} {x + 2} {y - 1} {z + 2} glass')
            s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {x} {y} {z}')
            time.sleep(4)
            s.mark(f'far-{dimension}')
            s.cmd(f'{run}summon ender_dragon {x} {y + 40} {z}')
            for _ in range(24):
                print(dimension, tuple(round(v, 1) for v in pose(s, BOSS) or ()), flush=True)
                time.sleep(2.5)
            s.mark('end')
            s.cmd(f'kill {BOSS}')
            time.sleep(12)


def egg(args: argparse.Namespace) -> None:
    """A dragon egg clicked and hit fifty times each, and hit in creative: the
    marks and the block packets have where it went. With `--what high` it is
    clicked eighty times on a block in open air."""
    high = args.what == 'high'
    y = -30 if high else -60
    rows = [('high-click', 'use-on 8 {} 8 1', 'creative', 80)] if high else [
        ('click', 'use-on 8 {} 8 1', 'survival', 50), ('hit', 'action start 8 {} 8 2', 'survival', 50),
        ('creative-hit', 'action start 8 {} 8 2', 'creative', 5), ('creative-click', 'use-on 8 {} 8 1', 'creative', 5)]
    around = ((-10, -10, 7, 26), (8, -10, 26, 26))
    with Session('egg', args.out, difficulty='peaceful') as s:
        s.cmd(*QUIET)
        s.join(PLAYER)
        s.cmd(*(f'fill {x0} -60 {z0} {x1} -48 {z1} air' for x0, z0, x1, z1 in around))
        if high:
            s.cmd(f'setblock 8 {y - 1} 8 bedrock', f'fill 7 {y - 1} 4 9 {y - 1} 5 bedrock')
        s.cmd(f'tp {PLAYER} 8.5 {y} 5.5 0 30', f'clear {PLAYER}')
        time.sleep(3)
        for what, order, mode, times in rows:
            s.cmd(f'gamemode {mode} {PLAYER}')
            time.sleep(0.5)
            for number in range(times):
                # The one that moved: where it hangs in the air, or where it fell to.
                for x0, z0, x1, z1 in around:
                    s.cmd(*(f'fill {x0} {low} {z0} {x1} {low + 12} {z1} air replace dragon_egg' for low in ((-60, -42, -29) if high else (-60,))))
                s.cmd(f'setblock 8 {y} 8 dragon_egg')
                time.sleep(0.25)
                s.mark(f'{what}-{number}')
                s.order(PLAYER, order.format(y))
                time.sleep(0.25)
                if 'hit' in what:
                    # Let go: BDS takes the next start for the same dig otherwise.
                    s.order(PLAYER, f'action abort 8 {y} 8 2')
                time.sleep(0.2)
        s.mark('end')
        time.sleep(0.5)


def breeze(args: argparse.Namespace) -> None:
    """Whether an ender pearl a breeze threw back still pulls its thrower. A
    breeze that cannot move holds the pearl in its edge, so it is sent away half
    a second later (`sent`); `free` leaves it its legs, `none` has no breeze."""
    with Session('breeze', args.out, difficulty='easy') as s:
        s.cmd(*QUIET, 'gamerule falldamage false', 'gamerule mobgriefing false')
        s.join(OBSERVER)
        s.cmd(f'gamemode creative {OBSERVER}', f'tp {OBSERVER} 20.5 -60 8.5')
        s.join(PLAYER)
        for kind in ('none', 'none', *('sent',) * 6, *('free',) * 8, 'none'):
            s.cmd('kill @e[type=breeze]', f'kill {PEARL}', f'gamemode creative {PLAYER}', f'tp {PLAYER} 8.5 -60 1.5 0 0', f'clear {PLAYER}',
                  f'give {PLAYER} ender_pearl 16')
            time.sleep(1.2)
            if kind != 'none':
                s.cmd('summon breeze 8.5 -60 8.5')
                if kind == 'sent':
                    s.cmd('effect @e[type=breeze] slowness 1000 255 true')
                time.sleep(0.3)
            at = where(s, '@e[type=breeze]') or (0, 8.5, -60.0, 8.5)
            dx, dz = at[1] - 8.5, at[3] - 1.5
            s.order(PLAYER, 'select 0')
            s.order(PLAYER, f'look {math.degrees(math.atan2(-dx, dz)):.2f} 4')
            time.sleep(0.15)
            s.mark(f'throw-{kind}')
            s.order(PLAYER, 'use')
            time.sleep(0.2)
            # Away from the line of flight, so that being pulled shows.
            s.cmd(f'tp {PLAYER} 30.5 -60 30.5')
            time.sleep(0.4)
            held = where(s, PEARL)
            if kind == 'sent':
                s.cmd('tp @e[type=breeze] 8.5 -60 40.5')
            time.sleep(3.5)
            print(kind, 'after 0.6 s', held, 'then', where(s, PEARL), 'thrower', where(s, f'@a[name={PLAYER}]'), flush=True)


def four_crystals(s: Session) -> None:
    """Puts an end crystal on each side of the exit portal, the last one at the mark `crystal-3`."""
    here = f'execute as {PLAYER} in the_end run tp @s'
    s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'effect {PLAYER} slow_falling 100000 0 true')
    s.load('the_end', 0, 0, 2)
    top = next(y for y in range(75, 50, -1) if 'nd Portal' in block_at(s, 'the_end', 1, y, 0))
    s.cmd(f'{here} 7.5 {top + 1} 7.5 135 30')
    time.sleep(5)
    s.cmd(f'clear {PLAYER}', f'give {PLAYER} end_crystal 8')
    time.sleep(1)
    s.order(PLAYER, 'select 0')
    for number, (x, z) in enumerate(((3, 0), (0, 3), (-3, 0), (0, -3))):
        yaw = {(3, 0): 90, (0, 3): 180, (-3, 0): 270, (0, -3): 0}[(x, z)]
        s.cmd(f'{here} {x * 2 + 0.5} {top + 1} {z * 2 + 0.5} {yaw} 30')
        time.sleep(2.5)
        s.mark(f'crystal-{number}')
        s.order(PLAYER, f'use-on {x} {top} {z} 1')
        time.sleep(1.5)
    print('crystals', where(s, '@e[type=ender_crystal]'), flush=True)
    s.mark('waiting')


def respawn(args: argparse.Namespace) -> None:
    """The dragon summoned again with four crystals, tick by tick, and the same with the
    server stopped in the middle of it. `--world` is the world of a finished fight."""
    here = f'execute as {PLAYER} in the_end run tp @s'
    with Session('respawn', args.out, world_from=args.world, snapshot=True, difficulty='easy') as s:
        s.join(PLAYER)
        four_crystals(s)
        s.cmd(f'{here} 20.5 90 20.5 135 0', f'gamemode creative {PLAYER}')
        time.sleep(40)
        print('dragon', pose(s, BOSS), 'crystals', where(s, '@e[type=ender_crystal]'), flush=True)
        print('portal', block_at(s, 'the_end', 1, 66, 0), flush=True)
        # The second death, for its experience and what it leaves.
        s.cmd(f'effect {BOSS} clear', 'execute in the_end run setblock 0 70 0 air', f'{here} 20.5 90 20.5 135 0')
        time.sleep(1)
        s.mark('dies-again')
        s.cmd(f'damage {BOSS} 2000 entity_attack entity {PLAYER}')
        time.sleep(30)
        print('egg', block_at(s, 'the_end', 0, 70, 0), 'portal', block_at(s, 'the_end', 1, 66, 0), flush=True)
    with Session('respawn-cut', None, world_from=args.world, snapshot=True, difficulty='easy') as s:
        s.join(PLAYER)
        four_crystals(s)
        time.sleep(12)
        out = s.out
    with Session('respawn-resumed', None, world_from=out / 'world', snapshot=True, difficulty='easy') as s:
        s.join(PLAYER)
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'gamemode creative {PLAYER}', f'{here} 20.5 90 20.5 135 0')
        s.mark('back')
        time.sleep(45)
        print('dragon', pose(s, BOSS), 'crystals', where(s, '@e[type=ender_crystal]'), flush=True)
        print('portal', block_at(s, 'the_end', 1, 66, 0), flush=True)


def fight_record(args: argparse.Namespace) -> None:
    """The world database's record of the dragon fight: before anybody was in
    the End, during the fight, after the death, and with the respawn begun. One world,
    stopped and copied after each stage."""
    here = f'execute as {PLAYER} in the_end run tp @s'
    out = args.out

    def stage_(label: str, world: Path | None) -> Session:
        return Session(f'record-{label}', None, world_from=world, snapshot=True, difficulty='easy')

    with stage_('before', None) as s:
        s.cmd(*QUIET)
        s.load('the_end', 0, 0, 2)
        time.sleep(3)
        out = s.out
    with stage_('during', out / 'world') as s:
        s.join(PLAYER)
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'{here} 100 50 0')
        time.sleep(15)
        s.cmd(f'damage {BOSS} 50 entity_attack entity {PLAYER}')
        time.sleep(3)
        out = s.out
    with stage_('dying', out / 'world') as s:
        s.join(PLAYER)
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'{here} 100 50 0')
        time.sleep(4)
        print('the dragon after the restart', pose(s, BOSS), flush=True)
        s.cmd(f'kill {BOSS}')
        time.sleep(3)
        out = s.out
    with stage_('after', out / 'world') as s:
        s.join(PLAYER)
        s.cmd(f'effect {PLAYER} resistance 100000 4 true', f'{here} 100 50 0')
        time.sleep(20)
        print('dying when the server stopped, 20 s later:', pose(s, BOSS), flush=True)
        s.cmd(f'kill {BOSS}')
        s.load('the_end', 0, 0, 2)
        time.sleep(18)
        out = s.out
    with stage_('respawn', out / 'world') as s:
        s.join(PLAYER)
        four_crystals(s)
        time.sleep(args.wait)


def compass(args: argparse.Namespace) -> None:
    """Lodestone and recovery compasses across dimensions (Q13)."""
    with Session('compass', args.out, snapshot=True, difficulty='peaceful') as s:
        s.cmd(*QUIET, 'gamerule keepinventory true', 'gamerule doimmediaterespawn true')
        plates(s)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')  # BDS asks for none after a death
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'tp {PLAYER} 8.5 -60 5.5 0 30', 'setblock 8 -60 8 lodestone', f'clear {PLAYER}')
        time.sleep(3)
        home = f'execute as {PLAYER} in overworld run tp @s 8.5 -60 5.5 0 30'
        for label, count in (('one', 1), ('sixteen', 16)):
            s.cmd(f'clear {PLAYER}', f'give {PLAYER} compass {count}')
            time.sleep(1)
            s.order(PLAYER, 'select 0')
            s.mark(f'click-{label}')
            s.order(PLAYER, 'use-on 8 -60 8 1')
            time.sleep(2)
            s.mark(f'resync-{label}')
            s.order(PLAYER, 'resync')
            time.sleep(2)
        s.cmd(f'clear {PLAYER}', f'give {PLAYER} compass 1')
        time.sleep(1)
        s.mark('click-again')
        s.order(PLAYER, 'use-on 8 -60 8 1')
        time.sleep(2)
        s.mark('to-nether')
        s.cmd(f'execute as {PLAYER} in nether run tp @s 8 71 8')
        time.sleep(5)
        s.mark('back')
        s.cmd(home)
        time.sleep(5)
        s.mark('break')
        s.cmd('setblock 8 -60 8 air destroy')
        time.sleep(3)
        s.mark('place-again')
        s.cmd('setblock 8 -60 8 lodestone')
        time.sleep(3)
        s.cmd('execute in nether run setblock 8 71 12 lodestone', f'give {PLAYER} recovery_compass 1')
        time.sleep(1)
        s.mark('die-in-nether')
        s.cmd(f'execute as {PLAYER} in nether run tp @s 8 71 8')
        time.sleep(3)
        s.cmd(f'kill {PLAYER}')
        time.sleep(6)
        s.mark('die-at-home')
        s.cmd(f'kill {PLAYER}')
        time.sleep(6)
        s.mark('end')
        time.sleep(1)


def beds(args: argparse.Namespace) -> None:
    """Beds and respawn anchors in the Nether and the End (Q9)."""
    with Session('beds', args.out, snapshot=True, difficulty='easy') as s:
        s.cmd(*QUIET, 'gamerule doimmediaterespawn true', 'gamerule keepinventory true', 'gamerule dofiretick false',
              'time set 14000', 'gamerule dodaylightcycle false')
        plates(s)
        s.join(OBSERVER)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')  # BDS asks for none after a death

        def click(label: str, dimension: str, block: str, *before: str, item: str = '', clicks: int = 1, wait: float = 3.0) -> None:
            x, y, z = PLATE[dimension]
            run = IN[dimension]
            s.cmd(f'{run}fill {x - 7} {y} {z - 7} {x + 7} {y} {z + 7} stone', f'{run}fill {x - 7} {y + 1} {z - 7} {x + 7} {y + 8} {z + 7} air')
            s.cmd(f'execute as {OBSERVER} in {dimension} run tp @s {x + 6} {y + 1} {z + 6} 135 0', f'effect {OBSERVER} resistance 100 4 true')
            s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {x}.5 {y + 1} {z - 3}.5 0 30', f'clear {PLAYER}',
                  f'effect {PLAYER} instant_health 1 10', f'{run}setblock {x} {y + 1} {z} {block}')
            if item:
                s.cmd(f'give {PLAYER} {item}')
            s.cmd(*before)
            time.sleep(4)
            s.order(PLAYER, 'select 0')
            time.sleep(0.2)
            for n in range(clicks):
                s.mark(f'{label}-{n}')
                s.order(PLAYER, f'use-on {x} {y + 1} {z} 1')
                time.sleep(wait)
            print(label, 'block', block_at(s, dimension, x, y + 1, z), 'player', where(s, f'@a[name={PLAYER}]'), flush=True)

        bed = 'bed ["direction"=0,"head_piece_bit"=false]'
        for dimension in ('nether', 'the_end'):
            click(f'bed-{dimension}', dimension, bed)
            click(f'bed-{dimension}-rule-off', dimension, bed, 'gamerule respawnblocksexplode false')
            s.cmd('gamerule respawnblocksexplode true')
        for charge in range(5):
            click(f'anchor-{charge}', 'nether', f'respawn_anchor ["respawn_anchor_charge"={charge}]', clicks=2)
        click('anchor-0-glowstone', 'nether', 'respawn_anchor ["respawn_anchor_charge"=0]', item='glowstone 8', clicks=6, wait=1.2)
        click('anchor-end', 'the_end', 'respawn_anchor ["respawn_anchor_charge"=1]')
        click('anchor-end-rule-off', 'the_end', 'respawn_anchor ["respawn_anchor_charge"=1]', 'gamerule respawnblocksexplode false')


def deaths(args: argparse.Namespace) -> None:
    """Deaths in the Nether and the End and where the player comes back
    (Q10): every packet up to the first inputs after the respawn."""
    with Session('deaths', args.out, snapshot=True, difficulty='easy') as s:
        s.cmd(*QUIET, 'gamerule keepinventory true', 'time set 14000', 'gamerule dodaylightcycle false')
        plates(s)
        s.join(OBSERVER)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')  # BDS asks for none after a death
        x, y, z = PLATE['nether']
        s.cmd(f'execute as {OBSERVER} in nether run tp @s {x + 5} {y + 1} {z + 5}')

        def die(label: str, dimension: str, *before: str) -> None:
            x, y, z = PLATE[dimension]
            s.cmd(f'execute as {PLAYER} in {dimension} run tp @s {x - 3} {y + 1} {z - 3} 0 0', *before)
            time.sleep(4)
            s.mark(label)
            s.cmd(f'kill {PLAYER}')
            time.sleep(8)
            print(label, where(s, f'@a[name={PLAYER}]'), flush=True)

        for immediate in ('false', 'true'):
            s.cmd(f'gamerule doimmediaterespawn {immediate}')
            tag = 'immediate' if immediate == 'true' else 'waits'
            s.cmd(f'clearspawnpoint {PLAYER}')
            die(f'nether-no-spawn-{tag}', 'nether')
            die(f'end-no-spawn-{tag}', 'the_end')
            s.cmd(f'execute as {PLAYER} in overworld run tp @s 0.5 -60 0.5 -90 0', 'setblock 2 -60 0 bed ["direction"=3,"head_piece_bit"=false]')
            time.sleep(4)
            s.order(PLAYER, 'use-on 2 -60 0 1')
            time.sleep(1.5)
            s.order(PLAYER, 'stop-sleeping')
            time.sleep(1)
            die(f'nether-bed-{tag}', 'nether')
            for charge in (2, 1, 0):
                anchor = f'execute in nether run setblock {x} {y + 1} {z} respawn_anchor ["respawn_anchor_charge"={max(charge, 1)}]'
                s.cmd(f'execute as {PLAYER} in nether run tp @s {x}.5 {y + 1} {z - 2}.5 0 30', anchor)
                time.sleep(4)
                s.order(PLAYER, f'use-on {x} {y + 1} {z} 1')
                time.sleep(1.5)
                if charge == 0:
                    s.cmd(f'execute in nether run setblock {x} {y + 1} {z} respawn_anchor ["respawn_anchor_charge"=0]')
                die(f'nether-anchor-{charge}-{tag}', 'nether')
                print('   anchor now', s.ask(f'execute in nether run testforblock {x} {y + 1} {z} respawn_anchor '
                                             f'["respawn_anchor_charge"={max(charge - 1, 0)}]', ANSWERED).string.split('] ', 1)[-1], flush=True)
            s.cmd(f'execute as {PLAYER} in nether run tp @s {x}.5 {y + 1} {z - 2}.5 0 30', anchor)
            time.sleep(3)
            s.order(PLAYER, f'use-on {x} {y + 1} {z} 1')
            time.sleep(1.5)
            s.cmd(f'execute in nether run setblock {x} {y + 1} {z} air')
            die(f'nether-anchor-broken-{tag}', 'nether')


def lights(args: argparse.Namespace) -> None:
    """What lights a nether portal, several tries each (Q5): a player's flint
    and steel and fire charge, lightning, soul fire, a dispensed fire charge that
    meets obsidian; and what a stone set into a lit one leaves."""
    with Session('lights', args.out, difficulty='easy') as s:
        s.cmd(*QUIET)
        s.load('overworld', 8, 8)
        s.join(PLAYER)
        at = (8, -60, 8)

        def fresh(**options: object) -> None:
            s.cmd('fill 4 -61 4 14 -61 14 grass_block', 'fill 4 -60 4 14 -54 14 air')
            frame(s, 'overworld', at, 'x', 2, 3, **options)

        def portals() -> int:
            return sum(block_is(s, 'overworld', x, y, 8, 'portal') for x in (8, 9) for y in (-60, -59, -58))

        for label, item in (('flint', 'flint_and_steel'), ('charge', 'fire_charge')):
            for number in range(3):
                fresh()
                s.cmd(f'gamemode survival {PLAYER}', f'tp {PLAYER} 8.5 -60 5.5 0 40', f'clear {PLAYER}', f'give {PLAYER} {item}')
                time.sleep(2)
                s.order(PLAYER, 'select 0')
                s.mark(f'{label}-{number}')
                s.order(PLAYER, 'use-on 8 -61 8 1')
                time.sleep(1.5)
                print(label, number, 'portal blocks', portals(), flush=True)
        for label, lines in (('lightning', ['difficulty hard', 'summon lightning_bolt 8 -60 8']), ('soul-fire', ['setblock 8 -60 8 soul_fire']),
                             ('dispensed-charge', ['fill 8 -60 9 8 -60 9 stone', 'setblock 8 -60 7 dispenser ["facing_direction"=3]',
                                                   'replaceitem block 8 -60 7 slot.container 0 fire_charge', 'setblock 7 -60 7 redstone_block']),
                             ('beside-lava', ['setblock 8 -60 8 flowing_lava'])):
            for number in range(5 if label == 'lightning' else 3):
                fresh()
                s.cmd(f'gamemode creative {PLAYER}', f'tp {PLAYER} 8.5 -60 2.5 0 20')
                time.sleep(0.6)
                s.mark(f'{label}-{number}')
                s.cmd(*lines)
                time.sleep(3)
                print(label, number, 'portal blocks', portals(), 'cell', block_at(s, 'overworld', 8, -60, 8), flush=True)
        for number in range(6):
            fresh()
            s.cmd('setblock 8 -60 8 fire')
            time.sleep(1)
            s.mark(f'stone-in-{number}')
            s.cmd('setblock 9 -59 8 stone' if number % 2 == 0 else 'setblock 8 -59 8 stone')
            time.sleep(1.5)
            print('stone set into a lit portal at', '9' if number % 2 == 0 else '8', 'leaves', portals(), 'portal blocks', flush=True)


def buckets(args: argparse.Namespace) -> None:
    """A player with water in the Nether (Q8): buckets on stone and into a
    cauldron, ice broken with and without Silk Touch, a wet sponge placed."""
    with Session('buckets', args.out, difficulty='peaceful') as s:
        s.cmd(*QUIET)
        plates(s)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')
        for dimension in ('nether', 'overworld'):
            x, y, z = PLATE[dimension]
            run = IN[dimension]
            for label, block, give, orders in (
                    ('water-bucket', None, 'water_bucket', [f'use-on {x} {y} {z} 1']),
                    ('cod-bucket', None, 'cod_bucket', [f'use-on {x} {y} {z} 1']),
                    ('creative-water-bucket', None, 'water_bucket', [f'use-on {x} {y} {z} 1']),
                    ('cauldron', 'cauldron', 'water_bucket', [f'use-on {x} {y + 1} {z} 1']),
                    ('wet-sponge', None, 'wet_sponge', [f'use-on {x} {y} {z} 1']),
                    ('ice', 'ice', 'diamond_pickaxe', [f'mine {x} {y + 1} {z} 1 0']),
                    ('ice-silk', 'ice', 'diamond_pickaxe', [f'mine {x} {y + 1} {z} 1 0'])):
                s.cmd(f'{run}fill {x - 7} {y + 1} {z - 7} {x + 7} {y + 4} {z + 7} air', 'kill @e[type=item]', 'kill @e[type=cod]',
                      f'gamemode {"creative" if label.startswith("creative") else "survival"} {PLAYER}',
                      f'execute as {PLAYER} in {dimension} run tp @s {x}.5 {y + 1} {z - 2}.5 0 45', f'clear {PLAYER}', f'give {PLAYER} {give}')
                if block:
                    s.cmd(f'{run}setblock {x} {y + 1} {z} {block}')
                time.sleep(3)
                if label == 'ice-silk':
                    s.cmd(f'enchant {PLAYER} silk_touch 1')
                    time.sleep(0.5)
                s.order(PLAYER, 'select 0')
                s.mark(f'{label}-{dimension}')
                for order in orders:
                    s.order(PLAYER, order)
                time.sleep(2.5)
                s.order(PLAYER, 'stop')
                print(dimension, label, 'cell:', block_at(s, dimension, x, y + 1, z), flush=True)
                s.mark('end')


def piglins(args: argparse.Namespace) -> None:
    """Zombified piglins out of nether portals (Q18): sixteen portals of
    21 x 21 in the Overworld with fast random ticks, then put out and lit again
    over and over."""
    spots = [(6 + 28 * (i % 4), -60, 6 + 24 * (i // 4)) for i in range(16)]
    with Session('piglins', args.out, difficulty='hard') as s:
        s.cmd('gamerule commandblockoutput false', 'gamerule domobspawning false', 'gamerule randomtickspeed 0', 'gamerule dofiretick true')
        s.load_chunks('overworld', 0, 0, 7, 7)
        s.await_loaded('overworld', [(x * 16, z * 16) for x in range(8) for z in range(8)])
        for x, y, z in spots:
            place(s, 'overworld', (x, y, z), 'x', 21, 21, {}, (0, 0))
        time.sleep(3)

        def lit_ones() -> int:
            return sum(block_is(s, 'overworld', x + 20, y + 20, z, 'portal') for x, y, z in spots)

        print('lit', lit_ones(), 'of', len(spots), flush=True)
        s.join(PLAYER)
        s.cmd(f'gamemode creative {PLAYER}', f'tp {PLAYER} 56 -30 60', 'gamerule domobspawning true')
        time.sleep(3)
        for difficulty, speed in (('hard', 1000), ('hard', 1), ('easy', 1000), ('peaceful', 1000)):
            s.cmd('gamerule randomtickspeed 0', 'kill @e[type=!player]', f'difficulty {difficulty}')
            time.sleep(2)
            s.mark(f'ticks-{difficulty}-{speed}')
            s.cmd(f'gamerule randomtickspeed {speed}')
            time.sleep(40)
            s.mark('stop')
        s.cmd('gamerule randomtickspeed 0', 'difficulty hard', 'kill @e[type=!player]')
        print('still lit', lit_ones(), flush=True)
        s.mark('lit-again')
        for _ in range(25):
            for x, y, z in spots:
                s.cmd(f'fill {x} {y} {z} {x + 20} {y + 20} {z} air', f'setblock {x} {y} {z} fire')
        time.sleep(2)
        s.mark('stop')
        print('lit at the end', lit_ones(), flush=True)


def probe_pack(world: Path) -> None:
    """A world folder with a behaviour pack of one actor, `sweep:probe`, that
    tags itself with what the brightness and daytime filters say to it."""
    pack, version = world / 'behavior_packs' / 'probe', [1, 0, 0]
    ids = ['5b0f3c52-3d0c-4f4e-9a51-1d6f6a2f0b01', '5b0f3c52-3d0c-4f4e-9a51-1d6f6a2f0b02']
    (pack / 'entities').mkdir(parents=True)
    write = lambda path, value: path.write_text(json.dumps(value), encoding='utf-8')
    write(pack / 'manifest.json', {'format_version': 2, 'header': {
        'name': 'probe', 'description': 'probe', 'uuid': ids[0], 'version': version, 'min_engine_version': [1, 21, 0]},
        'modules': [{'type': 'data', 'uuid': ids[1], 'version': version}]})
    write(world / 'world_behavior_packs.json', [{'pack_id': ids[0], 'version': version}])
    # Each step of a hundredth has its own tag: the lowest one missing is the brightness.
    tests = {f'b{step:03}': {'test': 'is_brightness', 'operator': '>=', 'value': step / 100} for step in range(1, 101)}
    tests |= {'day': {'test': 'is_daytime', 'value': True}, 'night': {'test': 'is_daytime', 'value': False}}
    write(pack / 'entities' / 'probe.json', {'format_version': '1.21.0', 'minecraft:entity': {
        'description': {'identifier': 'sweep:probe', 'is_spawnable': False, 'is_summonable': True},
        'components': {'minecraft:physics': {'has_gravity': False, 'has_collision': False}, 'minecraft:collision_box': {'width': 0.5, 'height': 0.5},
                       'minecraft:type_family': {'family': ['probe']}, 'minecraft:health': {'value': 10},
                       'minecraft:environment_sensor': {'triggers': [{'filters': test, 'event': f'sweep:{tag}'} for tag, test in tests.items()]}},
        'events': {f'sweep:{tag}': {'queue_command': {'command': f'tag @s add {tag}'}} for tag in tests}}})


def filters(args: argparse.Namespace) -> None:
    """What `is_brightness` and `is_daytime` say in each dimension (Q11): in
    closed cells of each light level, and in the open at noon and at midnight."""
    import tempfile

    with tempfile.TemporaryDirectory() as folder:
        world = Path(folder) / 'world'
        world.mkdir()
        probe_pack(world)
        with Session('filters', args.out, world_from=world, difficulty='easy') as s:
            s.cmd(*QUIET, 'gamerule dodaylightcycle false', 'time set noon')
            plates(s, height=16)
            s.load('overworld', *PLATE['overworld'][::2])
            names = []
            for dimension, (x, y, z) in PLATE.items():
                run = IN[dimension]
                for level in range(16):
                    cx, cz = x - 6 + 4 * (level % 4), z - 6 + 4 * (level // 4)
                    s.cmd(f'{run}fill {cx - 1} {y + 1} {cz - 1} {cx + 1} {y + 3} {cz + 1} stone',
                          f'{run}setblock {cx} {y + 2} {cz} {f"light_block_{level}" if level else "air"}')
            time.sleep(3)
            for when in ('noon', 'midnight'):
                s.cmd(f'time set {when}')
                time.sleep(3)
                for dimension, (x, y, z) in PLATE.items():
                    run = IN[dimension]
                    if when == 'noon':
                        for level in range(16):
                            cx, cz = x - 6 + 4 * (level % 4), z - 6 + 4 * (level // 4)
                            names.append(f'{dimension}-{level}')
                            s.cmd(f'{run}summon sweep:probe {cx} {y + 2} {cz}', f'{run}tag @e[type=sweep:probe,x={cx},y={y + 2},z={cz},r=1,c=1] add {names[-1]}')
                    names.append(f'{dimension}-open-{when}')
                    s.cmd(f'{run}summon sweep:probe {x - 6} {y + 12 + 2 * (when == "noon")} {z - 6}',
                          f'{run}tag @e[type=sweep:probe,x={x - 6},y={y + 12 + 2 * (when == "noon")},z={z - 6},r=1,c=1] add {names[-1]}')
                time.sleep(4)
            for name in names:
                line = s.ask(f'tag @e[tag={name}] list', r'has .*tags|No targets|ERROR').string.split('] ', 1)[-1]
                tags = re.findall(r'b\d{3}|day|night', line.replace(name, ''))
                steps = sorted(int(tag[1:]) for tag in tags if tag.startswith('b'))
                print(name, 'brightness', steps[-1] / 100 if steps else 0, [t for t in tags if not t.startswith('b')], line[:90] if not tags else '', flush=True)


def caps(args: argparse.Namespace) -> None:
    """Whether monsters of the Overworld take room from the Nether's (Q18): a
    player in each, the Overworld empty by day, then with `--husks`, then empty."""
    with Session('caps', args.out, difficulty='normal', gamemode='creative') as s:
        s.cmd('gamerule domobspawning false', 'gamerule commandblockoutput false', 'gamerule dofiretick false', 'gamerule mobgriefing false',
              'gamerule domobloot false', 'gamerule dodaylightcycle false', 'time set noon', 'gamerule maxentitycramming 0')
        s.join(OBSERVER)
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        x, y, z = WATCHTOWERS['SoulSand']  # its skeletons come fast
        s.cmd(f'tp {OBSERVER} 8.5 -60 8.5', f'execute as {PLAYER} in nether run tp @s {x}.5 {y} {z}.5')
        time.sleep(6)
        s.cmd(f'execute in nether run fill {x - 1} {y - 1} {z - 1} {x + 1} {y + 2} {z + 1} glass',
              f'execute in nether run fill {x} {y} {z} {x} {y + 1} {z} air', f'execute as {PLAYER} in nether run tp @s {x}.5 {y} {z}.5')
        for number, phase in enumerate(('empty', 'full', 'empty-again')):
            s.cmd('gamerule domobspawning false', 'kill @e[type=!player]')
            time.sleep(2)
            s.cmd('kill @e[type=!player]')
            if phase == 'full':
                s.cmd(*(f'summon husk {-14 + 3 * dx} -60 {14 + 3 * dz}' for dx in range(14) for dz in range(16) if 16 * dx + dz < args.husks))
                time.sleep(3)
            s.mark(phase)
            s.cmd('gamerule domobspawning true')
            for _ in range(5):
                time.sleep(15)
                names = [s.ask(f'testfor @e[{which}]', r'Found|No targets').string for which in ('type=!player', 'type=husk')]
                print(phase, 'mobs', *(name.count(',') + 1 if 'Found' in name else 0 for name in names), flush=True)
            s.mark(f'{phase}-end')


def fortress(args: argparse.Namespace) -> None:
    """What spawns in a fortress (Q18), seen by a player in a glass cell on its
    bricks: three minutes left alone, then with every mob removed each 20 s.
    Read by `fortress-table`, which looks up the block under each one."""
    import saved_world

    x, z = args.at
    with Session('fortress-world', args.out, snapshot=True, difficulty='normal', level_type='DEFAULT') as s:
        s.cmd(*QUIET)
        s.load('nether', x, z, 4)
        time.sleep(2)
        out = s.out
    world = saved_world.SavedWorld(out / 'world')
    names = {}
    for bx in range(x - 40, x + 41):
        for bz in range(z - 40, z + 41):
            for y in range(40, 100):
                names[bx, y, bz] = world.block(1, bx, y, bz)[0]
    floor = {at for at, name in names.items() if name == 'minecraft:nether_brick' and all(
        names.get((at[0], at[1] + up_, at[2])) == 'minecraft:air' for up_ in (1, 2))}
    if not floor:
        raise SystemExit('no brick floor here')
    stand = max(floor, key=lambda at: sum((at[0] + dx, at[1], at[2] + dz) in floor for dx in range(-24, 25) for dz in range(-24, 25)))
    print('floor blocks', len(floor), 'standing on', stand, flush=True)
    x, y, z = stand[0], stand[1] + 1, stand[2]
    with Session('fortress', None, world_from=out / 'world', snapshot=True, difficulty='normal', gamemode='creative', level_type='DEFAULT') as s:
        s.cmd('gamerule domobspawning false', 'gamerule commandblockoutput false', 'gamerule dofiretick false', 'gamerule domobloot false',
              'gamerule mobgriefing false', 'execute in nether run tickingarea remove_all')
        s.join(PLAYER)
        s.order(PLAYER, 'subchunks 0 0 0 0 1')
        s.cmd(f'execute as {PLAYER} in nether run tp @s {x}.5 {y} {z}.5')
        time.sleep(6)
        s.cmd(f'execute in nether run fill {x - 1} {y} {z - 1} {x + 1} {y + 2} {z + 1} glass',
              f'execute in nether run fill {x} {y} {z} {x} {y + 1} {z} air', f'execute as {PLAYER} in nether run tp @s {x}.5 {y} {z}.5')
        s.cmd('kill @e[type=!player]')
        time.sleep(3)
        s.mark('left-alone')
        s.cmd('gamerule domobspawning true')
        time.sleep(180)
        for _ in range(10):
            s.mark('kill')
            s.cmd('gamerule domobspawning false', 'kill @e[type=!player]')
            time.sleep(1.5)
            s.cmd('kill @e[type=!player]')
            time.sleep(1)
            s.mark('spawn')
            s.cmd('gamerule domobspawning true')
            time.sleep(17)
        s.mark('end')


def fortress_table(args: argparse.Namespace) -> None:
    """Prints what a `fortress` capture saw appear, by the block under it."""
    import collections

    import saved_world

    world = saved_world.SavedWorld(args.capture / 'world')
    label, counts = None, {}
    for _, _, _, name, fields in packets(args.capture / PLAYER, '--name', 'Text,AddActor'):
        if name == 'Text':
            label = match[1] if (match := MARK.search(fields)) else label
        elif label in ('left-alone', 'spawn'):
            kind = re.search(r'actor_type: "minecraft:(\w+)"', fields)[1]
            x, y, z = (math.floor(float(value)) for value in
                       re.search(r'position: Vec3 \{ x: ([^,]+), y: ([^,]+), z: ([^ ]+) \}', fields).groups())
            under = next((block for down in range(1, 4) if (block := world.block(1, x, y - down, z)[0][10:]) != 'air'), 'air')
            counts.setdefault(label, collections.Counter())[kind, under] += 1
    for label, counter in counts.items():
        print(label, *(f'{kind} on {under}: {count}' for (kind, under), count in counter.most_common()), sep='\n   ')


def locate(args: argparse.Namespace) -> None:
    """Where /locate finds structures and biomes of the Nether and the End
    from a grid of points, and across dimensions (Q23).
    `locate_fixture.py` reads the answers."""
    with Session('locate', args.out, level_type='DEFAULT') as s:
        for dimension, names in () if args.what == 'others' else (('nether', ['fortress', 'bastion_remnant', 'ruined_portal']), ('the_end', ['end_city'])):
            for name in names:
                for x in range(-args.reach, args.reach + 1, args.step):
                    for z in range(-args.reach, args.reach + 1, args.step):
                        line = s.ask(f'execute in {dimension} positioned {x} 64 {z} run locate structure {name}', r'nearest|ould not|ERROR|No ').string
                print(dimension, name, '|', line.split('] ', 1)[-1], flush=True)
        for line in ('locate structure fortress', 'execute in nether run locate structure village', 'execute in the_end run locate structure fortress',
                     'execute in nether run locate biome minecraft:warped_forest', 'locate biome minecraft:warped_forest',
                     'execute in the_end run locate biome minecraft:the_end', 'execute in nether run locate biome minecraft:plains',
                     'execute in nether positioned 1000 64 0 run locate biome minecraft:warped_forest',
                     'execute in nether run locate structure stronghold'):
            print(line, '->', s.ask(line, r'nearest|ould not|ERROR|No |found', 90).string.split('] ', 1)[-1], flush=True)


def idle(args: argparse.Namespace) -> None:
    """A ticking area in the Nether and the End with nobody there, and after a
    restart with nobody online (Q19): how far a cow walks, and how many of 64
    dirt a hopper line moves (read the chests with `saved_world.py`)."""
    out = args.out
    with Session('idle', out, snapshot=True) as s:
        s.cmd('gamerule domobspawning false', 'gamerule randomtickspeed 0')
        plates(s)
        s.join(PLAYER)
        for dimension, (x, y, z) in PLATE.items():
            run = IN[dimension]
            s.cmd(f'{run}setblock {x} {y + 3} {z} hopper', f'{run}setblock {x} {y + 2} {z} hopper ["facing_direction"=0]',
                  f'{run}setblock {x} {y + 1} {z} chest', f'{run}replaceitem block {x} {y + 3} {z} slot.container 0 dirt 64',
                  f'{run}summon cow walker_{dimension} {x + 3} {y + 1} {z + 3}', f'{run}summon chicken chick {x - 3} {y + 1} {z - 3} minecraft:entity_born')
        for _ in range(3):
            for dimension in PLATE:
                print(dimension, 'cow', where(s, f'@e[name=walker_{dimension}]'), flush=True)
            time.sleep(8)
        out = s.out
    with Session('idle-restarted', world_from=out / 'world', snapshot=True) as s:
        for _ in range(3):
            for dimension in PLATE:
                print('nobody online:', dimension, 'cow', where(s, f'@e[name=walker_{dimension}]'), flush=True)
            time.sleep(8)


# Actors prepared beside a portal, twice: `go` is put into it, `stay` is not.
# {who} is the name, {at} a selector for it, {x} {y} {z} its place.
# Carts, boats and TNT take no name from `summon`: {near} is the one in this pen.
KEPT = {
    'cow': ['summon cow {who} {x} {y} {z}', 'damage {at} 4 override', 'effect {at} speed 600 1', 'effect {at} fire_resistance 300 0'],
    'baby': ['summon pig {x} {y} {z} 0 0 minecraft:entity_born {who}'],
    'zombie': ['summon zombie {who} {x} {y} {z}', 'replaceitem entity {at} slot.armor.head 0 iron_helmet', 'replaceitem entity {at} slot.weapon.mainhand 0 iron_sword'],
    'cart': ['summon chest_minecart {x} {y} {z}', 'replaceitem entity {near} slot.inventory 3 diamond 17'],
    'tnt': ['summon tnt {x} {y} {z}'],
    'stand': ['summon armor_stand {who} {x} {y} {z}', 'replaceitem entity {at} slot.armor.chest 0 iron_chestplate'],
    'sheep': ['summon sheep {who} {x} {y} {z}', 'tag {at} add marked', 'scoreboard players set {at} trips 5'],
    'rider': ['summon boat {x} {y} {z}', 'summon pig {who}_pig {x} {y} {z}', 'ride @e[name={who}_pig] start_riding {near}'],
}


UNNAMED = {'cart': 'chest_minecart', 'tnt': 'tnt', 'rider': 'boat'}


def unnamed(kind: str, x: int, z: int) -> str:
    return f'@e[type={UNNAMED.get(kind, kind)},x={x},y=-60,z={z},r=2,c=1]'


def kept(args: argparse.Namespace) -> None:
    """What an actor keeps through a nether portal (Q7): the saved records of
    travellers and of twins that stayed, compared by `kept-table`."""
    with Session('kept', args.out, snapshot=True, difficulty='easy') as s:
        s.cmd(*QUIET, 'gamerule tntexplodes false', 'scoreboard objectives add trips dummy', 'time set midnight',
              'gamerule dodaylightcycle false')
        s.load_chunks('overworld', 0, 0, 9, 3)
        s.load('nether', 8, 3)
        s.await_loaded('overworld', [(x * 16, z * 16) for x in range(10) for z in range(4)])
        lit(s, 'nether', (4, 70, 2))
        for i, (kind, lines) in enumerate(KEPT.items()):
            x = 6 + 16 * i
            place(s, 'overworld', (x, -60, 8), 'x', 2, 3, {}, (0, 0))
            for who, z in ((f'go_{kind}', 13), (f'stay_{kind}', 25)):
                s.cmd(f'fill {x - 1} -60 {z - 1} {x + 3} -59 {z + 1} glass', f'fill {x} -60 {z} {x + 2} -59 {z} air')
                if kind != 'tnt':
                    s.cmd(*(line.format(who=who, at=f'@e[name={who}]', near=unnamed(kind, x + 1, z), x=x + 1, y=-60, z=z)
                            for line in lines))
        time.sleep(3)
        s.cmd(*(line.format(x=6 + 16 * list(KEPT).index('tnt') + 1, y=-60, z=z)
                for way, z in (('go', 13), ('stay', 25)) for line in KEPT['tnt']))
        time.sleep(0.5)
        s.cmd('scoreboard players test @e[name=go_sheep] trips 5 5')
        for i, kind in enumerate(KEPT):
            x = 6 + 16 * i + 1
            s.cmd(f'tp {unnamed(kind, x, 13) if kind in UNNAMED else f"@e[name=go_{kind}]"} {x} -60 8')
        time.sleep(1.5)
        s.cmd('testfor @e[tag=marked]', 'scoreboard players test @e[name=go_sheep] trips 5 5',
              'scoreboard players test @e[name=stay_sheep] trips 5 5', 'scoreboard players list')
        time.sleep(1)


def kept_table(args: argparse.Namespace) -> None:
    """Prints where the saved records of the twins of `kept` differ."""
    import le_nbt
    import saved_world

    actors = {}
    world = saved_world.SavedWorld(args.capture / 'world').db
    records = {key[11:]: le_nbt.plain(le_nbt.read(value)[1]) for key, value in world.items() if key.startswith(b'actorprefix')}
    # `digp`, the chunk, the dimension when it is not the Overworld -> the ids of the chunk's actors.
    for key, value in world.items():
        if key.startswith(b'digp'):
            nether = len(key) == 16
            for at in range(0, len(value), 8):
                record = records[value[at:at + 8]]
                name = record.get('CustomName') or next(
                    (('go_' if nether or record['Pos'][2] < 19 else 'stay_') + kind for kind, name in UNNAMED.items()
                     if record['identifier'] == f'minecraft:{name}'), record['identifier'])
                actors[name] = {**record, 'nether': nether}
    for kind in [*KEPT, 'rider_pig']:
        go, stay = actors.get(f'go_{kind}'), actors.get(f'stay_{kind}')
        if not go or not stay:
            print(kind, 'missing:', 'traveller' if not go else 'twin')
            continue
        print(kind, 'in the Nether' if go['nether'] else 'STILL THERE', go['UniqueID'], {
            key: (go.get(key), stay.get(key)) for key in sorted({*go, *stay})
            if go.get(key) != stay.get(key) and key not in ('internalComponents', 'CustomName', 'Pos', 'UniqueID', 'nether')})


# Places without any natural spot for a portal: the height of the Overworld
# portal, and what fills the Nether 21 blocks around from y 1 to 121 (block, from, to).
FORCED = {
    'rock-70': (70, [('netherrack', 1, 121)]),
    'rock-low': (-60, [('netherrack', 1, 121)]),
    'rock-high': (200, [('netherrack', 1, 121)]),
    'lava-70': (70, [('lava', 1, 40), ('air', 41, 121)]),
    'lava-low': (-60, [('lava', 1, 40), ('air', 41, 121)]),
    'air-110': (110, [('air', 1, 121)]),
    'ledge': (70, [('lava', 1, 40), ('air', 41, 121)]),
}


def forced(args: argparse.Namespace) -> None:
    """The portal BDS builds where the Nether has no room for one (Q5): in
    rock, over lava, in open air, over a ledge one block wide."""
    with Session('forced', args.out, snapshot=True, gamemode='creative') as s:
        s.cmd(*QUIET, 'gamerule dofiretick true')
        s.join(PLAYER)
        for i, (name, (height, fill)) in enumerate(FORCED.items()):
            x, z = 1000 + 300 * i, 1000  # further apart than BDS looks for a portal
            s.load('nether', x, z, 3)
            for block, low, high in fill:
                for y in range(low, high + 1, 16):
                    s.cmd(f'execute in nether run fill {x - 21} {y} {z - 21} {x + 21} {min(y + 15, high)} {z + 21} {block}')
            if name == 'ledge':
                s.cmd(f'execute in nether run fill {x - 21} 70 {z + 5} {x + 21} 70 {z + 5} netherrack')
            s.cmd(f'execute as {PLAYER} in overworld run tp @s {8 * x + 20} -60 {8 * z}')
            s.await_loaded('overworld', [(8 * x, 8 * z)])
            time.sleep(1)
            lit(s, 'overworld', (8 * x, height, 8 * z))
            time.sleep(1)
            out = enter(s, f'forced-{name}', 'overworld', f'{8 * x + 1} {height} {8 * z + 0.5}', 25)
            print(name, 'ideal', (x, height, z), '->', out and tuple(round(a, 2) for a in out), flush=True)
            time.sleep(1.5)
            s.cmd(f'execute as {PLAYER} in overworld run tp @s {8 * x + 20} -60 {8 * z}', 'execute in nether run tickingarea remove_all')
            time.sleep(1)


def gateway(args: argparse.Namespace) -> None:
    """Through the End gateways (Q22), on a copy of the world a run of `end`
    left: the player twice, back again, a cow, an ender pearl."""
    gate = (91, 75, -29)
    here = f'execute as {PLAYER} in the_end run tp @s'
    with Session('gateway', args.out, world_from=args.world, snapshot=True, difficulty='peaceful') as s:
        s.join(PLAYER)
        s.cmd(f'gamemode creative {PLAYER}', f'{here} 86.5 80 -28.5 -90 0')
        time.sleep(1)
        # A floor beside the gateway, level with it.
        s.cmd('execute in the_end run fill 84 74 -31 89 74 -26 glass')

        def beside(yaw: str = '-90 0') -> None:
            s.cmd(f'{here} 86.5 75 -28.5 {yaw}')
            time.sleep(4)

        if args.what == 'all':
            for label, yaw in (('player-1', '-90 0'), ('player-2', '30 20')):
                beside(yaw)
                s.mark(label)
                s.cmd(f'{here} 91.5 75 -28.5')
                time.sleep(8)
                print(label, pose(s, f'@a[name={PLAYER}]'), flush=True)
                s.mark(f'{label}-stay')
                time.sleep(6)
            out = pose(s, f'@a[name={PLAYER}]')
            partner = next((actor for actor in args.partner), None)
            s.mark('back')
            s.cmd(f'{here} {partner}')
            time.sleep(8)
            print('from the partner', partner, 'to', pose(s, f'@a[name={PLAYER}]'), 'was at', out, flush=True)
            beside()
            s.mark('cow')
            s.cmd(f'execute in the_end run summon cow gatecow {gate[0]} {gate[1]} {gate[2]}')
            time.sleep(4)
            print('cow', where(s, '@e[name=gatecow]'), flush=True)
        for number in range(3):
            beside()
            s.cmd(f'clear {PLAYER}', f'give {PLAYER} ender_pearl 16')
            time.sleep(0.7)
            s.order(PLAYER, 'select 0')
            s.order(PLAYER, 'look -90 16')  # under the bedrock above the gateway
            time.sleep(0.2)
            s.mark(f'pearl-{number}')
            s.order(PLAYER, 'use')
            time.sleep(5)
            print('pearl', number, 'thrower', pose(s, f'@a[name={PLAYER}]'), 'pearl', where(s, PEARL), flush=True)
        s.mark('end')


def shulker(args: argparse.Namespace) -> None:
    """A shulker (Q22): peeking, its bullets and their hits, teleports when it
    is hurt below half health, its colour, what it drops."""
    x, y, z = PLATE['the_end']
    run = IN['the_end']
    here = f'execute as {PLAYER} in the_end run tp @s {x - 4}.5 {y + 1} {z}.5 -90 0'
    box = '@e[type=shulker]'
    with Session('shulker', args.out, difficulty='normal') as s:
        s.cmd(*QUIET, 'gamerule naturalregeneration false')
        plates(s, height=16)
        s.join(PLAYER)
        s.order(PLAYER, 'loading-screen off')
        # A bay of glass, open towards the shulker: levitation would carry the player away.
        s.cmd(f'{run}fill {x - 6} {y + 1} {z - 2} {x - 3} {y + 5} {z + 2} glass', f'{run}fill {x - 5} {y + 1} {z - 1} {x - 3} {y + 4} {z + 1} air')
        s.cmd(f'effect {PLAYER} health_boost 100000 40 true', here, f'effect {PLAYER} instant_health 1 20 true')
        time.sleep(4)
        s.mark('shoots')
        s.cmd(f'{run}summon shulker {x + 3} {y + 1} {z}')
        time.sleep(30)
        s.mark('alone')
        s.cmd(f'gamemode creative {PLAYER}', f'effect {PLAYER} clear', here)
        time.sleep(25)
        # Hurt while shut and while open: the health of each hit is in the packets.
        for number in range(6):
            s.mark(f'hurt-{number}')
            s.cmd(f'{run}damage @e[type=shulker] 2 entity_attack entity {PLAYER}')
            time.sleep(1.2)
        # Twelve health left, then hit after hit of one, healed again in between.
        s.mark('low')
        s.cmd('kill @e[type=shulker]')
        time.sleep(2)
        s.cmd(f'{run}summon shulker {x + 3} {y + 1} {z}')
        time.sleep(1)
        s.cmd(f'{run}damage @e[type=shulker] 18 override')
        time.sleep(1.5)
        for number in range(30):
            before = pose(s, box)
            s.mark(f'low-{number}')
            s.cmd(f'{run}damage @e[type=shulker] 1 override')
            time.sleep(0.9)
            print('hurt at', before and before[1:4], 'then', (after := pose(s, box)) and after[1:4], flush=True)
            if number % 4 == 3:
                s.cmd(f'{run}effect @e[type=shulker] instant_health 1 0 true')
                time.sleep(0.3)
        s.cmd('kill @e[type=shulker]')
        time.sleep(2)
        s.mark('drops')
        for number in range(40):
            s.cmd(f'{run}loot spawn {x} {y + 1} {z + 4} loot "entities/shulker"')
        time.sleep(2)
        s.cmd('kill @e[type=item]')
        s.mark('colours')
        for number, colour in enumerate(('white', 'red', 'black', 'purple', 'lime', 'blue')):
            s.mark(f'colour-{colour}')
            s.cmd(f'{run}summon shulker {x - 6 + 2 * number} {y + 1} {z + 6} 0 0 minecraft:turn_{colour}')
            time.sleep(0.6)
        time.sleep(2)
        s.mark('end')


def pillars(args: argparse.Namespace) -> None:
    """The obsidian pillars of the End island for other seeds, saved."""
    for seed in args.seeds.split(','):
        with Session(f'pillars{seed}', args.out and args.out / seed, snapshot=True, level_seed=seed) as s:
            s.load_chunks('the_end', -4, -4, 4, 4)
            s.await_loaded('the_end', [(x * 16, z * 16) for x in range(-4, 5) for z in range(-4, 5)])
            s.cmd('execute in the_end run fill -64 255 -64 79 255 79 glass',
                  'execute in the_end run tickingarea remove_all')
            time.sleep(8)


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
        if args.mark and label not in args.mark.split(',') or name in hide or args.only and name not in args.only.split(','):
            continue
        if run and run[2:4] == (way, name) and not args.unfold:
            run = (*run[:5], run[5] + 1, ms)
            continue
        flush()
        run = (tick, ms, way, name, fields, 1, ms)
    flush()


def chunk_region(text: str) -> tuple[str, int, int, int, int]:
    dimension, corners = text.split(':')
    return dimension, *map(int, corners.split(','))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name, run in {'travel': travel, 'answers': answers, 'terrain': terrain, 'regions': regions, 'frames': frames,
                      'travellers': travellers, 'pillars': pillars,
                      'links': links, 'kept': kept, 'builds': builds, 'forced': forced, 'places': places,
                      'waits': waits, 'bubbles': bubbles, 'stasis': stasis, 'pearl-chunk': pearl_chunk, 'pearl': pearl,
                      'rules': rules, 'water': water,
                      'elsewhere': elsewhere, 'spawning': spawning, 'end': end, 'dragon': dragon, 'perch': perch, 'bottles': bottles, 'crystals': crystals, 'crystal-loss': crystal_loss, 'dragon-far': dragon_far, 'egg': egg, 'breeze': breeze,
                      'fight-record': fight_record, 'respawn': respawn, 'gateway': gateway, 'shulker': shulker,
                      'compass': compass, 'lights': lights, 'buckets': buckets, 'piglins': piglins, 'filters': filters, 'caps': caps, 'fortress': fortress, 'locate': locate, 'beds': beds, 'deaths': deaths, 'idle': idle}.items():
        command = commands.add_parser(name, help=run.__doc__)
        command.add_argument('--out', type=Path)
        if run is builds:
            command.add_argument('--part', type=lambda text: tuple(map(int, text.split(':'))), default=(0, len(BUILDS)),
                                 help='FIRST:COUNT of the spots')
        if run in (gateway, respawn):
            command.add_argument('--world', type=Path, required=True, help='the saved world of a run of `end`')
        if run is gateway:
            command.add_argument('--partner', action='append', default=[], help='x y z of the first gateway\'s partner')
            command.add_argument('--what', choices=['all', 'pearls'], default='all')
        if run is fight_record:
            command.add_argument('--wait', type=float, default=8, help='seconds from the last crystal to the stop')
        if run in (end, dragon):
            command.add_argument('--old', action='store_true', help='a client that skips refused sub-chunks')
        if run is fortress:
            command.add_argument('--at', type=lambda text: tuple(map(int, text.split(','))), default=(64, 816), help='X,Z of the fortress')
        if run is caps:
            command.add_argument('--husks', type=int, default=224, help='at most 224')
        if run is locate:
            command.add_argument('--what', choices=['all', 'others'], default='all')
            command.add_argument('--reach', type=int, default=1000)
            command.add_argument('--step', type=int, default=250)
        if run is regions:
            command.add_argument('--seed', default=SEED)
            command.add_argument('--world', type=Path, help='a saved world to go on from')
            command.add_argument('--region', type=chunk_region, action='append', required=True, help='DIMENSION:X0,Z0,X1,Z1 in chunks')
        if run is egg:
            command.add_argument('--what', choices=['ground', 'high'], default='ground')
        if run in (perch, bottles):
            command.add_argument('--minutes', type=float, default=7)
        if run is spawning:
            command.add_argument('--minutes', type=float, default=10)
        if run is pearl:
            command.add_argument('--what', choices=['all', 'nether'], default='all')
        if run is waits:
            command.add_argument('--what', choices=['basic', 'more'], default='basic')
        if run is places:
            command.add_argument('--what', choices=['spots', 'heights', 'both'], default='both')
        if run is links:
            command.add_argument('--way', choices=['in', 'out', 'both'], default='both')
        if run is pillars:
            command.add_argument('--seeds', default='1,-7,8589934597')
        command.set_defaults(run=run)
    command = commands.add_parser('kept-table', help=kept_table.__doc__)
    command.add_argument('capture', type=Path)
    command.set_defaults(run=kept_table)
    command = commands.add_parser('fortress-table', help=fortress_table.__doc__)
    command.add_argument('capture', type=Path)
    command.set_defaults(run=fortress_table)
    command = commands.add_parser('exchange', help=exchange.__doc__)
    command.add_argument('capture', type=Path)
    command.add_argument('--mark', help='only these marks (comma separated)')
    command.add_argument('--hide', help='packets to leave out (comma separated)')
    command.add_argument('--only', help='only these packets (comma separated)')
    command.add_argument('--unfold', action='store_true')
    command.add_argument('--width', type=int, default=220)
    command.set_defaults(run=exchange)
    args = parser.parse_args()
    args.run(args)
    return 0


if __name__ == '__main__':
    sys.exit(main())
