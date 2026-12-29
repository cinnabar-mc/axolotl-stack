"""The warden and the shrieker on BDS (session B2): plays `technical/scenarios/warden.js` and `shrieker.js` below normal priority.

    python tools/bds-sweep/warden_probe.py play warden SET [--anger] [--quiet]
    python tools/bds-sweep/warden_probe.py read RUN.json
    python tools/bds-sweep/warden_probe.py table

`--anger` lets the warden's heart beat once in as many seconds as it has points of anger, by a copy of its definition in the
probe's pack: `HEARTBEAT_INTERVAL_TICKS` then tells its anger exactly. `--quiet` takes its stroll and its sniffing out of that copy.
`table` writes `measured/mobs/warden.json` and `shrieker.json` out of every run that was read. `read` adds what each player was told to the rounds of a run (`wire`), by the mark of the tick before it.
"""

from __future__ import annotations

import ast
import ctypes
import hashlib
import json
import os
import re
import struct
import sys
import time
from ctypes import wintypes
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import summarize  # noqa: E402
import technical  # noqa: E402

BELOW_NORMAL = 0x4000
PROCESS_SET_INFORMATION = 0x0200
DEFINITION = technical.REPO / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities/warden.json'


def altered(anger: bool, quiet: bool) -> str:
    body = json.loads(DEFINITION.read_text(encoding='utf-8'))
    parts = body['minecraft:entity']['components']
    if anger:
        parts['minecraft:heartbeat']['interval'] = 'query.anger_level'
    if quiet:
        del parts['minecraft:behavior.sniff'], parts['minecraft:behavior.random_stroll']
    return json.dumps(body)


def lower_priority() -> None:
    """What this process starts runs no higher than it does."""
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.SetPriorityClass.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.SetPriorityClass.restype = wintypes.BOOL
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.CloseHandle.restype = wintypes.BOOL
    own = kernel.OpenProcess(PROCESS_SET_INFORMATION, False, os.getpid())
    if not own:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        if not kernel.SetPriorityClass(own, BELOW_NORMAL):
            raise ctypes.WinError(ctypes.get_last_error())
    finally:
        closed = kernel.CloseHandle(own)
    if not closed:
        raise ctypes.WinError(ctypes.get_last_error())


def play(group: str, which: str, anger: bool, quiet: bool) -> Path:
    lower_priority()
    os.environ['SET'] = which
    if anger or quiet:
        plain = technical.install

        def install(world: Path, plan: Path, more: dict) -> None:
            plain(world, plan, more)
            folder = world / 'behavior_packs/technical/entities'
            folder.mkdir()
            (folder / 'warden.json').write_text(altered(anger, quiet), encoding='utf-8')
            manifest = folder.parent / 'manifest.json'
            body = json.loads(manifest.read_text(encoding='utf-8'))
            body['modules'].append({'type': 'data', 'uuid': '0b0f5a4e-3c1c-4e0e-9a53-6d6a3a1f0b2c', 'version': [1, 0, 0]})
            manifest.write_text(json.dumps(body), encoding='utf-8')
        technical.install = install
    # A server of another slot that is just ending has no path to tell it by, and counts as one of this slot.
    for _ in range(30):
        if not technical.bds_runtime.bds_processes():
            break
        time.sleep(2)
    label = f'{group}-{which}' + ('-anger' if anger else '') + ('-quiet' if quiet else '')
    return technical.play(group, 1500, label=label)


FLAGS = {'ROARING': 84, 'EMERGING': 104, 'SNIFFING': 105, 'DIGGING': 106, 'SONIC_BOOM': 107}
HEARTBEAT = 125
NUMBER = r'(-?[\d.]+(?:e-?\d+)?)'
AT = rf'position: Vec3 {{ x: {NUMBER}, y: {NUMBER}, z: {NUMBER} }}'


def floats(text: str) -> list[float]:
    """The three numbers `x`, `y`, `z` of a level event whose body is only a place; otherwise nothing."""
    body = ast.literal_eval(text[text.index('b"'):text.rindex('"') + 1])
    match = re.fullmatch(rb'\x05\x01x(.{4})\x05\x01y(.{4})\x05\x01z(.{4})\0', body, re.S)
    return [struct.unpack('<f', part)[0] for part in match.groups()] if match else []


def told(run: Path, player: str, rounds: list[dict], origin: list[int]) -> None:
    """Adds `wire` to the rounds of one player: `[tick, what, value]` of what BDS sent it from the first tick of the round on."""
    out = [[] for _ in rounds]
    tick, own, runtime, unique, flags, beats = -1, None, {}, {}, {}, {}
    done = technical.subprocess.run([str(technical.CLIENT.with_name('bds-sweep-dump.exe')), str(run.with_suffix('') / player / 'packets.jsonl'), '--dir', 's2c',
                                     '--name', 'Text,StartGame,AddActor,SetActorData,LevelSoundEvent,ActorEvent,LevelEvent,LevelEventGeneric,SpawnParticleEffect,'
                                     'SetActorMotion,MobEffect,PlaySound'], capture_output=True, check=True)
    for line in done.stdout.decode('utf-8', 'replace').splitlines():
        name = line.split(' ', 4)[3].removesuffix('Packet')
        if name == 'Text':
            if mark := re.search(r'bds-sweep:mark T (\d+)', line):
                tick = int(mark[1])
            continue
        actor = re.search(r'actor_runtime_id: (\d+)', line)
        actor = actor and actor[1]
        if name == 'StartGame':
            own = actor
            continue
        found = []
        if name == 'AddActor':
            runtime[actor] = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1]
            unique[actor] = re.search(r'actor_unique_id: (-?\d+)', line)[1]
        if name in ('AddActor', 'SetActorData') and runtime.get(actor) == 'warden':
            for key, low in ((0, 0), (92, 64)):
                if value := re.search(rf'id: {key}, payload: \w+\(\w+ {{ type_: \w+, value: (-?\d+)', line):
                    for flag, bit in FLAGS.items():
                        if low <= bit < low + 64:
                            shown = bool(int(value[1]) >> (bit - low) & 1)
                            if flags.get((actor, flag), False) != shown:
                                found.append([flag, shown])
                            flags[actor, flag] = shown
            if value := re.search(rf'id: {HEARTBEAT}, payload: \w+\(\w+ {{ type_: \w+, value: (-?\d+)', line):
                if beats.get(actor) != int(value[1]):
                    found.append(['beats every', int(value[1])])
                beats[actor] = int(value[1])
        elif name in ('LevelSoundEvent', 'SpawnParticleEffect', 'LevelEvent', 'PlaySound'):
            what = re.search(r'(?:sound_event|effect_name|event_id|sound_name|name): "?([^",]+)"?', line)
            at = re.search(AT, line)
            at = at and [round(float(v) - o - half, 2) for v, o, half in zip(at.groups(), origin, (0.5, 0, 0.5))]
            # Everybody hears the sounds of all eight places.
            if at is None or max(abs(at[0]), abs(at[2])) < 48:
                found.append([f'{name} {what[1]}', at])
        elif name == 'LevelEventGeneric' and 'event_id: 9801' not in line:
            what = re.search(r'event_id: (\d+), \w+: (.*) }\)$', line)
            values = floats(what[2])
            if len(values) == 3 and max(abs(values[0] - origin[0]), abs(values[2] - origin[2])) >= 48:
                continue
            found.append([f'LevelEventGeneric {what[1]}', [round(v - o - half, 2) for v, o, half in zip(values, origin, (0.5, 0, 0.5))] if len(values) == 3 else what[2][:400]])
        elif name == 'ActorEvent':
            who = 'the player' if actor == own else runtime.get(actor, '?')
            if who in ('the player', 'warden'):
                found.append([f'ActorEvent {who}', re.search(r'event_id: (\w+)', line)[1]])
        elif name == 'SetActorMotion' and actor == own:
            found.append(['the player is pushed', [float(v) for v in re.search(rf'motion: Vec3 {{ x: {NUMBER}, y: {NUMBER}, z: {NUMBER} }}', line).groups()]])
        elif name == 'MobEffect' and actor == own:
            found.append(['MobEffect', [re.search(r'event_id: (\w+)', line)[1], *(int(re.search(rf'{key}: (-?\d+)', line)[1]) for key in ('effect_id', 'effect_amplifier', 'effect_duration_ticks'))]])
        for rows, round_ in zip(out, rounds):
            if round_['began'] - 1 <= tick < round_['began'] + round_['ticks']:
                # A warden of the next place that came this way tells nothing of this round's.
                if runtime.get(actor) == 'warden' and round_.get('id') not in (None, unique[actor]):
                    continue
                rows += [[tick - round_['began'], *row] for row in found]
    for rows, round_ in zip(out, rounds):
        round_['wire'] = rows


def read(run: Path) -> dict:
    """Round by name: what the script saw and what the client was told."""
    rounds = {}
    for key, case in json.loads(run.read_text(encoding='utf-8')).items():
        if ' ' not in key or not key.split()[1].isdigit():
            continue
        i = int(key.split()[1])
        own = [value | {'name': name} for _, name, value in case['rows'] if isinstance(value, dict) and 'began' in value]
        told(run, ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))][i], own, [8 + 96 * (i % 4), -60, 8 + 96 * (i // 4)])
        for round_ in own:
            name = round_.pop('name')
            while name in rounds:
                name += ' again'
            rounds[name] = round_
    return rounds



# Sounds that tell nothing here, or belong to the scene.
QUIET = ('step', 'land', 'spawn', 'fall', 'fall.big', 'armor', 'hit', 'attack.nodamage')


def compact(round_: dict, anger: bool) -> dict:
    """A round for the table; empty things are left out."""
    out: dict = {'anger': [], 'beats': [], 'flags': [], 'sounds': [], 'hears': [], 'pushes': [], 'boom': [], 'effects': []}
    before = 0
    for tick, what, value in round_['wire']:
        if what == 'beats every' and anger:
            # Its first one is not its anger's; what it forgets, a point every 20 ticks, is left out.
            level = 0 if tick <= 0 and value == 20 else round(value / 20, 2)
            if level > before:
                out['anger'].append([tick, level])
            before = level
        elif what == 'beats every':
            out['beats'].append([tick, value])
        elif what in FLAGS:
            out['flags'].append([tick, what, value])
        elif what == 'ActorEvent warden' and value == 'VibrationDetected':
            out['hears'].append(tick)
        elif what == 'the player is pushed':
            out['pushes'].append([tick, *(round(v, 5) for v in value)])
        elif what == 'LevelEventGeneric 2039':
            out['boom'].append([tick, *value])
        elif what == 'MobEffect' and value[1] == 30:
            out['effects'].append([tick, value[0], value[3]])
        elif what.startswith('LevelSoundEvent ') and (name := what.split(' ', 1)[1]) not in QUIET:
            out['sounds'].append([tick, name, *value])
    out['hurts'] = [[tick, *value[0][:2]] for tick, what, *value in round_['told'] if what == 'hurts the player']
    out['cow'] = [[tick, *value[0][:2]] for tick, what, *value in round_['told'] if what == 'hurts the cow']
    out['hurt'] = [[tick, *value[0]] for tick, what, *value in round_['told'] if what == 'is hurt']
    out['gone'] = [tick for tick, what, *_ in round_['told'] if what == 'gone']
    out['shrieks'] = [[tick, value[0]] for tick, what, *value in round_['told'] if what == 'shrieks']
    out['wardens'] = [[tick, *value[0]] for tick, what, *value in round_['told'] if what == 'a warden']
    out['path'] = [row for row in round_.get('path', []) if row[0] % 20 == 0]
    return {'ticks': round_['ticks'], **{key: value for key, value in out.items() if value}}


def tables() -> None:
    folder = technical.bds_runtime.RUNTIME / 'captures/technical'
    for group, what in (('warden', 'a warden in front of a survival player on a flat floor, a round a scene (technical/scenarios/warden.py names them)'),
                        ('shrieker', 'a sculk shrieker a survival player steps on (technical/scenarios/shrieker.py)')):
        sets: dict = {}
        runs = sorted(folder.glob(f'{group}-*Z.rounds.json'))
        for run in runs:
            name = re.sub(r'-\d{8}T\d{6}Z.*', '', run.name).removeprefix(f'{group}-')
            rounds = json.loads(run.read_text(encoding='utf-8'))
            for key, round_ in rounds.items():
                # The first session of `edges` named places by what /tp was told: it rounds half a block up.
                key = re.sub(r'at (\d+)\.5\b', lambda m: f'at {int(m[1]) + 1}.0', key).replace('aside 11.5', 'aside 12').replace('up 18.5', 'up 18')
                sets.setdefault(name, {}).setdefault(key, []).append(compact(round_, 'anger' in name))
        if group == 'warden' and (grudges := sorted(folder.glob('grudge-*Z.json'))):
            case = json.loads(grudges[-1].read_text(encoding='utf-8'))
            sets['grudge'] = {key: value['rows'] for key, value in case.items()}
            runs.append(grudges[-1])
        lines = [f'  {json.dumps(name)}: {{\n' + ',\n'.join(f'   {json.dumps(key)}: {json.dumps(value, separators=(",", ":"))}' for key, value in rounds.items()) + '\n  }'
                 for name, rounds in sets.items()]
        version = os.environ['BDS_VERSION']
        text = f'{{\n "bds_version": "{version}",\n "sets": {{\n' + ',\n'.join(lines) + '\n }\n}\n'
        path = summarize.MEASURED / f'mobs/{group}.json'
        path.write_bytes(text.encode())
        summarize.update_manifest(f'mob_{group}', {
            'source': 'bds_sweep', 'bds_version': version, 'harness': f'tools/bds-sweep (technical.py, warden_probe.py) at {summarize.harness_revision()}',
            'sweeps': [{'dir': run.name.split('.')[0], 'items': len(json.loads(run.read_text(encoding='utf-8')))} for run in runs],
            'files': [{'path': f'mobs/{group}.json', 'rows': sum(map(len, sets.values())), 'sha256': hashlib.sha256(text.encode()).hexdigest()}],
            'method': f'{what}: each set by round, once for every time it was played; ticks count from the first of the actor. Sets named `anger` had a warden '
                      'whose heart tells its anger, `quiet` one that neither strolls nor sniffs. `anger`: [tick, level] whenever it rose; `boom`: the places of event 2039; '
                      'places count from the middle of the actor\'s first block; `hurts` are told a tick late.'})
        print(path, len(text) // 1024, 'KB', {name: len(rounds) for name, rounds in sets.items()})


if __name__ == '__main__':
    action, *rest = sys.argv[1:]
    if action == 'play':
        file = play(rest[0], rest[1], '--anger' in rest, '--quiet' in rest)
        cases = json.loads(file.read_text(encoding='utf-8'))
        print(file, sum(len(case['rows']) for case in cases.values()), 'rows')
        for key, case in cases.items():
            for line in case.get('errors', [])[:4]:
                print('!', key, line[:300])
    elif action == 'table':
        tables()
    else:
        file = Path(rest[0])
        rounds = read(file)
        file.with_suffix('.rounds.json').write_text(json.dumps(rounds), encoding='utf-8')
        print(file.with_suffix('.rounds.json'), len(rounds), 'rounds')
