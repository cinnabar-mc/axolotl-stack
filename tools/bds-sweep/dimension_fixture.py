"""Cuts the exchange of a dimension change out of a `dimensions.py travel`
capture:

    python tools/bds-sweep/dimension_fixture.py CAPTURE \\
        crates/unastar/src/dimension/travel/testdata/bds-travel.jsonl \\
        [--trips ow-nether-1,nether-end-1,end-ow-1] [--ms 8000] [--no-terrain]

or one of `dimensions.py answers`, whose marks are the parts of Q3, into
`bds-travel-answers.jsonl`.

One record a line: `trip`, `who` (`player` travels, `start` stands 5 blocks
from it in the Overworld, `target` waits in the Nether), `ms` since the chat
line before the `/tp`, `input` (the client tick of that client's latest input),
`dir` (`s2c`, `c2s`), `name` and `hex` (packet header and payload). Left out:
inputs, latency probes, corrections, structure names, the chat marks, and
relayed moves after the first two of a trip. A `LevelChunk` after the
first two of a trip, and every `SubChunk` and `SubChunkRequest` after the
first two, has `chunk` and `bytes` instead of `hex`: order and place still
count, the terrain does not.
"""

from __future__ import annotations

import argparse
import collections
import json
import re
import sys
from pathlib import Path

DROP = {'PlayerAuthInput', 'NetworkStackLatency', 'CorrectPlayerMovePrediction', 'CurrentStructureFeature'}
FIRST = {'LevelChunk': 2, 'SubChunk': 2, 'SubChunkRequest': 2, 'MovePlayer': 2}
WHO = {'BDSSweep': 'player', 'BDSObserver': 'start', 'BDSWatcher': 'target'}


def varuint(data: bytes, off: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[off]
        off += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, off


def signed(value: int) -> int:
    return (value >> 1) ^ -(value & 1)


def chunk_of(name: str, data: bytes) -> list[int]:
    """The chunk (`LevelChunk`) or centre sub-chunk a packet is about."""
    _, off = varuint(data, 0)
    if name == 'SubChunk':
        off += 1  # blob cache flag
    if name != 'LevelChunk':
        _, off = varuint(data, off)  # dimension
        if name == 'SubChunkRequest':
            count, off = int.from_bytes(data[off:off + 4], 'little'), off + 4
            return [count]
    values = []
    for _ in range(2 if name == 'LevelChunk' else 3):
        value, off = varuint(data, off)
        values.append(signed(value))
    return values


def input_tick(data: bytes) -> int:
    """The client tick of a `PlayerAuthInput` (see breaking_fixture.py)."""
    _, off = varuint(data, 0)
    off += 4 * 8
    count, off = varuint(data, off)
    off += count
    for _ in range(3):
        _, off = varuint(data, off)
    return varuint(data, off + 8)[0]


def cut(capture: Path, who: str, trips: list[str], length: int, terrain: bool) -> list[dict]:
    out, trip, start, tick = [], None, 0, 0
    seen: collections.Counter[str] = collections.Counter()
    for line in capture.open(encoding='utf-8'):
        record = json.loads(line)
        name = record['name'].removesuffix('Packet')
        data = bytes.fromhex(record['hex'])
        if name == 'PlayerAuthInput':
            tick = input_tick(data)
        if name == 'Text' and (match := re.search(rb'bds-sweep:mark ([\w-]+)', data)):
            trip, start = match[1].decode(), record['t_ms']
            seen.clear()
            continue
        ms = record['t_ms'] - start
        if trip not in trips or ms > length or name in DROP:
            continue
        seen[name] += 1
        row = {'trip': trip, 'who': who, 'ms': ms, 'input': tick, 'dir': record['dir'], 'name': name}
        if seen[name] > FIRST.get(name, 1 << 30) or not terrain and name in ('LevelChunk', 'SubChunk', 'SubChunkRequest'):
            if name == 'MovePlayer':
                continue
            row |= {'chunk': chunk_of(name, data), 'bytes': len(data)}
        else:
            row['hex'] = record['hex']
        out.append(row)
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('capture', type=Path)
    parser.add_argument('out', type=Path)
    parser.add_argument('--trips', default='ow-nether-1,nether-end-1,end-ow-1')
    parser.add_argument('--ms', type=int, default=8000)
    parser.add_argument('--no-terrain', action='store_true', help='no chunk packet with its bytes')
    args = parser.parse_args()
    rows = []
    for name, who in WHO.items():
        capture = args.capture / name / 'packets.jsonl'
        if capture.exists():
            rows += cut(capture, who, args.trips.split(','), args.ms, not args.no_terrain)
    order = {trip: i for i, trip in enumerate(args.trips.split(','))}
    rows.sort(key=lambda row: (order[row['trip']], list(WHO.values()).index(row['who'])))
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(''.join(json.dumps(row, separators=(',', ':')) + '\n' for row in rows), encoding='utf-8', newline='\n')
    print(args.out, len(rows), 'records', args.out.stat().st_size, 'bytes')
    return 0


if __name__ == '__main__':
    sys.exit(main())
