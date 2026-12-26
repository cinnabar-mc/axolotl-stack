"""What BDS sent a scripted client in a `technical.py` group, added to the run's scenarios as cases of its own.

    python tools/bds-sweep/technical_wire.py riders|trading|opened|night|boats|seen|claims|raid|left|watchers RUN.json

`riders`: the seat a viewer is told of (actor data key 56) per mount and rider. `trading`: every trade screen
(`UpdateTrade`) and every answer to a request, by the mark before it. `night`: the villager's actor data as it
changed. `opened`: `trade_asleep` click by click. `boats`: BDS's corrections of the steered boat. `seen`: everything told of
the actors, by the mark before it. `claims`: what a lying player and its watcher were told. `raid`: the boss bar, the
horn, the bell and the player's effects of a raid. `left`: what lies in the players' crafting grids and stations at the
end, which no script can read. Needs `bds-sweep-dump` built
(`BDS_SWEEP_BIN`). Run it on both runs before `technical.py fixture`.
"""

from __future__ import annotations

import ast
import json
import os
import re
import struct
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DUMP = Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'debug')).resolve() / 'bds-sweep-dump.exe'


def dump(run: Path, names: str, player: str = 'BDSSweep') -> list[str]:
    """The client's packets of these names, one decoded packet a line."""
    capture = run.with_suffix('') / player / 'packets.jsonl'
    done = subprocess.run([str(DUMP), str(capture), '--input-tick', '--name', names], capture_output=True, check=True)
    return done.stdout.decode('utf-8', 'replace').splitlines()


def riders(run: Path) -> dict:
    lines = dump(run, 'SetActorLink,SetActorData,AddActor')
    kind, runtime, mount, seat, baby = {}, {}, {}, {}, {}
    for line in lines:
        if 'AddActorPacket(AddActorPacket' in line:
            unique = re.search(r'actor_unique_id: (-?\d+)', line)[1]
            own = re.search(r'actor_runtime_id: (\d+)', line)[1]
            kind[own], runtime[unique] = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1], own
    for line in lines:
        if 'SetActorLinkPacket(' in line:
            under, rider = (runtime.get(i) for i in re.findall(r'actor_unique_id: (-?\d+)', line)[:2])
            mount[rider] = under
    for line in lines:
        if 'SetActorLinkPacket(' in line:
            continue
        own = re.search(r'actor_runtime_id: (\d+)', line)[1]
        if at := re.search(r'id: 56, payload: \w+\(\w+ \{ type_: \w+, value: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line):
            seat[own] = [round(float(n), 4) for n in at.groups()]
        if flags := re.search(r'id: 0, payload: \w+\(\w+ \{ type_: \w+, value: (-?\d+)', line):
            baby[own] = bool(int(flags[1]) >> 11 & 1)
    rows = sorted({(kind[under], kind[rider] + (' (baby)' if baby.get(rider) else ''), json.dumps(seat.get(rider)))
                   for rider, under in mount.items() if rider and under})
    return {'wire': [[0, f'{rider} on {under}', json.loads(at)] for under, rider, at in rows]}


class Network:
    """Network little-endian NBT (varint integers and lengths) as plain values."""

    def __init__(self, data: bytes):
        self.data, self.at = data, 0

    def take(self, n: int) -> bytes:
        self.at += n
        return self.data[self.at - n:self.at]

    def varint(self) -> int:
        value = shift = 0
        while True:
            byte = self.take(1)[0]
            value |= (byte & 0x7F) << shift
            if not byte & 0x80:
                return value
            shift += 7

    def zigzag(self) -> int:
        value = self.varint()
        return (value >> 1) ^ -(value & 1)

    def text(self) -> str:
        return self.take(self.varint()).decode('utf-8', 'replace')

    def value(self, tag: int):
        if tag in (3, 4):
            return self.zigzag()
        if tag == 1:
            return struct.unpack('<b', self.take(1))[0]
        if tag == 2:
            return struct.unpack('<h', self.take(2))[0]
        if tag == 5:
            return round(struct.unpack('<f', self.take(4))[0], 6)
        if tag == 6:
            return struct.unpack('<d', self.take(8))[0]
        if tag == 8:
            return self.text()
        if tag == 9:
            inner = self.take(1)[0]
            return [self.value(inner) for _ in range(self.zigzag())]
        if tag == 10:
            out = {}
            while inner := self.take(1)[0]:
                name = self.text()
                out[name] = self.value(inner)
            return out
        raise ValueError(f'tag {tag} at {self.at}')

    def root(self):
        tag = self.take(1)[0]
        self.text()
        return self.value(tag)


def trading(run: Path) -> dict:
    screens, answers, label = [], [], 'start'
    for line in dump(run, 'UpdateTrade,ItemStackResponse,Text,ContainerClose,ItemStackRequest'):
        if mark := re.search(r'bds-sweep:mark trading ([^;"\\]*)', line):
            label = mark[1].strip()
        elif 'UpdateTradePacket(' in line:
            fields = {name: re.search(rf'\b{name}: ([^,]+),', line)[1] for name in
                      ('container_id', 'type_', 'size', 'trader_tier', 'use_new_trade_screen', 'using_economy_trade')}
            name = re.search(r'display_name: \w*\(?"([^"]*)"', line)
            screens.append([label, 'screen', {**fields, 'display_name': name and name[1], 'data': Network(blob(line)).root()}])
        elif 'ItemStackResponsePacket(' in line:
            for result, own in re.findall(r'result: (\w+), client_request_id: \w+ \{ id: (-?\d+)', line):
                answers.append([label, 'answer', result])
        elif 'ContainerClosePacket(' in line:
            answers.append([label, 'close from ' + ('BDS' if ' s2c ' in line else 'the client'),
                            re.search(r'server_initiated_close: (\w+)', line)[1]])
    return {'screens': screens, 'answers': answers}


def opened(run: Path) -> dict:
    """For `trade_asleep`: every click with the villager's state at it (asleep, on the ground, height, distance of the eyes) and whether a trade screen came
    before the next one; and the ticks at which it fell asleep or was up again."""
    screens = {row[0] for row in trading(run)['screens']}
    rows, asleep = [], None
    for tick, what, value in json.loads(run.read_text(encoding='utf-8'))['trading']['rows']:
        if what == 'state':
            rows.append([tick, 'click', [*value, 'screen' if value[0] in screens else 'no screen']])
        elif what == 'villager' and value[0] != asleep:
            asleep = value[0]
            rows.append([tick, 'asleep' if asleep else 'up', value[2:]])
    return {'asleep': rows}


def night(run: Path, kind: str = 'villager_v2') -> dict:
    """What the actor data of the one actor of a kind said, entry by entry as it changed, by input tick."""
    rows, last, own, label = [], {}, None, 'start'
    for line in dump(run, 'AddActor,SetActorData,Text,ActorEvent,Animate'):
        tick = int(line.split(' ', 1)[0])
        if mark := re.search(r'bds-sweep:mark \w+ ([^;"\\]*)', line):
            rows.append([tick, 'mark', mark[1].strip()])
        elif own is None and 'AddActorPacket(AddActorPacket' in line and f'"minecraft:{kind}"' in line:
            own = re.search(r'actor_runtime_id: (\d+)', line)[1]
        if own is None or f'actor_runtime_id: {own} ' not in line:
            continue
        for key, value in re.findall(r'DataItemEntry \{ id: (\d+), payload: \w+\(\w+ \{ type_: \w+, value: ((?:\w+ \{[^}]*\}|"[^"]*"|[^ }]+)) \}\)', line):
            if last.get(key) != value:
                last[key] = value
                rows.append([tick, f'key {key}', value])
        if 'ActorEventPacket(' in line:
            rows.append([tick, 'event', re.search(r'event_id: (\w+)|event: (\w+)', line)[0]])
    return {'actor data': rows}


def boats(run: Path) -> dict:
    """By trial (the mark before it): every `CorrectPlayerMovePrediction` of the vehicle, `[input, corrected input, place,
    speed, yaw, turning, on the ground]`, inputs counted from the mark, and what the watching player was sent about the
    boat (`relays`: `[input, x, y, z, yaw]`, absent axes null). Places are the wire's."""
    vector = lambda line, name: [round(float(n), 6) for n in re.search(  # noqa: E731
        name + r': Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line).groups()]
    corrections: dict[str, list] = {}
    label, start = None, 0
    for line in dump(run, 'CorrectPlayerMovePrediction,Text'):
        tick = int(line.split(' ', 1)[0])
        if mark := re.search(r'bds-sweep:mark ([^;"\\]*)', line):
            label, start = mark[1].strip(), tick
            # The mark names the scenario twice: its own name and the label.
            label = label[:len(label) // 2].strip()
            corrections.setdefault(label, [])
        elif label and 'prediction_type: Vehicle' in line:
            rotation = re.search(r'rotation: Vec2 \{ x: ([-\d.e]+), y: ([-\d.e]+)', line)
            turning = re.search(r'vehicle_angular_velocity: Some\(([-\d.e]+)\)', line)
            corrections.setdefault(label, []).append([
                tick - start, int(re.search(r'inputtick: (\d+)', line)[1]) - start, vector(line, 'pos'), vector(line, 'pos_delta'),
                round(float(rotation[2]), 4), turning and round(float(turning[1]), 4), 'on_ground: true' in line])
    return {f'corrections: {label}': rows for label, rows in corrections.items()}


SHOWN = 'AddActor,AddPlayer,Text,SetActorData,ActorEvent,LevelSoundEvent,SetActorMotion,LevelEvent,BossEvent,MobEffect,Animate,HurtArmor,PlaySound,StopSound,InventoryContent'


def seen(run: Path) -> dict:
    """By trial (the mark before it), all a client was told of the actors, `[input since the mark, what, value]`: actor flags
    as they turn on (`+N`) and off (`-N`), other actor data by id, events, sounds, pushes, boss bars and effects."""
    out: dict[str, list] = {}
    names: dict[str, str] = {}
    unique: dict[str, str] = {}
    flags: dict[tuple, int] = {}
    count: dict[str, int] = {}
    label, start, last = None, 0, 0
    number = lambda text: round(float(text), 5)  # noqa: E731
    vector = lambda text: [number(n) for n in re.search(  # noqa: E731
        r'Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', text).groups()]
    who = lambda line: names.get(re.search(r'actor_runtime_id: (\d+)', line)[1], '?')  # noqa: E731
    for line in dump(run, SHOWN):
        # A few packets carry no input of the client: they go with the one before.
        head = line.split(' ', 1)[0]
        last = tick = int(head) if head.isdigit() else last
        body = line.split('Packet(', 1)[1]
        packet = re.search(r'(\w+)Packet\(', line)[1]
        if packet in ('AddActor', 'AddPlayer'):
            kind = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1] if packet == 'AddActor' else 'other player'
            count[kind] = count.get(kind, 0) + 1
            name = kind if count[kind] == 1 else f'{kind} {count[kind]}'
            names[re.search(r'actor_runtime_id: (\d+)', line)[1]] = name
            if own := re.search(r'actor_unique_id: (-?\d+)', line):
                unique[own[1]] = name
        if packet == 'Text':
            if mark := re.search(r'bds-sweep:mark ([^;"\\]*)', line):
                label = mark[1].strip()
                label = label[:len(label) // 2].strip()
                start = tick
                names.setdefault('1', 'player')
                out[label] = []
            continue
        if packet == 'SetActorData' or packet == 'AddActor':
            name, value = who(line), []
            for key, kind, data in re.findall(r'DataItemEntry \{ id: (\d+), payload: \w+\((\w+) \{ type_: \w+, value: ((?:Vec3 \{[^}]*\}|[^}])*)\}', line):
                if key in ('0', '92'):
                    now, before = int(data), flags.get((name, key), 0)
                    flags[name, key] = now
                    base = 0 if key == '0' else 64
                    if packet == 'SetActorData':
                        value += [f'{"+" if now >> bit & 1 else "-"}{base + bit}' for bit in range(64) if (now ^ before) >> bit & 1]
                elif packet == 'SetActorData':
                    value.append(f'{key}: {data.strip()}')
            if value:
                value = [f'data of {name}', ' '.join(value)]
            elif packet == 'AddActor':
                value = ['comes', name]
        elif packet == 'InventoryContent':
            # Of what a player carries only the wear of the off hand (container 119), four bytes behind the tag's name.
            worn = re.search(r'container_id: 119,.*?(b"(?:[^"\\]|\\.)*Damage(?:[^"\\]|\\.)*")', line)
            if not worn:
                continue
            tags = ast.literal_eval(worn[1])
            value = ['off hand worn', int.from_bytes(tags[(at := tags.index(b'Damage') + 6):at + 4], 'little')]
        elif packet == 'ActorEvent':
            value = [f'event of {who(line)}', re.search(r'event_id: ([^,]+), data: (-?\d+)', body).group(1, 2)]
        elif packet == 'LevelSoundEvent':
            sound, data, kind = re.search(r'sound_event: "?([^",]+)"?.*?data: (-?\d+), actor_identifier: "([^"]*)"', body).groups()
            value = ['sound', [sound, int(data), kind.removeprefix('minecraft:'), *vector(body)]]
        elif packet == 'SetActorMotion':
            value = [f'push of {who(line)}', vector(body)]
        elif packet == 'LevelEvent':
            value = ['level event', [re.search(r'event_id: (\w+)', body)[1], *vector(body), int(re.search(r'data: (-?\d+)', body)[1])]]
        else:
            # Whole, without the names of Rust types.
            value = [packet, re.sub(r'\b[A-Z]\w+(?:\(| \{) ?', '', body)[:400]]
        if label and value:
            out[label].append([tick - start, *value])
    return {f'seen: {name}': rows for name, rows in out.items()}


def mounts(run: Path) -> dict:
    """By scene, what its own rider was sent: `corrections` of the vehicle as `boats` has them without yaw, `links` (`[input since the first mark, vehicle, rider, type,
    immediate, rider's wish, turning]`), and `seat`, the rider's actor data 56 to 60 and what they become."""
    out: dict[str, list] = {}
    for folder in sorted(path for path in run.with_suffix('').iterdir() if path.is_dir()):
        kinds, label, start = {}, None, 0
        for line in dump(run, 'CorrectPlayerMovePrediction,Text,SetActorLink,SetActorData,AddActor', folder.name):
            head = line.split(' ', 1)[0]
            tick = int(head) if head.isdigit() else 0
            if 'AddActorPacket(AddActorPacket' in line:
                kinds[re.search(r'actor_unique_id: (-?\d+)', line)[1]] = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1]
            elif mark := re.search(rf'bds-sweep:mark (.*?) @{folder.name} ([^;"\\]*)', line):
                if mark[1] != label:
                    label, start = mark[1], tick
                    out[label] = []
                out[label].append([tick - start, 'mark', mark[2].strip()])
            elif label is None:
                continue
            elif 'prediction_type: Vehicle' in line:
                place, speed = ([round(float(number), 5) for number in re.search(name + r': Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line).groups()] for name in ('pos', 'pos_delta'))
                out[label].append([tick - start, 'correction', [int(re.search(r'inputtick: (\d+)', line)[1]) - start, *place, *speed]])
            elif 'SetActorLinkPacket(' in line:
                vehicle, rider = re.findall(r'actor_unique_id: (-?\d+)', line)[:2]
                out[label].append([tick - start, 'link', [kinds.get(vehicle, '?'), kinds.get(rider, 'player'), *re.search(r'type_: (\w+), immediate: (\w+), passenger_initiated: (\w+)', line).groups()]])
            elif 'SetActorDataPacket(' in line and (seat := re.findall(r'DataItemEntry \{ id: (5[6-9]|60), payload: \w+\(\w+ \{ type_: \w+, value: ((?:Vec3 \{[^}]*\}|[^}])*)\}', line)):
                out[label].append([tick - start, 'seat of ' + re.search(r'actor_runtime_id: (\d+)', line)[1], ' '.join(f'{key}: {value.strip()}' for key, value in seat)])
    return {f'wire: {label}': rows for label, rows in out.items()}


def left(run: Path) -> dict:
    """By player, what the last whole send of its screens' slots (window 124) holds, without the cursor."""
    rows = []
    for folder in sorted(path for path in run.with_suffix('').iterdir() if path.is_dir()):
        names, held = {}, {}
        for line in dump(run, 'ItemRegistry,InventoryContent', folder.name):
            if 'ItemRegistryPacket' in line:
                names = dict((number, name) for name, number in re.findall(r'item_name: "minecraft:([^"]+)", item_id: (-?\d+)', line))
            elif re.search(r'container_id: 124,', line):
                stacks = re.findall(r'\{ id: (-?\d+), stacksize: (\d+)', line)
                held = {slot: f'{names.get(kind, kind)}*{count}' for slot, (kind, count) in enumerate(stacks) if slot and kind != '0'}
        rows.append([0, folder.name, held])
    return {'left in screens': rows}


def raid(run: Path) -> dict:
    """What the raided player's client is sent of the raid, in its inputs from the one Bad Omen is told in on (tick 300 of
    `raids.js`): the bar at each change of its text and where it stands full or empty, the horn and the bell with their
    places from the bell, and the effects a raid gives."""
    rows: list = []
    start, last, bar = None, 0, None
    effects = {28: 'bad_omen', 29: 'village_hero', 36: 'raid_omen'}
    for line in dump(run, 'BossEvent,LevelSoundEvent,MobEffect'):
        head = line.split(' ', 1)[0]
        last = tick = int(head) if head.isdigit() else last
        if found := re.search(r'event_id: (\w+), effect_id: (\d+), effect_amplifier: (\d+).*?duration_ticks: (-?\d+)', line):
            how, effect, level, ticks = found.groups()
            if int(effect) in effects:
                start = tick if start is None else start
                rows.append([tick, f'effect {effects[int(effect)]}', [how, int(level), int(ticks)]])
        elif found := re.search(r'event_type: (\w+), name: "([^"]*)".*?health_percent: ([\d.e-]+)', line):
            how, text, share = found[1], found[2], round(float(found[3]), 3)
            if (how, text) != bar or share in (0.0, 1.0) or '%' in text:
                rows.append([tick, 'bar', [how, text, share]])
            bar = (how, text)
        elif found := re.search(r'sound_event: "?(raid\.horn|block\.bell\.hit|apply_effect\.[a-z_]+)"?.*?x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)', line):
            x, y, z = (round(float(n), 1) for n in found.group(2, 3, 4))
            rows.append([tick, f'sound {found[1]}', [round(x - 8, 1), round(y + 60, 1), round(z - 8, 1)]])
    name = next(iter(json.loads(run.read_text(encoding='utf-8'))))
    return {f'raid: {name}': [[tick - (start or 0), what, value] for tick, what, value in rows]}


def watchers(run: Path) -> dict:
    """Who is shown the bar of a raid (`raids.js`, MODE=watchers): BDS sends the whole bar again every
    20 ticks and never takes it away, so who still gets it is who is in reach: how often each player got it, and the walker at each place (40 ticks)."""
    rows: list = []
    for player in ('BDSSweep', 'Beside', 'Hitter', 'FarOne', 'Walker'):
        mark, told = 'start', {}
        for line in dump(run, 'BossEvent,Text', player):
            if found := re.search(r'bds-sweep:mark watchers ([^;"\\]*)', line):
                mark = found[1].strip()
                told.setdefault(mark, 0)
            elif 'event_type: ' in line:
                told[mark] = told.get(mark, 0) + 1
        rows.append([0, f'bars sent to {player}', sum(told.values())])
        if player == 'Walker':
            rows.append([0, 'bars sent to the walker at', {name.removeprefix('walker at '): sent for name, sent in told.items() if name.startswith('walker at')}])
    return {'raid: watchers': rows}


def claims(run: Path) -> dict:
    """By trial (the mark before it): what BDS answered the player who lies, and what a second player was told of it: its
    moves (`MovePlayer`: place at the eyes, mode, on the ground) and its speed (`SetActorMotion`, `AddPlayer`). Counted in
    the inputs of the client that was told, from the mark."""
    out: dict[str, list] = {}
    vector = lambda name, line: [round(float(n), 5) for n in re.search(  # noqa: E731
        name + r': Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line).groups()]

    def told(player: str, names: str, read) -> None:
        label, start, last = None, 0, 0
        for line in dump(run, names + ',Text', player):
            head = line.split(' ', 1)[0]
            last = tick = int(head) if head.isdigit() else last
            if mark := re.search(r'bds-sweep:mark ([^;"\\]*)', line):
                label = mark[1].strip()
                label, start = label[:len(label) // 2].strip(), tick
                out.setdefault(label, [])
            elif label and 'TextPacket' not in line and (said := read(line)):
                out[label].append([tick - start, *said])

    told('BDSSweep', 'CorrectPlayerMovePrediction,MovePlayer,SetActorMotion', lambda line: (
        ('is corrected to', [vector('pos', line), vector('pos_delta', line), int(re.search(r'inputtick: (\d+)', line)[1])]) if 'CorrectPlayer' in line
        else ('is moved to', [vector('position', line), re.search(r'position_mode: (\w+)', line)[1]]) if 'MovePlayerPacket(' in line and 'runtime_id: 1 }' in line.split('position')[0]
        else ('is pushed', vector('motion', line)) if 'SetActorMotionPacket(' in line and 'runtime_id: 1 }' in line.split('motion')[0] else None))
    other = next(re.search(r'actor_runtime_id: (\d+)', line)[1] for line in dump(run, 'AddPlayer', 'BDSWatch') if 'player_name: "BDSSweep"' in line)
    about = f'actor_runtime_id: {other} }}'
    told('BDSWatch', 'MovePlayer,SetActorMotion,MoveActorDelta', lambda line: (
        None if about not in line.split('position' if 'MovePlayer' in line else 'motion')[0]
        else ('is seen at', [vector('position', line), re.search(r'position_mode: (\w+)', line)[1], 'on_ground: true' in line]) if 'MovePlayerPacket(' in line
        else ('is seen to have the speed', vector('motion', line)) if 'SetActorMotionPacket(' in line else ('is seen to move', line.split('move_data: ')[1][:200])))
    cases = {}
    trials = json.loads(run.read_text(encoding='utf-8'))
    for name, rows in out.items():
        # Counted from the first input that moves: how the walk went, not when it was told.
        places = [value[0] for _, what, value in rows if what == 'is seen at' and value[1] == 'Normal']
        first = next((n for n, place in enumerate(places) if place != places[0]), 1)
        speeds: list = []
        for _, what, value in trials[name]['rows']:
            if what == 'speed' and (not speeds or speeds[-1] != value):
                speeds.append(value)
        cases[name] = [[0, 'speeds on BDS, each once', speeds]]
        cases[f'wire: {name}'] = [[0, 'the other player sees it at z', [round(place[2] - places[0][2], 4) for place in places[first - 1:first + 95]]],
                                  [0, 'the other player is told', sorted({what for _, what, _ in rows if what.startswith('is seen')})]]
        cases[f'wire: {name}'] += [[0, what, [round(value[0][2] - places[0][2], 4), value[1]]] for _, what, value in rows if what == 'is corrected to' and value[1] != [0.0, 0.0, 0.0]]
    return cases


def blob(line: str) -> bytes:
    """The bytes of a `Nbt(b"...")` in a decoded line."""
    text = re.search(r'data: Nbt\(b"((?:[^"\\]|\\.)*)"\)', line)[1]
    out, i = bytearray(), 0
    plain = {'n': 10, 'r': 13, 't': 9, '0': 0, '\\': 92, '"': 34, "'": 39}
    while i < len(text):
        if text[i] != '\\':
            out += text[i].encode()
            i += 1
        elif text[i + 1] == 'x':
            out.append(int(text[i + 2:i + 4], 16))
            i += 4
        else:
            out.append(plain[text[i + 1]])
            i += 2
    return bytes(out)


def main() -> None:
    kind, run = sys.argv[1], Path(sys.argv[2])
    cases = json.loads(run.read_text(encoding='utf-8'))
    for name, rows in {'riders': riders, 'trading': trading, 'opened': opened, 'night': night, 'boats': boats, 'seen': seen, 'claims': claims, 'raid': raid, 'left': left, 'watchers': watchers, 'mounts': mounts}[kind](run).items():
        cases[name] = {'rows': rows}
        print(name, len(rows))
    run.write_text(json.dumps(cases, indent=1), encoding='utf-8')


if __name__ == '__main__':
    main()
