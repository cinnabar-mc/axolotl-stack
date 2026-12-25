"""fishing_fixture.py RECORDING OUT: cut the casts out of a client-diff `fishing` recording.

RECORDING is `fishing-vanilla-go.jsonl` of client-diff scenario `fishing` (BDS 1.26.51, 2026-10-30, sha256
abfcf12f...): one packet per line with its time. OUT holds, per use of the rod that cast a hook, the client's use
packets, what reeling in cost the rod, and what BDS sent about the hook, its catch and the rod, each with the server tick it arrived in, counted
from the tick the hook appeared.
"""
import hashlib, json, struct, sys

TARGETS = {  # Where the scenario's player looked for each cast, and the rod's Lure.
    'water 1': ([0.5, -60.5, 6.5], 3), 'water 2': ([0.5, -60.5, 6.5], 3), 'water 3': ([0.5, -60.5, 6.5], 3),
    'reeled early': ([0.5, -60.5, 6.5], 3), 'ground': ([0.5, -60.5, -3.5], 3), 'slot switch': ([0.5, -60.5, 6.5], 3),
    'cow': ([0.5, -59.5, -3.5], 0),
}
KEEP = {'AddActor', 'MoveActorDelta', 'SetActorMotion', 'SetActorData', 'ActorEvent', 'RemoveActor', 'AddItemActor',
        'LevelSoundEvent', 'CompletedUsingItem', 'InventoryTransaction'}


def varint(data, at):
    value = shift = 0
    while True:
        byte = data[at]; at += 1; value |= (byte & 127) << shift; shift += 7
        if byte < 128:
            return value, at


def damage(row):
    """The `Damage` tag of the first item in a packet."""
    data = bytes.fromhex(row['hex']); at = data.index(b'\x06\x00Damage')
    return struct.unpack_from('<i', data, at + 8)[0]


def ids(row):
    """(runtime id or None) of the actor a packet is about, and AddActor's identifier."""
    data = bytes.fromhex(row['hex']); _, at = varint(data, 0)
    name = row['name']
    if name == 'AddActor':
        unique, at = varint(data, at); runtime, at = varint(data, at); size, at = varint(data, at)
        return runtime, data[at:at + size].decode(), unique
    if name in ('MoveActorDelta', 'SetActorMotion', 'SetActorData', 'ActorEvent'):
        return varint(data, at)[0], None, None
    if name == 'RemoveActor':
        return None, None, varint(data, at)[0]
    return None, None, None


raw = open(sys.argv[1], 'rb').read()
rows = [json.loads(line) for line in raw.decode().splitlines()]
starts = [i for i, r in enumerate(rows) if r['name'] == 'AddActor' and ids(r)[1] == 'minecraft:fishing_hook']
assert len(starts) == len(TARGETS)
casts = []
for (name, (look_at, lure)), start in zip(TARGETS.items(), starts):
    runtime, _, unique = ids(rows[start]); zero = rows[start]['t_ms']
    end = next(i for i, r in enumerate(rows) if r['name'] == 'RemoveActor' and ids(r)[2] == unique)
    last = rows[end]['t_ms']
    use = [i for i, r in enumerate(rows) if r['dir'] == 'c2s' and r['name'] == 'InventoryTransaction']
    cast = max(i for i in use if i < start)
    reel = next((i for i in use if start < i < end), None)
    packets = []
    for r in rows[start:]:
        if r['t_ms'] > last + 20:
            break
        if r['dir'] != 's2c' or r['name'] not in KEEP or len(r['hex']) > 2400:
            continue
        about = ids(r)
        if r['name'] in ('MoveActorDelta', 'SetActorMotion', 'SetActorData', 'ActorEvent') and about[0] != runtime:
            if not (name == 'cow' and r['name'] in ('SetActorMotion', 'ActorEvent') and about[0] == runtime - 1):
                continue
        if r['name'] == 'RemoveActor' and about[2] != unique:
            continue
        if r['name'] == 'SetActorData' and len(r['hex']) > 200:  # everything the AddActor already said
            continue
        if r['name'] == 'LevelSoundEvent' and name == 'cow' and '09756e646566696e6564' in r['hex'][:24] and r['t_ms'] > zero + 200:
            continue  # the unnamed hit sound, every tick
        packets.append([round((r['t_ms'] - zero) / 50), r['hex']])
    after = [r for r in rows[start:end + 9] if r['dir'] == 's2c' and r['name'] == 'InventoryTransaction'
             and r['t_ms'] >= last - 20 and '44616d616765' in r['hex']]
    wear = damage(after[-1]) - damage(rows[reel]) if reel else None
    casts.append({'name': name, 'look_at': look_at, 'lure': lure, 'cast': rows[cast]['hex'],
                  'reel': rows[reel]['hex'] if reel else None, 'wear': wear, 'packets': packets})
head = {'source': 'client-diff scenario fishing, BDS 1.26.51, 2026-10-30; player at feet (0.5, -60, 0.5), water in '
                  'x -2..2, y -63..-61, z 3..8, clear sky; cut by tools/bds-sweep/fishing_fixture.py',
        'recording_sha256': hashlib.sha256(raw).hexdigest()}
with open(sys.argv[2], 'w', encoding='utf-8', newline='\n') as out:
    out.write('{\n' + ''.join(f'"{k}": {json.dumps(v)},\n' for k, v in head.items()) + '"casts": [\n')
    for n, c in enumerate(casts):
        rest = {k: v for k, v in c.items() if k != 'packets'}
        out.write(json.dumps(rest)[:-1] + ', "packets": [\n' + ',\n'.join(json.dumps(p) for p in c['packets']) + ']}'
                  + (',\n' if n + 1 < len(casts) else '\n'))
    out.write(']}\n')
print({c['name']: len(c['packets']) for c in casts})
