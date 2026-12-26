"""Whether two BDS versions mean the same by each actor flag: the flags of the same actors, bit by bit.

    python tools/bds-sweep/actor_flags.py summons OLD.jsonl NEW.jsonl
    python tools/bds-sweep/actor_flags.py states OLD.jsonl NEW.jsonl

The files are `bds-extractor --decode CAPTURE/packets.jsonl --only AddActorPacket,SetActorDataPacket`, each
decoded by an extractor of its own protocol. `summons` compares what `capture.py` recorded of every summonable
actor: which flags its `AddActor` has set. `states` compares every flag the actors of `scripts/actor-states.txt`
ever had, by the name each was summoned with. Flags are printed by number (bit of actor data 0, 64 + bit of 92, 128 + bit of 139).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path


# The actor data that hold flags, and the flag their first bit is.
FIRST = {0: 0, 92: 64, 139: 128}


def flags(packet: dict) -> set[int] | None:
    """The set flags in a packet's actor data, or None when it has none of the flag fields."""
    found: set[int] = set()
    seen = False
    for item in packet['actor_data']['data']:
        if item['id'] in FIRST:
            seen = True
            value = item['payload']['DataItemInt64Payload']['value'] % (1 << 64)
            found |= {bit + FIRST[item['id']] for bit in range(64) if value >> bit & 1}
    return found if seen else None


def runtime_id(packet: dict) -> int:
    return packet['target_runtime_id']['actor_runtime_id']


def name_tag(packet: dict) -> str:
    return next((item['payload']['DataItemStringPayload']['value'] for item in packet['actor_data']['data']
                 if item['id'] == 4), '')


def read(path: Path, states: bool) -> dict[str, list[set[int]]]:
    """Per actor kind (or summoned name) the distinct flag sets, in the order they came."""
    result: dict[str, list[set[int]]] = {}
    names: dict[int, str] = {}
    for line in path.read_text(encoding='utf-8').splitlines():
        record = json.loads(line)
        packet = record['packet']
        if record['name'] == 'AddActorPacket':
            label = name_tag(packet) if states else packet['actor_type']
            if not label:
                continue
            names[runtime_id(packet)] = label
        elif record['name'] != 'SetActorDataPacket' or not states:
            continue
        label = names.get(runtime_id(packet))
        now = flags(packet)
        if label and now is not None and now not in result.setdefault(label, []):
            result[label].append(now)
    return result


def main() -> int:
    mode, old, new = sys.argv[1], *(read(Path(arg), sys.argv[1] == 'states') for arg in sys.argv[2:4])
    print(f'{len(old)} and {len(new)} actors, only in one: {sorted(old.keys() ^ new.keys())}')
    differ, bits = 0, set()
    for label in sorted(old.keys() & new.keys()):
        if mode == 'states':
            before, after = (set().union(*sets) for sets in (old[label], new[label]))
        else:
            before, after = old[label][0], new[label][0]
        bits |= before & after
        differ += before != after
        if mode == 'states' or before != after:
            print(f'{label}: both {sorted(before & after)}, only old {sorted(before - after)}, '
                  f'only new {sorted(after - before)}')
    print(f'{differ} of {len(old.keys() & new.keys())} differ; flags seen alike on both: {sorted(bits)}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
