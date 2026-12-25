"""The fixtures of the ender dragon's fight, from the captures of `dimensions.py`.

    python tools/bds-sweep/dragon_fixture.py CAPTURES

CAPTURES is a folder with captures of the runs `end` (two), `pillars`,
`fight-record` (five stages), `crystals` and `respawn`. Writes

- `entity/dragon/testdata/bds-1.26.51-end-records.json`: the `TheEnd` record at five
  stages of one world, and the order of the gateways of four seeds;
- `entity/dragon/testdata/bds-1.26.51-end-blocks.json`: the exit portal as it is
  closed, the frame of the first gateway and the top of a caged tower;
- `entity/dragon/testdata/bds-1.26.51-end-respawn.json`: four crystals bringing the
  dragon back, tick by tick;
- `entity/mob/testdata/bds-1.26.51-dragon-death.json`: a dragon's deaths, by `/kill`
  and by a blow.
"""

from __future__ import annotations

import collections
import json
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import subchunk_fixture  # noqa: E402

SRC = Path(__file__).resolve().parents[2] / 'crates/unastar/src/entity'
ACTOR_EVENT, REMOVE, MOVE_DELTA, SOUND, BLOCKS = 27, 14, 111, 123, 172
ADD, LEVEL_EVENT, ACTOR_DATA, BOSS = 13, 25, 39, 74
BLOCK_TARGET, EXPLOSION = 47, 2025


def uvar(data: bytes, at: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return value, at


def zigzag(data: bytes, at: int) -> tuple[int, int]:
    value, at = uvar(data, at)
    return (value >> 1) ^ -(value & 1), at


def text(value: str) -> bytes:
    return struct.pack('<H', len(value)) + value.encode()


def network_hash(name: str, states: dict[str, int | str]) -> int:
    """The id a block state has on the wire: FNV-1a over its NBT."""
    body = b'\x0a\0\0\x08' + text('name') + text(name) + b'\x0a' + text('states')
    for key, value in sorted(states.items()):
        body += b'\x08' + text(key) + text(value) if isinstance(value, str) else b'\x01' + text(key) + struct.pack('<b', value)
    code = 0x811C9DC5
    for byte in body + b'\0\0':
        code = (code ^ byte) * 0x01000193 & 0xFFFFFFFF
    return code


KNOWN = {network_hash(f'minecraft:{name}', states): f'minecraft:{name}' + ''.join(f'|{k}={v}' for k, v in states.items())
         for name, states in [('air', {}), ('bedrock', {'infiniburn_bit': 1}), ('end_portal', {}), ('end_gateway', {}),
                              ('dragon_egg', {}), ('end_stone', {}), ('obsidian', {}),
                              *(('torch', {'torch_facing_direction': side}) for side in ('west', 'east', 'north', 'south'))]}


class Capture:
    def __init__(self, folder: Path):
        self.db = leveldb_read.read_db(folder / 'world/db')
        packets = folder / 'BDSSweep/packets.jsonl'
        self.rows = [row for row in map(json.loads, packets.open(encoding='utf-8')) if row['dir'] == 's2c'] if packets.exists() else []

    def seed(self, folder: Path) -> int:
        return le_nbt.plain(le_nbt.read((folder / 'world/level.dat').read_bytes()[8:])[1])['RandomSeed']

    def actors(self) -> list[dict]:
        return [le_nbt.plain(le_nbt.read(value)[1]) for key, value in self.db.items() if key.startswith(b'actorprefix')]

    def batches(self) -> list[tuple[int, dict[tuple[int, int, int], str]]]:
        """The blocks changed together, by time: the last state of each."""
        out: dict[int, dict] = collections.defaultdict(dict)
        for row in self.rows:
            if row['id'] != BLOCKS:
                continue
            data = bytes.fromhex(row['hex'])
            _, at = uvar(data, 0)
            for _ in range(3):
                _, at = zigzag(data, at)
            for _layer in range(2):
                count, at = uvar(data, at)
                for _ in range(count):
                    x, at = zigzag(data, at)
                    y, at = zigzag(data, at)
                    z, at = zigzag(data, at)
                    state, at = uvar(data, at)
                    for _ in range(3):
                        _, at = uvar(data, at)
                    out[row['t_ms']][x, y, z] = KNOWN.get(state, str(state))
        return sorted(out.items())

    def block(self, x: int, y: int, z: int) -> str:
        """A block of the End as the world was saved with it."""
        value = self.db[struct.pack('<iii', x >> 4, z >> 4, 2) + b'\x2f' + bytes([y >> 4])]
        layer = subchunk_fixture.subchunk(value)[0]
        name, states = layer['palette'][layer['indices'][(x & 15) << 8 | (z & 15) << 4 | (y & 15)]]
        return name + ''.join(f'|{key}={value}' for key, _, value in states)


def death(capture: Capture) -> dict:
    """One dragon's death: ticks after its event, places in blocks."""
    feet: list[float | None] = [None] * 3
    dead, out = None, {'moves_after': 0}
    for row in capture.rows:
        data = bytes.fromhex(row['hex'])
        if row['id'] == MOVE_DELTA and data[1] == 3:
            at = 2
            for axis in range(3):
                at += 1
                if data[at - 1]:
                    feet[axis] = struct.unpack_from('<f', data, at)[0]
                    at += 4
            out['moves_after'] += dead is not None and 'gone_tick' not in out
        elif row['id'] == ACTOR_EVENT and data[1] == 3:
            dead = row['t_ms']
            out |= {'event': data[2], 'feet': [round(value, 3) for value in feet]}
        elif row['id'] == SOUND and data[2:7] == b'death':
            out |= {'sound_at': [round(value, 3) for value in struct.unpack_from('<3f', data, 7)],
                    'sound_tick': round((row['t_ms'] - dead) / 50)}
        elif row['id'] == REMOVE and dead and 'gone_tick' not in out and data[1:] == bytes.fromhex('f9ffffff1f'):
            out['gone_tick'] = round((row['t_ms'] - dead) / 50)
    orbs = collections.defaultdict(list)
    for actor in capture.actors():
        if actor.get('identifier') == 'minecraft:xp_orb':
            orbs[actor['Age']].append(actor['experience value'])
    out['orbs'] = [[min(orbs) - age, sorted(orbs[age], reverse=True)] for age in sorted(orbs, reverse=True)]
    return {key: out[key] for key in ('event', 'feet', 'sound_at', 'sound_tick', 'gone_tick', 'moves_after', 'orbs')}


def named(data: bytes) -> tuple[int, str, list[float]]:
    """An `AddActor`: runtime id, kind and place."""
    _, at = zigzag(data, 1)
    runtime, at = uvar(data, at)
    size, at = uvar(data, at)
    return runtime, data[at:at + size].decode(), [round(value, 2) for value in struct.unpack_from('<3f', data, at + size)]


def blow(capture: Capture) -> dict:
    """The death of a dragon a player struck down: ticks after its first event."""
    feet: list[float] = [0.0] * 3
    dragon = start = None
    out: dict = {'events': [], 'bars': [], 'orbs': []}
    orbs: dict[int, int] = collections.Counter()
    for row in capture.rows:
        data = bytes.fromhex(row['hex'])
        if row['id'] == ADD and b'minecraft:' in data:
            runtime, kind, _ = named(data)
            if kind == 'minecraft:ender_dragon':
                dragon = runtime
            elif kind == 'minecraft:xp_orb' and start:
                orbs[round((row['t_ms'] - start) / 50)] += 1
        elif row['id'] == MOVE_DELTA and data[1] == dragon and 'gone_tick' not in out:
            at = 2
            for axis in range(3):
                at += 1
                if data[at - 1]:
                    feet[axis] = struct.unpack_from('<f', data, at)[0]
                    at += 4
        elif row['id'] == ACTOR_EVENT and data[1] == dragon and data[2] in (3, 37):
            start = start or row['t_ms']
            out['events'].append([round((row['t_ms'] - start) / 50), data[2]])
        elif row['id'] == BOSS and start:
            share = round(struct.unpack_from('<f', data, data.index(b'.name') + 6)[0], 4)
            if share not in out['bars']:
                out['bars'].append(share)
        elif row['id'] == SOUND and data[2:7] == b'death':
            out['sound'] = [round((row['t_ms'] - start) / 50), [round(value, 2) for value in struct.unpack_from('<3f', data, 7)]]
        elif row['id'] == BLOCKS and start and 'gone_tick' not in out:
            # The exit portal opens in the tick in which the dragon goes.
            out['gone_tick'] = round((row['t_ms'] - start) / 50)
            out['feet'] = [round(value, 2) for value in feet]
    out['orbs'] = [[tick, orbs[tick]] for tick in sorted(orbs) if tick <= out['gone_tick'] + 1]
    return out


def respawn(capture: Capture) -> dict:
    """What a respawn shows, in ticks after the one the fourth crystal came in."""
    crystals: dict[int, str] = {}
    start = None
    out: dict = {'beams': [], 'growls': [], 'explosions': []}
    for row in capture.rows:
        data = bytes.fromhex(row['hex'])
        tick = lambda: round((row['t_ms'] - start) / 50)
        if row['id'] == ADD and b'minecraft:' in data:
            runtime, kind, _ = named(data)
            crystals[runtime] = kind
        elif row['id'] == ACTOR_DATA:
            runtime, at = uvar(data, 1)
            count, at = uvar(data, at)
            key, at = uvar(data, at)
            if crystals.get(runtime) == 'minecraft:ender_crystal' and (count, key) == (1, BLOCK_TARGET):
                start = start or row['t_ms']
                at += 2  # The type of the value, twice.
                place = []
                for _ in range(3):
                    value, at = zigzag(data, at)
                    place.append(value)
                if [tick(), place] not in out['beams']:
                    out['beams'].append([tick(), place])
        elif row['id'] == SOUND and start and data[2:5] == b'mad':
            out['growls'].append(tick())
        elif row['id'] == LEVEL_EVENT and start:
            event, at = zigzag(data, 1)
            if event == EXPLOSION:
                power, _ = zigzag(data, at + 12)
                out['explosions'].append([tick(), [round(value, 1) for value in struct.unpack_from('<3f', data, at)], power])
    return out


def cells(blocks: dict[tuple[int, int, int], str]) -> list:
    return [[*pos, blocks[pos]] for pos in sorted(blocks, key=lambda pos: (pos[1], pos[0], pos[2]))]


def write(path: str, source: str, body: dict) -> None:
    rows = ',\n'.join(f'{json.dumps(key)}:{json.dumps(value, separators=(",", ":"))}' for key, value in {'source': source, **body}.items())
    (SRC / path).write_text(f'{{{rows}}}\n', encoding='utf-8', newline='\n')


def main() -> int:
    folder = Path(sys.argv[1])
    of = lambda run: [path for path in sorted(folder.glob(f'dimensions-{run}-2*')) if (path / 'world').is_dir()]
    pillars = sorted(folder.glob('dimensions-pillars*'))
    ends = [Capture(path) for path in of('end')]
    record = lambda path: Capture(path).db[b'TheEnd'].hex()
    gateways = {}
    for path in pillars:
        capture = Capture(path)
        gateways[str(capture.seed(path))] = le_nbt.plain(le_nbt.read(capture.db[b'TheEnd'])[1])['data']['DragonFight']['Gateways']
    stages = {stage: of(f'record-{stage}')[-1] for stage in ('before', 'during', 'dying', 'after', 'respawn')}
    before = Capture(stages['before'])
    gateways[str(before.seed(stages['before']))] = le_nbt.plain(le_nbt.read(before.db[b'TheEnd'])[1])['data']['DragonFight']['Gateways']
    write('dragon/testdata/bds-1.26.51-end-records.json',
          'BDS 1.26.51, tools/bds-sweep/dimensions.py fight-record and pillars, by dragon_fixture.py: the record TheEnd in hex at five '
          'stages of one world, each after a stop (before: the End was loaded and nobody there; during: the dragon lives; dying: 3 s after '
          '/kill; after: started again; respawn: 8 s after the fourth crystal), and the unopened gateways of new worlds by seed.',
          {**{stage: record(path) for stage, path in stages.items()}, 'gateways': gateways})
    write('dragon/testdata/bds-1.26.51-end-respawn.json',
          'BDS 1.26.51, tools/bds-sweep/dimensions.py respawn, by dragon_fixture.py: four crystals on the exit portal of seed 12345, in '
          'ticks after the one the last was placed in. beams: tick and block the four point '
          'at; growls: the sound mad at (0, 128, 0); explosions: LevelEvent 2025 with its data, sent up to a tick before the rest of its tick.',
          respawn(Capture(of('respawn')[-1])))
    batches = ends[-1].batches()
    closed = next(blocks for _, blocks in batches if (0, 69, 0) in blocks)
    gateway = next(blocks for _, blocks in batches if 'minecraft:end_gateway' in blocks.values())
    caged = next(path for path in pillars if path.name.startswith('dimensions-pillars1-'))
    capture = Capture(caged)
    top = {(x, y, z): capture.block(12 + x, 78 + y, -39 + z) for x in range(-3, 4) for y in range(6) for z in range(-3, 4)}
    write('dragon/testdata/bds-1.26.51-end-blocks.json',
          'BDS 1.26.51, tools/bds-sweep/dimensions.py end and pillars, by dragon_fixture.py: x, y, z and block. closed: what the first '
          'arrival changed around the exit portal of seed 12345, whose ground is at y 65 in the middle; gateway: what opened at the first '
          'dragon\'s death; tower: the top of the tower of rank 1 of seed 1, from its highest obsidian.',
          {'closed': cells(closed), 'gateway': cells(gateway), 'tower': cells(top)})
    runs = ',\n'.join(json.dumps(death(capture), separators=(',', ':')) for capture in ends)
    struck = json.dumps(blow(Capture(of('crystals')[-1])), separators=(',', ':'))
    source = ('BDS 1.26.51, tools/bds-sweep/dimensions.py end: the first dragon of a world, killed by /kill, twice. Ticks after its '
              'ActorEvent (50 ms each); feet and sound_at in blocks; moves_after: MoveActorDelta of it until it was removed. orbs: the '
              'experience orbs the world was saved with 64 s later by their Age, as ticks before the youngest, and their values; some had merged. '
              'blow: the run crystals, a dragon struck down 40 blocks out by a player: its events (3 Death, 37 DragonStartDeathAnim), the bar, '
              'the sound, where it lay, orbs: how many came, by tick.')
    (SRC / 'mob/testdata/bds-1.26.51-dragon-death.json').write_text(
        f'{{"source":{json.dumps(source)},\n"runs":[\n{runs}],\n"blow":{struck}}}\n', encoding='utf-8', newline='\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
