"""What BDS made of our packs and settings (session K1 of docs/research/verification-backlog.md), as one table.

    python tools/bds-sweep/pack_tables.py

Reads the last capture of `packs-new`, `packs-cameras`, `packs-nocheats`, `packs-chat-dropped`, `packs-chat-disabled`,
`packs-closed` and `packs-seed-*`, `packs-versions` (each made by `player_script.py scripts/NAME.txt --label NAME`) and writes
`crates/unastar-data/data/measured/packs.json` with its manifest entry.
"""

from __future__ import annotations

import itertools
import json
import re
import struct
import subprocess
from pathlib import Path

import backlog_tables as tables
import bds_runtime

SESSIONS = ('packs-new', 'packs-cameras', 'packs-nocheats', 'packs-chat-dropped', 'packs-chat-disabled', 'packs-closed')
SEEDS = {'hello': 'hello', 'glacier': 'Glacier', 'large': '9007199254740993'}
VALUES = {'things:size': range(4), 'things:lit': (False, True), 'things:kind': ('a', 'b'),
          'minecraft:cardinal_direction': ('south', 'west', 'north', 'east'),
          'minecraft:block_face': ('down', 'up', 'north', 'south', 'west', 'east'),
          'minecraft:vertical_half': ('bottom', 'top')}
STATES = {'things:plain': [], 'things:soft': [], 'things:marble': ['things:size', 'things:lit', 'things:kind'],
          'things:arrow': ['minecraft:cardinal_direction', 'minecraft:block_face', 'minecraft:vertical_half']}


def last(name: str) -> Path:
    found = sorted((bds_runtime.RUNTIME / 'captures').glob(f'{name}-2*'))
    if not found:
        raise SystemExit(f'no capture of {name}')
    return found[-1]


def packets(session: Path, who: str, names: str) -> list[str]:
    done = subprocess.run([tables.DUMP, session / who / 'packets.jsonl', '--name', names], capture_output=True, check=True)
    text = done.stdout.decode('utf-8', 'replace').splitlines()
    if broken := [line[:200] for line in text if '<undecodable' in line]:
        raise SystemExit(f'{session.name}: {broken}')
    return text


def raw(session: Path, who: str, name: str) -> bytes:
    for line in (session / who / 'packets.jsonl').open(encoding='utf-8'):
        if f'"{name}"' in line:
            return bytes.fromhex(json.loads(line)['hex'])
    raise SystemExit(f'{session.name}: no {name}')


def network_hash(name: str, states: dict) -> int:
    """A block state's network id: FNV-1a over its little-endian NBT."""
    text = lambda value: struct.pack('<H', len(value)) + value.encode()  # noqa: E731
    out = b'\x0a\0\0\x08' + text('name') + text(name) + b'\x0a' + text('states')
    for key, value in sorted(states.items()):
        kind = b'\x01' if isinstance(value, bool) else b'\x03' if isinstance(value, int) else b'\x08'
        body = bytes([value]) if isinstance(value, bool) else struct.pack('<i', value) if isinstance(value, int) else text(value)
        out += kind + text(key) + body
    total = 0x811c9dc5
    for byte in out + b'\0\0':
        total = ((total ^ byte) * 0x01000193) & 0xffffffff
    return total


def named(numbers: set[int]) -> dict[int, list]:
    """Which block and states each number is; of a vanilla block nothing."""
    found = {}
    for block, keys in STATES.items():
        for values in itertools.product(*(VALUES[key] for key in keys)):
            states = dict(zip(keys, values))
            if (number := network_hash(block, states)) in numbers:
                found[number] = [block, states]
    return found


def definition(packet: bytes, block: str) -> str:
    """The definition of `block` in StartGame, as hexadecimal network NBT."""
    text = lambda value: bytes([len(value)]) + value.encode()  # noqa: E731
    at = packet.index(text(block) + b'\x0a\0')
    start = at + 1 + len(block)
    end = Reader(packet, start).root()
    return packet[start:end].hex()


class Reader:
    """Finds where a network NBT value ends."""

    def __init__(self, data: bytes, at: int) -> None:
        self.data, self.at = data, at

    def varint(self) -> int:
        value = shift = 0
        while True:
            byte = self.data[self.at]
            self.at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    def pass_text(self) -> None:
        length = self.varint()
        self.at += length

    def root(self) -> int:
        self.at += 1
        self.pass_text()
        self.skip(10)
        return self.at

    def skip(self, kind: int) -> None:
        if kind in (1, 2, 5, 6):
            self.at += {1: 1, 2: 2, 5: 4, 6: 8}[kind]
        elif kind in (3, 4):
            self.varint()
        elif kind == 8:
            self.pass_text()
        elif kind == 9:
            inner = self.data[self.at]
            self.at += 1
            for _ in range(self.varint() >> 1):
                self.skip(inner)
        elif kind == 10:
            while (inner := self.data[self.at]) != 0:
                self.at += 1
                self.pass_text()
                self.skip(inner)
            self.at += 1
        else:
            raise SystemExit(f'NBT tag {kind}')


def answers(session: Path) -> dict[str, dict[str, str | None]]:
    """What each player's own commands were answered with: the last message's name, nothing without an answer."""
    told: dict[str, dict[str, str | None]] = {}
    for who in ('Boss', 'Guest'):
        asked = None
        for line in packets(session, who, 'CommandRequest,CommandOutput'):
            if match := re.search(r' c2s .*?command: "/([^"]*)"', line):
                asked = match[1].rstrip('\\').strip()
                told.setdefault(who, {})[asked] = None
            elif asked is not None:
                told[who][asked] = re.findall(r'message_id: "([^"]*)"', line)[-1]
    # Its text is the whole list of commands.
    return {who: {line: answer for line, answer in rows.items() if not line.startswith(('help', 'tellraw'))} for who, rows in told.items()}


def new(session: Path) -> dict:
    listed = {name: int(number) for name, number in re.findall(
        r'item_name: "([^"]+)", item_id: (-?\d+)', '\n'.join(packets(session, 'Maker', 'ItemRegistry')))}
    ours = {name: number for name, number in listed.items() if name.startswith('things:')}
    by_number = sorted(ours, key=ours.get)
    start = raw(session, 'Maker', 'StartGamePacket')
    blocks = {name: {'item': ours[name], 'definition': definition(start, name)}
              for name in STATES if name in ours}
    creative = '\n'.join(packets(session, 'Maker', 'CreativeContent'))
    groups = re.findall(r'creative_category: (\w+), name: "([^"]*)"', creative)
    numbers = {number: name for name, number in listed.items()}
    entries = [(numbers[int(item)], groups[int(group)]) for item, group in
               re.findall(r'item_instance: \w+ \{ id: (-?\d+),.*?group_index: (\d+)', creative)]
    last_of = {group: name for name, group in entries}
    actors = {}
    for entry in re.finditer(rb'\x08\x03bid(.)([ -~]*?)\x01\x0bhasspawnegg(.)\x08\x02id(.)(things:\w+?)\x03\x03rid(..)\x01',
                             raw(session, 'Maker', 'AvailableActorIdentifiersPacket'), re.S):
        number = (entry[6][0] & 127 | entry[6][1] << 7) >> 1
        actors[entry[5].decode()] = {'bid': entry[2].decode(), 'egg': entry[3] == b'\1', 'number': number}
    for line in packets(session, 'Maker', 'AddActor'):
        if match := re.search(r'actor_type: "(things:\w+)"', line):
            actors[match[1]]['attributes'] = re.findall(r'name: "minecraft:(\w+)"', line) or re.findall(r'"minecraft:(\w+)", min_value', line)
    placed = {}
    for line in packets(session, 'Maker', 'UpdateBlock'):
        match = re.search(r'x: (-?\d+), y: (-?\d+), z: (-?\d+) \}, block_runtime_id: (\d+)', line)
        placed.setdefault(' '.join(match.group(1, 2, 3)), int(match[4]))
    names = named(set(placed.values()))
    return {
        'items': [name for name in by_number if ours[name] > 0 and not name.endswith('_spawn_egg')],
        'eggs': [name for name in by_number if name.endswith('_spawn_egg')],
        'blocks': blocks,
        'creative': [[name, *group, last_of[group] == name] for name, group in entries if name.startswith('things:')],
        'actors': dict(sorted(actors.items())),
        'states': [[*names[number], number] for number in sorted(names)],
        # Looking south and west, on the floor.
        'placed': [[yaw, *names[placed[at]]] for yaw, at in ((0, '0 -60 3'), (90, '-3 -60 0'))],
    }


def cameras(session: Path) -> dict:
    presets = '\n'.join(packets(session, 'Maker', 'CameraPresets'))
    aim = '\n'.join(packets(session, 'Maker', 'CameraAimAssistPresets'))
    splines = '\n'.join(packets(session, 'Maker', 'CameraInstruction'))
    return {
        'presets': re.findall(r'name: "([^"]*)", inherit_from', presets),
        'aim_categories': re.findall(r'CategoryDefinition \{ name: "([^"]*)"', aim),
        'aim_presets': re.findall(r'PresetDefinition \{ identifier: "([^"]*)"', aim),
        'splines_in_the_join': len(re.findall(r'CameraSplineDefinition', '\n'.join(packets(session, 'Maker', 'CameraSpline')))),
        'played': re.findall(r'spline_identifier: "([^"]*)"', splines),
    }


def versions(session: Path) -> dict:
    """Of the full block in a document of each format version: `[its geometry is the old one, ignoreGeometryForIsSolid, packed_bools]`."""
    start = raw(session, 'Maker', 'StartGamePacket')
    out = {}
    for name in sorted(set(re.findall(rb'things:v[0-9_]+', start))):
        told = bytes.fromhex(definition(start, name.decode()))
        value = lambda key: told[told.index(key) + len(key)]  # noqa: E731
        out[name.decode()[8:].replace('_', '.')] = [bool(value(b'isV1Fullblock')), bool(value(b'ignoreGeometryForIsSolid')), value(b'packed_bools')]
    return out


def seed(name: str) -> int:
    """`RandomSeed` of the world `packs-seed-NAME` made."""
    level = (last(f'packs-seed-{name}') / 'level.dat').read_bytes()
    at = level.index(b'\x04\x0a\0RandomSeed') + 13
    return struct.unpack('<q', level[at:at + 8])[0]


def main() -> None:
    session = {name: last(name) for name in SESSIONS}
    told = '\n'.join(packets(session['packs-closed'], 'Late', 'Disconnect'))
    table = {
        'new': new(session['packs-new']),
        'cameras': cameras(session['packs-cameras']),
        'commands': {name.removeprefix('packs-'): answers(session[name]) for name in SESSIONS[2:5]},
        # As text: the last is more than a JSON number holds everywhere.
        'seeds': {text: str(seed(name)) for name, text in SEEDS.items()},
        'versions': versions(last('packs-versions')),
        'closed': list(re.search(r'reason: (\w+),.*?message: "([^"]*)"', told).group(1, 2)),
    }
    text = json.dumps(table, indent=1) + '\n'
    tables.commit('packs', 'packs.json', text, sum(len(part) for part in table.values()), list(session.values()),
                  'K1: the packs of tools/bds-sweep/packs and single settings, played with scripted clients (player_script.py); '
                  'numbers and definitions from StartGame, ItemRegistry, AvailableActorIdentifiers and CreativeContent')
    print(text)


if __name__ == '__main__':
    main()
