"""Blocks, biomes and portal records of a world BDS saved, read from a copy.

    python tools/bds-sweep/saved_world.py WORLD portals
    python tools/bds-sweep/saved_world.py WORLD box DIM X0 Y0 Z0 X1 Y1 Z1

`box` prints one letter per block, a slice per y (z down, x across), with a
legend. Built on the readers of `leveldb_read.py`, `le_nbt.py` and
`subchunk_fixture.py`; opens nothing for writing.
"""

from __future__ import annotations

import functools
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402
import subchunk_fixture  # noqa: E402

AIR = ('minecraft:air', ())
FLOOR = {0: -64, 1: 0, 2: 0}
HEIGHT = {0: 384, 1: 128, 2: 256}
BLOCK_ACTORS, BIOMES = 0x31, 0x2B


class SavedWorld:
    def __init__(self, world: str | Path):
        self.db = leveldb_read.read_db(Path(world) / 'db')

    def record(self, dimension: int, cx: int, cz: int, tag: int, index: int | None = None) -> bytes | None:
        key = struct.pack('<ii', cx, cz) + (struct.pack('<i', dimension) if dimension else b'') + bytes([tag])
        return self.db.get(key + (bytes([index & 0xFF]) if index is not None else b''))

    def chunks(self, dimension: int) -> list[tuple[int, int]]:
        """Columns with at least one saved sub-chunk."""
        keys = (subchunk_fixture.parse_key(key) for key in self.db)
        return sorted({(key[1], key[2]) for key in keys if key and key[0] == dimension})

    @functools.lru_cache(maxsize=65536)
    def layers(self, dimension: int, cx: int, cz: int, cy: int) -> tuple[tuple[list, list], ...]:
        """(palette, indices in x, z, y order) per layer; empty where nothing is saved."""
        value = self.record(dimension, cx, cz, 0x2F, cy)
        return tuple((s['palette'], s['indices']) for s in subchunk_fixture.subchunk(value)) if value else ()

    def block(self, dimension: int, x: int, y: int, z: int, layer: int = 0) -> tuple:
        """(name, states); air where nothing is saved."""
        layers = self.layers(dimension, x >> 4, z >> 4, y >> 4)
        if layer >= len(layers):
            return AIR
        palette, indices = layers[layer]
        return palette[indices[(x & 15) << 8 | (z & 15) << 4 | (y & 15)]]

    def name(self, dimension: int, x: int, y: int, z: int) -> str:
        return self.block(dimension, x, y, z)[0].removeprefix('minecraft:')

    def block_actors(self, dimension: int, cx: int, cz: int) -> list[dict]:
        return [le_nbt.plain(tag) for _, tag in le_nbt.read_all(self.record(dimension, cx, cz, BLOCK_ACTORS) or b'')]

    def biomes(self, dimension: int, cx: int, cz: int) -> list[list[int]] | None:
        """Biome ids per saved sub-chunk from the bottom, 4096 each in x, z, y order."""
        value = self.record(dimension, cx, cz, BIOMES)
        if value is None:
            return None
        off, out = 512, []
        while off < len(value):
            header = value[off]
            off += 1
            if header == 0xFF:
                # The same biomes as the sub-chunk below.
                out.append(out[-1])
                continue
            bits = header >> 1
            if bits == 0:
                out.append([struct.unpack_from('<i', value, off)[0]] * 4096)
                off += 4
                continue
            count = subchunk_fixture.WORDS[bits]
            words = struct.unpack_from(f'<{count}I', value, off)
            off += 4 * count
            size = struct.unpack_from('<i', value, off)[0]
            palette = struct.unpack_from(f'<{size}i', value, off + 4)
            off += 4 + 4 * size
            per, mask = 32 // bits, (1 << bits) - 1
            out.append([palette[words[i // per] >> (i % per * bits) & mask] for i in range(4096)])
        return out

    def portals(self) -> list[dict]:
        """The nether portals BDS remembers, as it stores them."""
        value = self.db.get(b'portals')
        if value is None:
            return []
        records = le_nbt.plain(le_nbt.read(value)[1])
        return records['data']['PortalRecords'] if 'data' in records else records['PortalRecords']

    def text(self, dimension: int, low: tuple[int, int, int], high: tuple[int, int, int], legend: dict[str, str]) -> str:
        """A box as text, extending `legend` (block name to letter)."""
        spare = iter('abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789')
        lines = []
        for y in range(low[1], high[1] + 1):
            lines.append(f'y {y}')
            for z in range(low[2], high[2] + 1):
                row = ''
                for x in range(low[0], high[0] + 1):
                    name = self.name(dimension, x, y, z)
                    if name not in legend:
                        legend[name] = next(c for c in spare if c not in legend.values())
                    row += legend[name]
                lines.append(row)
        return '\n'.join(lines)


def main() -> int:
    world, what, *rest = sys.argv[1:]
    saved = SavedWorld(world)
    if what == 'portals':
        for record in saved.portals():
            print(record)
    elif what == 'box':
        dimension, *corners = map(int, rest)
        legend = {'air': '.', 'portal': 'P', 'obsidian': 'O'}
        print(saved.text(dimension, tuple(corners[:3]), tuple(corners[3:]), legend))
        print(legend)
    return 0


if __name__ == '__main__':
    sys.exit(main())
