"""What BDS saved of the waits of blocks (records 0x33 and 0x3a of a chunk), as a small table.

    KEEP_STOPPED=1 python tools/bds-sweep/technical.py run event_queue_stop
    python tools/bds-sweep/saved_ticks.py <runtime>/captures/technical/event_queue_stop-<UTC>-db

Prints per chunk and record: the chunk's clock, the size, the entries in their stored order as
`[place in the chunk, block, ticks left]` (only the first 400), how many waits each block that waits most has,
and whether the order is that of a binary heap by time.
"""

from __future__ import annotations

import json
import struct
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402

SHOWN = 400


def table(database: Path) -> dict:
    chunks = {}
    for key, value in sorted(leveldb_read.read_db(database).items()):
        if len(key) != 9 or key[8] not in (0x33, 0x3A):
            continue
        cx, cz = struct.unpack('<ii', key[:8])
        record = le_nbt.plain(le_nbt.read(value)[1])
        now, ticks = record['currentTick'], record['tickList']
        times = [tick['time'] for tick in ticks]
        chunks[f'{cx} {cz} {key[8]:#x}'] = {
            'now': now, 'waits': len(ticks), 'bytes': len(value),
            'heap': all(times[(i - 1) // 2] <= time for i, time in enumerate(times) if i),
            'most of one block': Counter((t['x'], t['y'], t['z']) for t in ticks).most_common(1)[0][1],
            'by time': sorted([left, name.removeprefix('minecraft:'), n] for (name, left), n in
                              Counter((t['blockState']['name'], t['time'] - now) for t in ticks).items()),
            'first': [[[t['x'] - 16 * cx, t['y'], t['z'] - 16 * cz], t['blockState']['name'].removeprefix('minecraft:'), t['time'] - now]
                      for t in ticks[:SHOWN]],
        }
    return chunks


if __name__ == '__main__':
    rows = [f'  {json.dumps(key)}: {json.dumps(chunk, separators=(",", ":"))}' for key, chunk in table(Path(sys.argv[1])).items()]
    print('{\n' + ',\n'.join(rows) + '\n}')
