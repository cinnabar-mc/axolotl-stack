"""BDS's answers to the commands it runs but does not advertise.

`AvailableCommands` names commands (enum `CommandName`) that have no entry in it. This asks a
dedicated server what they do, for a member, a visitor, an operator and the console, on fresh flat
worlds of plain BDS, one slot (`BDS_RUNTIME`, `BDS_PORT`; the README, "Parallel slots"):

    run OUT [--client-dir DIR]   plays every session of SESSIONS into OUT
    fixture OUT OUT2             what both runs share, to FIXTURE; what differs is printed

The players are `bds-sweep-client`s told what to type by `/tellraw` from the console. A case is
one line typed by one of them: its `CommandOutput`, field by field, with the data set. What another
player is sent meanwhile is kept in `seen`. Ids a world draws at random are replaced by
`<id NAME>` / `<uuid NAME>`. Other versions: `BDS_VERSION` in `bds_runtime.py` and this script's
FIXTURE; nothing here names a version.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import level_data  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
FIXTURE = REPO / 'crates/unastar/src/command/exec/testdata/bds-hidden-commands.json'
COMMANDS = REPO / 'crates/unastar-data/output/available_commands.json'
LEVEL = 'hidden-commands'
PLAYERS = ['HcOp', 'HcMember', 'HcVisitor', 'HcKit', 'HcFar']
IDENTITY = '7c0ffee0-5eed-4a11-9d00-0000000000{:02x}'
SETTLE_S = 0.12

HIDDEN = ['codebuilder_actorinfo', 'querytarget', 'listd', 'gettopsolidblock', 'agent', 'clearrealmevents']

# Names the public sources know: minecraft.wiki's "Commands" (Bedrock, Education, removed, developer
# and agent commands), Mojang's `metadata/command_modules` and the public permission tables. Those
# the server advertises are left out when this is played.
CANDIDATES = '''
ability agent attack chat classroommode clearfixedinv closechat closewebsocket code codebuilder
codebuilder_actorinfo codebuilder_interact clearrealmevents collect compute createagent debug
dedicatedwsserver defaultgamemode destroy detect detectredstone drop dropall enableencryption
executeasself experience export fly g getchunkdata getchunks geteduclientinfo geteduserverinfo
getitemcount getitemdetail getitemspace getlocalplayername getspawnpoint gettopsolidblock global
globalpause gametips home immutableworld inspect inspectdata item l lesson listd local locatebiome mixer
move ops p party perf placefeature position project querytarget raid remove resupply seed
set_movement_authority setfixedinvslot setfixedinvslots setspawn solid spawnitem spectate swing takepicture
team test tickinginterval till tm tpagent transferserver trigger turn unban ban ban-ip banlist pardon
version videostream videostreamaction volumearea vote warp waypoint wb worldborder worldbuilder
wsserver_connect save-all save-off save-on allowlistd permissions realms clearrealmevent
'''.split()

LOOT = {
    'sword': ('diamond_sword', [{'function': 'specific_enchants', 'enchants': [
        {'id': 'sharpness', 'level': 3}, {'id': 'unbreaking', 'level': 2}]}]),
    'worn': ('iron_pickaxe', [{'function': 'set_damage', 'damage': 0.5}]),
    'named': ('stick', [{'function': 'set_name', 'name': 'Rod "of" power'}, {'function': 'set_lore', 'lore': ['old']}]),
    'filled': ('undyed_shulker_box', [{'function': 'fill_container', 'loot_table': 'loot_tables/hidden/plain.json'}]),
    'plain': ('diamond', []),
    'book': ('enchanted_book', [{'function': 'specific_enchants', 'enchants': [{'id': 'mending', 'level': 1}]}]),
    'helmet': ('diamond_helmet', [{'function': 'specific_enchants', 'enchants': [{'id': 'protection', 'level': 4}]}]),
}
KIT = [
    'loot replace entity HcKit slot.hotbar 0 loot "hidden/sword"',
    'loot replace entity HcKit slot.hotbar 1 loot "hidden/worn"',
    'loot replace entity HcKit slot.hotbar 2 loot "hidden/named"',
    'replaceitem entity HcKit slot.hotbar 3 stone 17',
    'replaceitem entity HcKit slot.hotbar 4 potion 1 5',
    'replaceitem entity HcKit slot.hotbar 5 ender_pearl 5',
    'loot replace entity HcKit slot.hotbar 6 loot "hidden/filled"',
    'loot replace entity HcKit slot.hotbar 7 loot "hidden/book"',
    'replaceitem entity HcKit slot.hotbar 8 red_wool 64',
    'replaceitem entity HcKit slot.inventory 11 oak_log 3',
    'replaceitem entity HcKit slot.inventory 26 dirt 1',
    'loot replace entity HcKit slot.armor.head 0 loot "hidden/helmet"',
    'replaceitem entity HcKit slot.armor.feet 0 iron_boots 1',
    'replaceitem entity HcKit slot.weapon.offhand 0 shield 1',
    'replaceitem entity HcFar slot.hotbar 0 gold_ingot 2',
]
SETUP = [
    'gamerule domobspawning false', 'gamerule dodaylightcycle false', 'kill @e[type=!player]',
    'tickingarea add 0 0 0 16 0 16 hidden true',
    'summon armor_stand Stand 6 -60 9', 'summon chest_minecart Cart 10 -60 10',
    'setblock 12 -60 12 stone', 'setblock 13 -60 12 water', 'setblock 14 -60 12 oak_fence',
    'setblock 15 -58 12 glass', 'setblock 12 -60 14 short_grass', 'setblock 13 -60 14 oak_leaves',
    'tp HcOp 2 -60 2 0 0', 'tp HcMember 3 -60 3 90 10', 'tp HcVisitor 4 -60 4 0 0', 'tp HcKit 5 -60 5 -45 0',
    'gamemode creative HcOp', 'effect @a resistance 9999 4 true',
]

INFO = 'codebuilder_actorinfo inventory '
# Typed by everybody.
EVERYBODY = [
    'codebuilder_actorinfo', 'codebuilder_actorinfo inventory', INFO + '@s', INFO + 'HcKit',
    'querytarget', 'querytarget @s', 'querytarget HcKit',
    'listd', 'gettopsolidblock', 'gettopsolidblock 12 -50 12',
    'agent', 'agent create', 'agent getposition',
    'clearrealmevents',
]
# Typed by the operator and on the console.
DETAILS = [
    'codebuilder_actorinfo bogus @s', INFO + 'HcFar', INFO + 'Nobody', INFO + '"Hc Nobody"', INFO + '@p', INFO + '@a',
    INFO + '@a[name=HcKit]', INFO + '@a[tag=none]', INFO + '@e[type=armor_stand]',
    INFO + '@e[type=chest_minecart]', INFO + '@e[r=100]', INFO + '@s more', 'CODEBUILDER_ACTORINFO INVENTORY HcFar',
    'querytarget HcFar', 'querytarget Nobody', 'querytarget @e[type=armor_stand]', 'querytarget @e[type=chest_minecart]', 'querytarget @a',
    'querytarget @a[tag=none]', 'querytarget @s more',
    'listd more', 'listd 1',
    'gettopsolidblock 12 -50', 'gettopsolidblock 13 -50 12', 'gettopsolidblock 14 -50 12', 'gettopsolidblock 15 -50 12',
    'gettopsolidblock 15 -59 12', 'gettopsolidblock 12 -50 14', 'gettopsolidblock 13 -50 14', 'gettopsolidblock 12 400 12',
    'gettopsolidblock 12 -64 12', 'gettopsolidblock 12 -65 12', 'gettopsolidblock 12 -400 12', 'gettopsolidblock 12 -60 12',
    'gettopsolidblock ~ ~ ~', 'gettopsolidblock ^ ^ ^3', 'gettopsolidblock 12.7 -50.2 12.3', 'gettopsolidblock 100000 -50 0',
    'gettopsolidblock 12 -50 12 more', 'gettopsolidblock a b c',
    'agent move forward', 'agent turn left', 'agent attack forward', 'agent destroy forward', 'agent drop 1 1 forward',
    'agent dropall forward', 'agent inspect forward', 'agent inspectdata forward', 'agent detect forward',
    'agent detectredstone forward', 'agent transfer 1 1 2', 'agent tp 3 -60 3', 'agent tp', 'agent collect all',
    'agent collect stone', 'agent till forward', 'agent place 1 forward', 'agent setitem 1 stone 1 0',
    'agent getitemcount 1', 'agent getitemspace 1', 'agent getitemdetail 1', 'agent interact forward', 'agent bogus',
    'clearrealmevents more',
]
EXECUTE = [f'execute as {who} at @s run {line}' for who, line in [
    ('HcKit', INFO + '@s'), ('HcKit', 'querytarget @s'), ('HcOp', INFO + 'HcFar'), ('HcOp', 'querytarget HcFar'),
    ('HcKit', 'listd'), ('HcKit', 'gettopsolidblock ~ ~10 ~'), ('HcKit', 'agent create'), ('HcKit', 'clearrealmevents')]]
# Two of them want an actor to be their context, which only the console may lend them.
AS_ACTOR = [f'execute as {who} at @s run {line}' for who, line in [
    *(('HcKit', line) for line in DETAILS if line.startswith('gettopsolidblock')),
    ('@e[type=armor_stand]', 'gettopsolidblock ~ ~5 ~'), ('@e[type=armor_stand]', 'gettopsolidblock ~ ~ ~'), ('HcFar', 'gettopsolidblock ~ ~ ~'),
    ('@e[type=armor_stand]', 'listd'), ('@e[type=armor_stand]', 'clearrealmevents'),
    ('@e[type=armor_stand]', 'agent create'), ('HcKit', 'agent getposition'),
    *(('HcKit', line) for line in DETAILS if line.startswith('agent')),
    ('HcKit', 'agent getitemcount 99'), ('HcMember', 'agent create')]]
# What counts as solid, a column of its own for each block: standing on the ground with the block
# itself as the start (found: it is passed through), and alone over the void with the start above it
# (found: it is what is looked for).
TOP_BLOCKS = [
    'air', 'stone', 'water', 'flowing_water', 'lava', 'short_grass', 'oak_leaves', 'oak_fence', 'glass', 'snow_layer', 'stone_block_slab', 'oak_slab',
    'torch', 'white_carpet', 'web', 'ladder', 'standing_sign', 'barrier', 'structure_void', 'light_block_0', 'oak_stairs', 'chest', 'cactus',
    'poppy', 'stone_button', 'stone_pressure_plate', 'rail', 'redstone_wire', 'iron_bars', 'soul_sand', 'farmland', 'bed', 'fire',
    'waterlily', 'ice', 'slime', 'honey_block', 'portal', 'end_portal', 'sculk_vein', 'powder_snow', 'scaffolding', 'bamboo',
    'trapdoor', 'wooden_door', 'fence_gate', 'lantern', 'candle', 'azalea', 'big_dripleaf', 'moss_carpet', 'cobblestone_wall']
TOP = [line for n, block in enumerate(TOP_BLOCKS) for x, z in [(1 + n % 8 * 2, 17 + n // 8 * 2)] for line in (
    f'!setblock {x} -60 {z} {block}', f'execute as HcKit at @s run gettopsolidblock {x} -60 {z}',
    f'!fill {x + 16} -64 {z} {x + 16} -60 {z} air', f'!setblock {x + 16} -62 {z} {block}',
    f'execute as HcKit at @s run gettopsolidblock {x + 16} -50 {z}')] + [
    '!setblock 20 -58 2 stone', *(f'execute as HcKit at @s run gettopsolidblock 20 {y} 2' for y in (-57, -58, -59, -60, -61, 319, 320, 1000000)),
    '!setblock 20 -60 4 stone', '!setblock 20 -59 4 stone', '!setblock 20 -58 4 stone',
    *(f'execute as HcKit at @s run gettopsolidblock 20 {y} 4' for y in (-57, -58, -59, -60))]
SHORT = [INFO + 'HcKit', 'querytarget HcKit', 'listd', 'gettopsolidblock 12 -50 12', 'agent create', 'clearrealmevents',
         'list', 'testfor HcKit']


def name_probes() -> list[str]:
    known = json.loads(COMMANDS.read_text(encoding='utf-8'))
    values = {enum['name']: enum['values'] for enum in known['enums']}
    advertised = {name for command in known['commands']
                  for name in [command['name'], *values.get(command['aliases'] or '', [])]}
    return sorted(set(CANDIDATES + HIDDEN) - advertised)


# A session: its name, the server's properties, and what is typed: (state, who, lines).
def sessions() -> list[dict]:
    typed_by_all = [('cheats', who, EVERYBODY) for who in ['HcOp', 'HcMember', 'HcVisitor', '!console']]
    quiet = 'feedback off'
    return [
        {'name': 'cheats', 'properties': {}, 'steps': [
            *typed_by_all,
            ('cheats', 'HcOp', DETAILS), ('cheats', '!console', DETAILS),
            ('cheats', '!console', AS_ACTOR),
            ('cheats', 'HcOp', EXECUTE), ('cheats', 'HcMember', EXECUTE), ('cheats', 'HcVisitor', EXECUTE), ('cheats', '!console', EXECUTE),
            ('', '!setup', ['gamerule commandblockoutput false', 'gamerule sendcommandfeedback false']),
            *((quiet, who, SHORT) for who in ['HcOp', 'HcMember', '!console']),
        ]},
        {'name': 'no-cheats', 'properties': {'allow_cheats': 'false'}, 'steps': [
            ('no cheats', who, SHORT) for who in ['HcOp', 'HcMember', 'HcVisitor', '!console']]},
        {'name': 'names', 'properties': {}, 'steps': [
            ('names', '!console', name_probes()), ('names', 'HcOp', name_probes()), ('names', 'HcMember', name_probes()),
            ('names', 'HcOp', [f'help {name}' for name in HIDDEN])]},
        {'name': 'top', 'properties': {}, 'steps': [('top', '!console', TOP)]},
        {'name': 'selectors', 'properties': {}, 'steps': [
            ('selectors', who, ['tell HcKit hi', 'tell @s hi', 'tell @a[r=5] hi', 'tell @p hi', 'w @a[name=HcKit] hi', 'tell HcKit hi @a', 'tell @a[bogus] hi'])
            for who in ['HcMember', 'HcVisitor', 'HcOp']]},
        {'name': 'origins', 'properties': {}, 'steps': [], 'origins': True},
    ]


# What a request can say about itself: the origin's type and player id (`{me.raw}`: the sender's
# own, an operator's, none), and whether it is internal.
ORIGINS = [('automationplayer', 'own', False), ('automationplayer', 'operator', False), ('automationplayer', 'none', False),
           ('player', 'operator', False), ('player', 'own', True)]


def request_line(line: str, origin: str, player: str, internal: bool, operator: int) -> str:
    """A `!packet` line of `bds-extractor` with this `CommandRequest`."""
    def text(value: str) -> bytes:
        data = value.encode()
        return bytes([len(data)]) + data

    ids = {'own': '{me.raw}', 'operator': struct.pack('<q', operator).hex(), 'none': bytes(8).hex()}
    head = b'\x4d' + text('/' + line) + text(origin) + uuid.UUID(int=7).bytes + text('')
    return '!packet ' + head.hex() + ids[player] + (bytes([internal]) + text('latest')).hex()


def ask_origins(bds, con, out: Path, clients: Path) -> list[dict]:
    """A member and an operator send the short list under each of ORIGINS."""
    record = ' '.join(record['text'] for record in con.records('querytarget HcOp'))
    operator = int(re.search(r'"id" : (-?\d+)', record)[1])
    asked = [(line, *origin) for origin in ORIGINS for line in SHORT]
    script = out / 'origins.txt'
    script.write_text('\n'.join(['!wait 2500', *(request_line(*one, operator) for one in asked)]) + '\n', encoding='utf-8')
    cases = []
    for n, name in enumerate(['HcAsker', 'HcAskingOp']):
        with (out / f'{name}.log').open('w', encoding='utf-8') as log:
            process = subprocess.Popen(
                [str(clients / 'bds-extractor.exe'), '--addr', bds_runtime.ADDR, '--name', name, '--timeout', '60', '--capture-dir', str(out / name),
                 '--commands', str(script), '--command-wait', '120', '--uuid', IDENTITY.format(16 + n)], cwd=REPO, stdout=log, stderr=subprocess.STDOUT)
        bds.wait_for(rf'Player Spawned: {name} ', 60)
        if n:
            con.records(f'op {name}')
        process.wait(timeout=60)
        at, answers = -1, [None] * len(asked)
        for path in (out / name).rglob('packets.jsonl'):
            for packet in map(json.loads, path.read_text(encoding='utf-8').splitlines()):
                kind = packet['name'].removesuffix('Packet')
                at += kind == 'CommandRequest'
                if kind == 'CommandOutput' and at >= 0:
                    answers[at] = command_output(bytes.fromhex(packet['hex']))
        if at + 1 != len(asked):
            raise RuntimeError(f'{name} sent {at + 1} of {len(asked)} requests')
        cases += [{'state': f'origin {origin}, id {player}' + (', internal' if internal else ''), 'who': name, 'line': line, 'answer': answer}
                  for (line, origin, player, internal), answer in zip(asked, answers)]
    return cases


class Reader:
    """The fields of a packet the harness recorded (little endian, varint lengths)."""

    def __init__(self, data: bytes):
        self.data, self.at = data, 0
        self.varint()

    def take(self, count: int) -> bytes:
        if self.at + count > len(self.data):
            raise ValueError('the packet is shorter than its fields')
        self.at += count
        return self.data[self.at - count:self.at]

    def varint(self) -> int:
        value = shift = 0
        while True:
            byte = self.take(1)[0]
            value |= (byte & 0x7F) << shift
            shift += 7
            if byte < 0x80:
                return value

    def text(self) -> str:
        return self.take(self.varint()).decode('utf-8', 'replace')

    def flag(self) -> bool:
        return self.take(1) != b'\0'


def command_output(data: bytes) -> dict:
    read = Reader(data)
    origin = {'type': read.text(), 'uuid': str(uuid.UUID(bytes=read.take(16))), 'request': read.text(),
              'player': struct.unpack('<q', read.take(8))[0]}
    kind, count = read.text(), struct.unpack('<I', read.take(4))[0]
    messages = []
    for _ in range(read.varint()):
        key, success = read.text(), read.flag()
        messages.append({'key': key, 'success': success, 'params': [read.text() for _ in range(read.varint())]})
    data_set = read.text() if read.flag() else None
    if read.at != len(read.data):
        raise ValueError('the packet is longer than its fields')
    return {'origin': origin, 'type': kind, 'count': count, 'messages': messages, 'data': data_set}


class Players:
    """The scripted clients; what each was sent, read as it is recorded."""

    def __init__(self, clients: Path, out: Path):
        self.files, self.processes = {}, []
        for n, name in enumerate(PLAYERS):
            with (out / f'{name}.log').open('w', encoding='utf-8') as log:
                self.processes.append(subprocess.Popen(
                    [str(clients / 'bds-sweep-client.exe'), '--addr', bds_runtime.ADDR, '--name', name, '--capture-dir', str(out / name),
                     '--uuid', IDENTITY.format(n), '--from', f'127.0.0.{n + 2}'], cwd=REPO, stdout=log, stderr=subprocess.STDOUT))
            self.files[name] = out / name / 'packets.jsonl'
            time.sleep(0.5)
        self.offsets = dict.fromkeys(PLAYERS, 0)

    def new(self, name: str) -> list[dict]:
        """The packets recorded since the last call (whole lines only)."""
        path = self.files[name]
        if not path.exists():
            return []
        with path.open('rb') as file:
            file.seek(self.offsets[name])
            data = file.read()
        data = data[:data.rfind(b'\n') + 1]
        self.offsets[name] += len(data)
        return [json.loads(line) for line in data.splitlines()]

    def close(self) -> None:
        for process in self.processes:
            process.terminate()
        for process in self.processes:
            process.wait(timeout=20)


def named(packet: dict, *names: str) -> bool:
    return packet['dir'] == 's2c' and packet['name'].removesuffix('Packet') in names


def ask(bds, con, players: Players, who: str, line: str) -> dict:
    for name in PLAYERS:
        players.new(name)
    if who == '!console':
        case = {'console': con.records(line)}
        time.sleep(0.05)
    else:
        words = json.dumps({'rawtext': [{'text': f'bds-sweep:command /{line} ;'}]})
        con.records(f'tellraw {who} {words}')
        deadline, case = time.monotonic() + 4, {}
        while not case and time.monotonic() < deadline:
            time.sleep(0.05)
            for packet in players.new(who):
                if named(packet, 'CommandOutput'):
                    case = {'answer': command_output(bytes.fromhex(packet['hex']))}
        if not case:
            case = {'answer': None}
        time.sleep(0.05)
    seen = {}
    for name in PLAYERS:
        texts = [packet['hex'] for packet in players.new(name) if named(packet, 'Text', 'CommandOutput')]
        texts = [re.sub(r'[^\x20-\x7e]+', ' ', bytes.fromhex(text).decode('utf-8', 'replace')).strip() for text in texts]
        texts = [text for text in texts if 'bds-sweep:' not in text]
        if texts and name != who:
            seen[name] = texts
    return {**case, **({'seen': seen} if seen else {}), **({'exited': True} if bds.process.poll() is not None else {})}


def install(world: Path) -> None:
    """The loot tables of the kit, as a behaviour pack of the world."""
    pack = world / 'behavior_packs' / 'hidden'
    (pack / 'loot_tables' / 'hidden').mkdir(parents=True)
    for name, (item, functions) in LOOT.items():
        table = {'pools': [{'rolls': 1, 'entries': [
            {'type': 'item', 'name': f'minecraft:{item}', 'weight': 1, 'functions': functions}]}]}
        (pack / 'loot_tables' / 'hidden' / f'{name}.json').write_text(json.dumps(table), encoding='utf-8')
    ids = [str(uuid.uuid5(uuid.NAMESPACE_URL, f'hidden-commands-{part}')) for part in ('pack', 'data')]
    (pack / 'manifest.json').write_text(json.dumps({
        'format_version': 2,
        'header': {'name': 'hidden', 'description': 'probe', 'uuid': ids[0], 'version': [1, 0, 0], 'min_engine_version': [1, 21, 0]},
        'modules': [{'type': 'data', 'uuid': ids[1], 'version': [1, 0, 0]}]}), encoding='utf-8')
    (world / 'world_behavior_packs.json').write_text(json.dumps([{'pack_id': ids[0], 'version': [1, 0, 0]}]), encoding='utf-8')


def play(session: dict, out: Path, clients: Path) -> dict:
    out.mkdir(parents=True, exist_ok=True)
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    shutil.rmtree(world, ignore_errors=True)
    install(world)
    cases, setup = [], []
    try:
        with level_data.start(LEVEL, out / 'bds.log', default_player_permission_level='member', max_players=8,
                              gamemode='survival', **session['properties']) as bds:
            con = level_data.Console(bds)
            players = Players(clients, out)
            try:
                for name in PLAYERS:
                    bds.wait_for(rf'Player Spawned: {name} ', 60)
                for line in ['op HcOp', 'permission set HcVisitor visitor', *SETUP, *KIT,
                             'execute in nether run tp HcFar 100 70 -50 30 5']:
                    setup.append([line, con.records(line)])
                time.sleep(3)
                block = None
                for state, who, lines in session['steps']:
                    for line in lines:
                        if who == '!setup' or line.startswith('!'):
                            line = line.removeprefix('!')
                            block = line.split()[4] if line.startswith('setblock') else block
                            setup.append([line, con.records(line)])
                            continue
                        cases.append({'state': state, **({'block': block} if state == 'top' and block else {}), 'who': who.strip('!'), 'line': line, **ask(bds, con, players, who, line)})
                        time.sleep(0 if who == '!console' else SETTLE_S)
                if session.get('origins'):
                    cases += ask_origins(bds, con, out, clients)
            finally:
                players.close()
    finally:
        (out / 'cases.json').write_text(json.dumps({'setup': setup, 'cases': cases}, indent=1) + '\n', encoding='utf-8')
        shutil.rmtree(world, ignore_errors=True)
    return {'cases': len(cases)}


RANDOM = {'activeSessionId': '<uuid>', 'clientId': 'raknet:<number>', 'color': '<colour>', 'deviceSessionId': '<uuid>',
          'globalMultiplayerCorrelationId': '<raknet><id>', 'randomId': '<number>'}


def settled(value):
    """`value` without what every world draws anew: ids, and the order players are listed in."""
    if isinstance(value, dict):
        return {key: settled(inner) for key, inner in value.items() if key not in ('origin', 'seen')}
    if isinstance(value, list):
        return [settled(inner) for inner in value]
    if not isinstance(value, str):
        return value
    value = re.sub(r'"id":-\d+', '"id":-1', value)
    value = re.sub(r'-42949\d{5}\b', '<id>', value)
    for key, kind in RANDOM.items():
        value = re.sub(rf'"{key}":("[^"]*"|\d+)', f'"{key}":' + ('0' if key == 'randomId' else json.dumps(kind)), value)
    if (match := re.search(r'"result":\[(.*)\]', value)):
        value = value.replace(match[1], ','.join(sorted(re.findall(r'\{[^{}]*\}', match[1]), key=lambda one: json.loads(one)['name'])))
    return re.sub(r'\bHc\w+(, Hc\w+)+', lambda names: ', '.join(sorted(names[0].split(', '))), value)


def fixture(first: Path, second: Path) -> None:
    kept, differ = [], []
    for session in sessions():
        runs = [json.loads((out / session['name'] / 'cases.json').read_text(encoding='utf-8'))['cases'] for out in (first, second)]
        if [(c['who'], c['line']) for c in runs[0]] != [(c['who'], c['line']) for c in runs[1]]:
            raise RuntimeError(f'the runs asked different questions in {session["name"]}')
        for one, two in zip(*map(settled, runs)):
            (kept if one == two else differ).append(one)
            if one != two:
                print('differs:', json.dumps(one), json.dumps(two), sep='\n  ')
    names = [case for case in kept if case['state'] == 'names' and not case['line'].startswith('help ')]
    unknown = {who: sorted(case['line'] for case in names if case['who'] == who and 'nknown' in json.dumps(case)) for who in ('HcOp', 'console')}
    if unknown['HcOp'] != unknown['console']:
        raise RuntimeError('a name exists for the console only')
    out = []
    for case in kept:
        if case['state'] == 'names' and case['line'] in unknown['HcOp']:
            continue
        lines = [record['level'][0] + ' ' + record['text'] for record in case.pop('console')] if 'console' in case else None
        out.append({**case, **({} if lines is None else {'console': lines})})
    data = {'source': f'BDS {bds_runtime.EXPECTED_VERSION}, fresh flat worlds of plain BDS; what two runs answered alike. '
                      'who: HcOp an operator, HcMember and HcAsker members, HcVisitor a visitor, HcAskingOp an operator',
            'generator': 'tools/bds-sweep/hidden_commands.py', 'differed': len(differ), 'unknown': unknown['HcOp'], 'cases': out}
    head = {key: value for key, value in data.items() if key != 'cases'}
    FIXTURE.write_text(json.dumps(head, indent=1)[:-2] + ',\n "cases": [\n' + ',\n'.join('  ' + json.dumps(case) for case in out) + '\n ]\n}\n',
                       encoding='utf-8', newline='\n')
    print(len(out), 'cases,', len(differ), 'differ ->', FIXTURE, FIXTURE.stat().st_size, 'bytes')


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('step', choices=['run', 'fixture'])
    parser.add_argument('out', type=Path, nargs='+')
    parser.add_argument('--client-dir', type=Path, default=Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'debug')))
    parser.add_argument('--only', help='one session')
    args = parser.parse_args()
    if args.step == 'fixture':
        fixture(*args.out)
        return 0
    for session in sessions():
        if args.only in (None, session['name']):
            print(session['name'], play(session, args.out[0].resolve() / session['name'], args.client_dir.resolve()))
    return 0


if __name__ == '__main__':
    sys.exit(main())
