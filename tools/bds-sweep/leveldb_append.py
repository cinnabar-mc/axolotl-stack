"""Puts and deletes keys of a saved BDS world, without a LevelDB library.

LevelDB replays every log file that is newer than its manifest when it opens a database, so a change needs one more log with one
write batch in it. Only for copies and for worlds of the harness: the server must be stopped.
"""

from __future__ import annotations

import re
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import leveldb_read  # noqa: E402

LOG_BLOCK = 32768
FULL, FIRST, MIDDLE, LAST = 1, 2, 3, 4


def _table() -> list[int]:
    out = []
    for n in range(256):
        for _ in range(8):
            n = n >> 1 ^ (0x82F63B78 if n & 1 else 0)
        out.append(n)
    return out


CRC32C = _table()


def _checksum(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc = crc >> 8 ^ CRC32C[(crc ^ byte) & 0xFF]
    crc ^= 0xFFFFFFFF
    return ((crc >> 15 | crc << 17) + 0xA282EAD8) & 0xFFFFFFFF


def _varint(value: int) -> bytes:
    out = bytearray()
    while value > 0x7F:
        out.append(value & 0x7F | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


def log(batch: bytes) -> bytes:
    """One record in the log format, cut into the blocks it spans."""
    out, left, first = bytearray(), batch, True
    while first or left:
        room = LOG_BLOCK - len(out) % LOG_BLOCK
        if room < 7:
            out += bytes(room)
            room = LOG_BLOCK
        part, left = left[:room - 7], left[room - 7:]
        kind = bytes([{(True, True): FULL, (True, False): FIRST, (False, False): MIDDLE, (False, True): LAST}[first, not left]])
        out += struct.pack('<IH', _checksum(kind + part), len(part)) + kind + part
        first = False
    return bytes(out)


def write(db: str | Path, changes: dict[bytes, bytes | None]) -> Path:
    """Adds a log that puts each key, or deletes it where the value is `None`."""
    batch = bytearray(struct.pack('<QI', leveldb_read.last_sequence(db) + 1, len(changes)))
    for key, value in changes.items():
        batch += bytes([value is not None]) + _varint(len(key)) + key
        if value is not None:
            batch += _varint(len(value)) + value
    numbers = [int(match[0]) for path in Path(db).iterdir() if (match := re.search(r'\d+', path.name))]
    path = Path(db) / f'{max(numbers) + 1:06}.log'
    path.write_bytes(log(bytes(batch)))
    return path
