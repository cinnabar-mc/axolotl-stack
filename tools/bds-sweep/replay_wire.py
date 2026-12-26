"""Whether two versions answer a scripted player alike, packet by packet, for `replay.py`.

The recording of each run (`packets.jsonl`) is decoded by an extractor of its own protocol. A packet is compared by
what it says, without what differs from run to run: ids, places, times. Two runs of the old version say what is
steady; only that counts. Mobs that wandered in are left out: those of `FARM` the script does not name.

Left out as well is what every session of 1.26.71 has different, recorded once in
docs/research/changes-bds-1.26.71.md: `EVERYWHERE`, the empty slots at the end of a window, and the numbers of items
(they are compared by name).
"""

from __future__ import annotations

import collections
import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import saved_world  # noqa: E402

# Not an answer to the script: the world around it, the join, the client's own input.
NOISE = {f'{name}Packet' for name in (
    'LevelChunk SubChunk NetworkStackLatency SyncWorldClocks NetworkChunkPublisherUpdate MoveActorDelta MoveActorAbsolute '
    'SetActorMotion MotionPredictionHints MovePlayer CorrectPlayerMovePrediction LocatorBar PlayerLocation ServerStats '
    'AvailableCommands CraftingData CreativeContent ItemRegistry StartGame BiomeDefinitionList AvailableActorIdentifiers '
    'PlayerList JigsawStructureData VoxelShapes CurrentStructureFeature CameraAimAssistPresets CameraPresets TrimData '
    'ServerToClientHandshake NetworkSettings ResourcePackStack ResourcePacksInfo UnlockedRecipes SyncActorProperty '
    'GameRulesChanged LegacyTelemetryEvent').split()}
RUN = {'net_id_variant', 'net_id', 'raw_id', 'tick', 'inputtick', 'server_auth_tick', 'time', 'uuid', 'request_id', 'device_id',
       'actor_unique_id', 'entity_unique_id', 'actor_runtime_id', 'target_actor_id', 'sync_message_entity_unique_id',
       'position', 'rotation', 'velocity', 'pos', 'fire_at_position', 'player_id', 'target_player_raw_id'}
# Fields only one protocol has, and actor data every actor has different (the heartbeat's sound, flags 128 and up,
# two new ones) in 1.26.71.
EVERYWHERE = {'play_fab_id', 'passenger_block_data', 'hand', 'raw_message', 'swing_source', 'queue'}
ACTOR_DATA = {126, 139, 141, 142}
FARM = {f'minecraft:{name}' for name in (
    'armadillo bat bee camel chicken cow donkey fox frog goat horse llama mooshroom ocelot parrot pig rabbit sheep turtle wolf').split()}


def decode(extractor: Path, packets: Path) -> Path:
    out = packets.with_suffix('.decoded.jsonl')
    subprocess.run([str(extractor), '--decode', str(packets), '--output', str(out), '--log', 'error'], check=True)
    return out


def normal(value, items: dict[int, str], key: str = ''):
    if isinstance(value, dict):
        out = {k: normal(v, items, k) for k, v in sorted(value.items()) if k not in RUN and k not in EVERYWHERE}
        if 'stacksize' in value and 'id' in value:
            out['id'] = items.get(value['id'], value['id'])
        return out
    if isinstance(value, list):
        if value and isinstance(value[0], dict) and value[0].keys() >= {'id', 'payload'}:
            data = {entry['id']: next(iter(entry['payload'].values())).get('value') for entry in value}
            return {str(k): normal(v, items) for k, v in sorted(data.items()) if k not in ACTOR_DATA}
        out = [normal(entry, items, key) for entry in value]
        while key == 'slots' and out and out[-1].get('id') in (0, 'minecraft:air'):
            out.pop()
        return out
    if isinstance(value, float):
        return round(value, 2)
    # The names of enum values are ours, and written otherwise in each protocol crate.
    return value.lower() if isinstance(value, str) else value


def answers(decoded: Path, script: str) -> collections.Counter:
    """How often the server said what."""
    said: collections.Counter = collections.Counter()
    items: dict[int, str] = {}
    strangers = {kind for kind in FARM if not re.search(rf'\b{kind[10:]}\b', script)}
    wandered: set[int] = set()
    with decoded.open(encoding='utf-8') as lines:
        for line in lines:
            record = json.loads(line)
            packet, name = record['packet'], record['name']
            if name == 'ItemRegistryPacket':
                items = {item['item_id']: item['item_name'] for item in packet['item_data']}
            if record['dir'] != 's2c' or name in NOISE or not isinstance(packet, dict):
                continue
            target = packet.get('target_runtime_id')
            number = target.get('actor_runtime_id') if isinstance(target, dict) else None
            if name == 'AddActorPacket' and packet['actor_type'] in strangers:
                wandered.add(number)
            if number in wandered or packet.get('actor_identifier') in strangers:
                continue
            said[f'{name} {json.dumps(normal(packet, items), sort_keys=True)}'] += 1
    return said


# Console lines about the server itself, not answers.
STARTUP = re.compile(r'Version|Session ID|Build ID|Branch|Commit ID|Configuration|server\.properties|Level Name|Profiler|Game mode|'
                     r'Difficulty|Content logging|Opening level|Accepting clients|IPv[46]|Pack Stack|signaling|Server started|TELEMETRY|'
                     r'[Tt]elemetry|=====|Server stop|Stopping server|CDN config|Player (dis)?connected|Player Spawned|Starting Server|'
                     r'port|how_to\.html|without NetherNet|(?i:game ?time)|bds-sweep:mark|Running AutoCompaction|###|CREATING')


def console(log: Path) -> collections.Counter:
    """What the console answered, without the time of day."""
    said: collections.Counter = collections.Counter()
    for line in log.read_text(encoding='utf-8', errors='replace').splitlines():
        match = re.match(r'\[[^\]]* (INFO|WARN|ERROR)\] (.*\S)', line)
        if match and not STARTUP.search(match[2]):
            said[f'console {json.dumps({"text": match[2]})}'] += 1
    return said


def worlds(old: list[Path], new: list[Path]) -> list[str]:
    """Blocks that every old world has alike and every new one otherwise, counted by what became of them."""
    before, after = [saved_world.SavedWorld(path) for path in old], [saved_world.SavedWorld(path) for path in new]
    changed: collections.Counter = collections.Counter()
    for dimension in (0, 1, 2):
        columns = set.intersection(*(set(world.chunks(dimension)) for world in [*before, *after]))
        bottom = saved_world.FLOOR[dimension] >> 4
        for cx, cz in columns:
            for cy in range(bottom, bottom + (saved_world.HEIGHT[dimension] >> 4)):
                parts = [world.layers(dimension, cx, cz, cy) for world in [*before, *after]]
                if all(part == parts[0] for part in parts):
                    continue
                for index in range(4096):
                    blocks = [part[0][0][part[0][1][index]] if part else saved_world.AIR for part in parts]
                    was, now = blocks[:len(before)], blocks[len(before):]
                    if all(block == was[0] for block in was) and was[0] not in now:
                        name, then = was[0][0], now[0][0]
                        changed[(dimension, name, f'{then} with other states' if name == then else then)] += 1
    return [f'world, dimension {dimension}: {was} -> {now} ({times})' for (dimension, was, now), times in changed.most_common(15)]


def leaves(value, path: str = ''):
    if isinstance(value, dict):
        for key, entry in value.items():
            yield from leaves(entry, f'{path}.{key}')
    elif isinstance(value, list):
        for index, entry in enumerate(value):
            yield from leaves(entry, f'{path}[{index}]')
    else:
        yield path, json.dumps(value)


def compare(old: list[collections.Counter], new: list[collections.Counter]) -> tuple[str, list[str], int]:
    """`(result, what differs, steady answers)`. What every old run says and no new one does is a difference, and
    so is what every new run says and no old one did, once there are two. Anything else that differs may be luck."""
    steady, now_steady = set.intersection(*map(set, old)), set.intersection(*map(set, new))
    said, now_said = set().union(*old), set().union(*new)
    lost = sorted(steady - now_said)
    gained = sorted(now_steady - said)
    changes: collections.Counter = collections.Counter()
    for answer in lost:
        name, text = answer.split(' ', 1)
        before = dict(leaves(json.loads(text)))
        candidates = [(len(set(before.items()) ^ set(now.items())), other, now) for other in gained if other.startswith(name + ' ')
                      for now in [dict(leaves(json.loads(other.split(' ', 1)[1])))]]
        if not candidates:
            changes[f'{name}: no longer sent: {text[:160]}'] += 1
            continue
        _, other, now = min(candidates, key=lambda entry: entry[:2])
        for path in sorted(before.keys() | now.keys()):
            if before.get(path) != now.get(path):
                changes[f'{name}{path}: {before.get(path)} -> {now.get(path)}'] += 1
    unpaired = gained if len(new) > 1 and not lost else []
    for answer in unpaired:
        changes[f'only now: {answer[:200]}'] += 1
    if lost or unpaired:
        return 'differs', [f'{what} ({times})' if times > 1 else what for what, times in changes.most_common(25)], len(steady)
    loose = sorted(steady - now_steady) + gained
    if loose:
        return 'luck', [f'not in every run: {answer[:200]}' for answer in loose[:10]], len(steady)
    return 'same', [], len(steady)
