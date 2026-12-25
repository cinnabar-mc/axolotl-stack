"""What BDS 1.26.51 makes of a chunk an older game saved, and of one without its metadata.

    BDS_RUNTIME=<slot> BDS_PORT=<port> python tools/bds-sweep/old_chunks.py OUT

One scene stands in six pairs of chunks of a flat world BDS saved: fences over a chunk border, panes,
walls, a stair corner and a zombie head. A copy is changed on disk (a LevelDB log with the changes is laid
beside the closed database), BDS opens it with a ticking area over each pair, a block is set in all pairs but the
last, and what BDS saved then is printed beside what it was given:

    today     nothing changed
    ours      version 41, none of the records 0x3f, 0x40, 0x41
    served    version 41 beside the records: a chunk of BDS that this repository's server saved
    v40       names and states of 1.18.30, no arms, corners or wall connections, no
              metadata; the head is a `skull` whose actor says that it is a zombie's
    v22       the same as a chunk of 1.17: nothing below y 0, Data2D for Data3D
    v40-idle  v40, and nobody sets a block

OUT gets `old_chunks.json` with the scene's blocks before and after. With `--fixture` the records of the two
v40 chunks and what BDS made of them go to crates/unastar/src/server/game/testdata/bds-old-chunks.json.
"""

from __future__ import annotations

import json
import shutil
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
from subchunk_fixture import WORDS, Console, cell, palette_entry, start, subchunk  # noqa: E402

LEVEL = 'old-chunks'
PAIRS = {'today': 2, 'ours': 6, 'v40': 10, 'v22': 14, 'served': 22, 'v40-idle': 18}
Z = 4
VERSION_1_18_30 = 0x1120A01
METADATA = (0x3F, 0x40, 0x41)
TYPES = {'byte': 1, 'int': 3, 'string': 8}

SCENE = [
    ('fill {0} 3 {0} {31} 3 {15} stone', ()),
    *((f'setblock {{{x}}} 4 {{8}} oak_fence', ()) for x in range(12, 20)),
    *((f'setblock {{{x}}} 4 {{5}} glass_pane', ()) for x in (12, 13, 14)),
    *((f'setblock {{{x}}} 4 {{12}} cobblestone_wall', ()) for x in (3, 4, 5)),
    ('setblock {3} 4 {3} oak_stairs ["weirdo_direction"=0]', ()),
    ('setblock {4} 4 {3} oak_stairs ["weirdo_direction"=2]', ()),
    ('setblock {8} 4 {12} zombie_head ["facing_direction"=1]', ()),
]


def place(text: str, chunk: int) -> str:
    """`{n}` is n blocks into the pair: after a y it is z, before one x."""
    out, words = [], text.split(' ')
    axis = 0
    for word in words:
        if word.startswith('{'):
            out.append(str(int(word[1:-1]) + (chunk if axis % 2 == 0 else Z) * 16))
            axis += 1
        else:
            out.append(word)
    return ' '.join(out)


# --- the changes on disk ------------------------------------------------------

def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = crc >> 1 ^ (0x82F63B78 if crc & 1 else 0)
    return crc ^ 0xFFFFFFFF


def varint(n: int) -> bytes:
    out = bytearray()
    while n >= 128:
        out.append(n & 127 | 128)
        n >>= 7
    return bytes(out + bytes([n]))


def lay_log(db: Path, changes: dict[bytes, bytes | None]) -> None:
    """A write-ahead log with one batch, newer than everything in the closed database: opening replays it."""
    batch = bytearray(struct.pack('<QI', 1 << 40, len(changes)))
    for key, value in changes.items():
        batch += bytes([value is not None]) + varint(len(key)) + key
        if value is not None:
            batch += varint(len(value)) + value
    numbers = [int(file.stem) for file in db.iterdir() if file.stem.isdigit()]
    out, at = bytearray(), 0
    while at < len(batch):
        part = bytes(batch[at:at + 32768 - 7])
        first, last = at == 0, at + len(part) == len(batch)
        kind = 1 if first and last else 2 if first else 4 if last else 3
        crc = crc32c(bytes([kind]) + part)
        masked = ((crc >> 15 | crc << 17) + 0xA282EAD8) & 0xFFFFFFFF
        out += struct.pack('<IHB', masked, len(part), kind) + part
        at += len(part)
    (db / f'{max(numbers) + 1:06}.log').write_bytes(out)


def key(chunk: int, tag: int, index: int | None = None) -> bytes:
    return struct.pack('<ii', chunk, Z) + bytes([tag]) + (b'' if index is None else bytes([index & 0xFF]))


def of_1_18_30(name: str, states: dict) -> tuple[str, dict]:
    """A state of today as 1.18.30 saved it, without what it did not save."""
    states = {k: v for k, v in states.items() if not k.startswith('minecraft:connection_') and k != 'minecraft:corner'}
    if name == 'minecraft:oak_fence':
        return 'minecraft:fence', {'wood_type': ('string', 'oak')}
    if name == 'minecraft:cobblestone_wall':
        states |= {k: ('string', 'none') for k in states if k.startswith('wall_connection_type')}
        return name, states | {'wall_block_type': ('string', 'cobblestone'), 'wall_post_bit': ('byte', 0)}
    if name == 'minecraft:zombie_head':
        return 'minecraft:skull', states
    if name == 'minecraft:grass_block':
        return 'minecraft:grass', states
    if name == 'minecraft:dirt':
        return name, {'dirt_type': ('string', 'normal')}
    if name == 'minecraft:stone':
        return name, {'stone_type': ('string', 'stone')}
    return name, states


def old_section(value: bytes) -> bytes:
    """The section with its palettes in the names of 1.18.30; their indices stay."""
    out, at = bytearray(value[:3]), 3
    for layer in subchunk(value):
        words = 4 * WORDS[layer['bits']] if layer['bits'] else 0
        out += value[at:at + 1 + words]
        at += 1 + words
        if layer['bits']:
            out += struct.pack('<i', len(layer['palette']))
            at += 4
        for name, states in layer['palette']:
            name, states = of_1_18_30(name, {k: (t, v) for k, t, v in states})
            rows = [(key, (TYPES[kind], value)) for key, (kind, value) in sorted(states.items())]
            entry = [('name', (8, name)), ('states', (10, rows)), ('version', (3, VERSION_1_18_30))]
            out += le_nbt.write('', (10, entry))
            _, at = palette_entry(value, at)
    return bytes(out)


def changes(db: dict[bytes, bytes]) -> dict[bytes, bytes | None]:
    out: dict[bytes, bytes | None] = {}
    for variant, first in PAIRS.items():
        for chunk in (first, first + 1):
            if variant == 'today':
                continue
            for tag in METADATA if variant != 'served' else ():
                out[key(chunk, tag)] = None
            if variant in ('ours', 'served'):
                out[key(chunk, 0x2C)] = bytes([41])
                continue
            out[key(chunk, 0x2C)] = bytes([22 if variant == 'v22' else 40])
            for index in range(-4, 20):
                if (value := db.get(key(chunk, 0x2F, index))) is not None:
                    below = variant == 'v22' and index < 0
                    old = None if below else old_section(value)
                    out[key(chunk, 0x2F, index)] = bytes([8, old[1]]) + old[3:] if variant == 'v22' and old else old
            if actors := db.get(key(chunk, 0x31)):
                rows = [(name, (kind, [(k, (1, 2) if k == 'SkullType' else v) for k, v in actor]))
                        for name, (kind, actor) in le_nbt.read_all(actors)]
                out[key(chunk, 0x31)] = b''.join(le_nbt.write(name, tag) for name, tag in rows)
            if variant == 'v22':
                out[key(chunk, 0x2B)] = None
                out[key(chunk, 0x2D)] = struct.pack('<h', 5) * 256 + bytes([1]) * 256
    return out


# --- reading ------------------------------------------------------------------

def scene(db: dict[bytes, bytes], first: int) -> dict[str, str]:
    """The blocks of the scene and the ground under one of them, by place in the pair."""
    out = {}
    spots = [(x, 4, 8) for x in range(12, 20)] + [(x, 4, 5) for x in (12, 13, 14)]
    spots += [(x, 4, 12) for x in (3, 4, 5, 8)] + [(3, 4, 3), (4, 4, 3)]
    spots += [(1, y, 1) for y in (-64, -63, -62, -61, -1, 0, 2, 3)]
    for x, y, z in spots:
        value = db.get(key(first + (x >> 4), 0x2F, y >> 4))
        if value is None:
            out[f'{x},{y},{z}'] = 'no section'
            continue
        if value[0] == 8:
            value = bytes([9, value[1], 0]) + value[2:]
        layer = subchunk(value)[0]
        out[f'{x},{y},{z}'] = cell(layer['palette'][layer['indices'][(x & 15) << 8 | z << 4 | y & 15]])
    return out


def records(db: dict[bytes, bytes], chunk: int) -> dict[str, str]:
    out = {f'{tag:#x}': (db.get(key(chunk, tag)) or b'').hex()[:40] for tag in (0x2C, 0x76, 0x36, *METADATA, 0x77)}
    out['0x2d'] = str(len(db.get(key(chunk, 0x2D)) or b''))
    out['0x31'] = str([le_nbt.plain(tag) for _, tag in le_nbt.read_all(db.get(key(chunk, 0x31)) or b'')])
    out['sections'] = str([i for i in range(-4, 20) if key(chunk, 0x2F, i) in db])
    dictionary = db.get(b'LevelChunkMetaDataDictionary') or b''
    hashed = db.get(key(chunk, 0x3F))
    if hashed and (at := dictionary.find(hashed)) >= 0:
        out['metadata'] = str(le_nbt.plain(le_nbt.read(dictionary, at + 8)[1]))
    return out


def session(out: Path, name: str, commands, areas: bool) -> None:
    with start(LEVEL, out / f'{name}.log', level_type='FLAT') as bds:
        con = Console(bds, (32, 100, 64))
        if areas:
            for rule in ('randomtickspeed 0', 'domobspawning false'):
                con.ask(f'gamerule {rule}', r'Game rule|ERROR')
            for pair, first in PAIRS.items():
                at = f'{first * 16} 0 {Z * 16} {first * 16 + 31} 0 {Z * 16 + 15}'
                print(con.ask(f'tickingarea add {at} {pair} true', r'ticking areas in use|ERROR')[-1])
        con.wait_loaded({(0, first + i, Z) for first in PAIRS.values() for i in (0, 1)})
        for line in con.run(commands):
            if 'ERROR' in line:
                raise RuntimeError(line)


def main() -> int:
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    if world.exists():
        shutil.rmtree(world)
    session(out, 'build', [place(text, first) for first in PAIRS.values() for text, _ in SCENE], True)
    before = leveldb_read.read_db(world / 'db')
    lay_log(world / 'db', changes(before))
    given = leveldb_read.read_db(world / 'db')
    session(out, 'open', [f'setblock {first * 16 + i} 9 {Z * 16 + 1} gold_block'
                          for pair, first in PAIRS.items() if pair != 'v40-idle' for i in (1, 17)], False)
    after = leveldb_read.read_db(world / 'db')
    result = {pair: {'given': scene(given, first), 'saved': scene(after, first),
                     'records': {'given': records(given, first), 'saved': records(after, first)}}
              for pair, first in PAIRS.items()}
    result['built'] = scene(before, PAIRS['v40'])
    (out / 'old_chunks.json').write_text(json.dumps(result, indent=1) + '\n', encoding='utf-8')
    if '--fixture' in sys.argv:
        first = PAIRS['v40']
        chunks = [{f'{tag:#x}/{index}': value.hex() for tag, index in [(0x2F, 0), (0x31, None)]
                   if (value := given.get(key(chunk, tag, index))) is not None} for chunk in (first, first + 1)]
        path = Path(__file__).resolve().parents[2] / 'crates/unastar/src/server/game/testdata/bds-old-chunks.json'
        path.write_text(json.dumps({'source': 'BDS 1.26.51, tools/bds-sweep/old_chunks.py --fixture', 'at': [first, Z],
                                    'chunks': chunks, 'saved': result['v40']['saved']}, indent=1) + '\n', 'utf-8')
    for pair in PAIRS:
        given, saved = result[pair]['given'], result[pair]['saved']
        print('==', pair, 'blocks unlike those that were built:')
        for spot, now in saved.items():
            if now != result['built'][spot]:
                print(f'  {spot}: {given[spot]}  ->  {now}')
        for tag, now in result[pair]['records']['saved'].items():
            print(f'  {tag}: {result[pair]["records"]["given"].get(tag, "")[:200]}  ->  {now[:900]}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
