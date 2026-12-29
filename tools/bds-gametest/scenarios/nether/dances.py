"""What the observer's packets tell: `python dances.py dances DIR` counts celebrating and dancing piglins and how
long; `python dances.py sounds DIR` lists the sounds between the marks. DIR is the folder the harness made."""

import collections
import json
import re
import sys
from pathlib import Path

CELEBRATING, DANCING = (int(n) for n in (93, 95))


def varint(data, at):
    value = shift = 0
    while True:
        byte = data[at]
        value |= (byte & 0x7f) << shift
        at, shift = at + 1, shift + 7
        if byte < 0x80:
            return value, at


def flags_of(data):
    """`SetActorData`: the actor, and its two flag words when they are in it."""
    _, at = varint(data, 0)
    actor, at = varint(data, at)
    count, at = varint(data, at)
    words = {}
    for _ in range(count):
        key, at = varint(data, at)
        kind, at = varint(data, at)
        at += 1  # The kind once more.
        if kind in (2, 7):
            value, at = varint(data, at)
            if kind == 7 and key in (0, 92):
                words[key] = (value >> 1) ^ -(value & 1)
        elif kind in (0, 1, 3):
            at += {0: 1, 1: 2, 3: 4}[kind]
        elif kind == 4:
            size, at = varint(data, at)
            at += size
        elif kind == 8:
            at += 12
        elif kind == 6:
            for _ in range(3):
                _, at = varint(data, at)
        else:
            break
    return actor, words


def packets(folder):
    with (Path(folder) / 'packets.jsonl').open(encoding='utf-8') as lines:
        for line in lines:
            row = json.loads(line)
            if row['dir'] == 's2c':
                yield row


def dances(folder):
    on = collections.defaultdict(dict)
    spans = collections.defaultdict(list)
    begun = collections.Counter()
    for row in packets(folder):
        if row['name'] != 'SetActorDataPacket':
            continue
        actor, words = flags_of(bytes.fromhex(row['hex']))
        for name, flag in (('celebrating', CELEBRATING), ('dancing', DANCING)):
            word = words.get(flag // 64 * 92)
            if word is None:
                continue
            up = word >> flag % 64 & 1
            if up and name not in on[actor]:
                on[actor][name] = row['t_ms']
                begun[name, row['t_ms'] // 25] += 1
            elif not up and name in on[actor]:
                spans[name].append(row['t_ms'] - on[actor].pop(name))
    parties = [n for (name, _), n in sorted(begun.items()) if name == 'dancing']
    print('parties that dance (piglins that began in one tick):', len(parties), parties)
    for name, times in spans.items():
        print(name, len(times), 'times, ticks:', sorted(round(t / 50) for t in times))


def table(folders):
    """What the tests compare of the captures `hunts` (any number), `strider`, `pillager` and `sounds`."""
    hunts, parties = 0, []
    heard = {}
    for folder in map(Path, folders):
        if folder.name in ('dances', 'quick'):
            arena, = json.loads(folder.with_suffix('.json').read_text(encoding='utf-8'))['arenas'].values()
            hunts += sum(e[1] == 'entityDie' and e[2]['who'].startswith('hoglin') for e in arena['events'])
            begun, dancing = collections.Counter(), {}
            for row in packets(folder):
                if row['name'] == 'SetActorDataPacket':
                    actor, words = flags_of(bytes.fromhex(row['hex']))
                    if 92 in words:
                        up = words[92] >> DANCING % 64 & 1
                        begun[row['t_ms'] // 25] += up and not dancing.get(actor, 0)
                        dancing[actor] = up
            parties += [n for n in begun.values() if n]
        for row in packets(folder):
            if 'Sound' in row['name'] and folder.name not in ('dances', 'quick'):
                words = [w.decode() for w in re.findall(rb'[a-z_:.]{4,}', bytes.fromhex(row['hex']))]
                if len(words) > 1 and words[1].startswith('minecraft:'):
                    heard.setdefault(words[1][10:], set()).add(words[0])
            elif row['name'] == 'AddActorPacket' and b'minecraft:strider' in bytes.fromhex(row['hex']):
                heard.setdefault('strider', set())
    known = {'spawn', 'mob.warning', 'shoot', 'warn', 'angry', 'tempt', 'panic', 'hurt'}
    return {'hunts': {'won': hunts, 'danced_after': len(parties), 'dancers': sorted(parties)},
            'heard': {who: sorted(names & known) for who, names in heard.items() if who in ('blaze', 'ghast', 'piglin', 'pillager', 'strider')}}


def sounds(folder):
    mark = None
    for row in packets(folder):
        data = bytes.fromhex(row['hex'])
        if found := re.search(rb'bds-sweep:mark ([^;]*);', data):
            mark = found[1].decode()
        if 'Sound' in row['name']:
            words = [w.decode() for w in re.findall(rb'[a-z_:.]{4,}', data)]
            print(mark, row['t_ms'], row['name'], words)


if __name__ == '__main__':
    {'dances': dances, 'sounds': sounds}[sys.argv[1]](sys.argv[2])
