"""What BDS 1.26.51 shows on a player's screen about other players and bosses:
the fixtures of the locator bar and of the boss bar.

    python tools/bds-sweep/screen_fixture.py CAPTURES

CAPTURES holds the `bds-extractor` runs of `dimensions.py` (branch
`parity/measure-dimensions`): `pearl` and `stasis` (an observer and a player
that is moved apart, made a spectator, killed, sent up and leaves), `spawning` (five players
standing 118 to 1,100 blocks apart, one of which falls) and `end` (the ender
dragon's fight). Written, next to the tests that replay them:

- `server/game/testdata/bds-1.26.51-locator-bar.json`: per scene the viewer's
  and the other player's eye positions, step by step, and the
  `PlayerLocation` and `LocatorBar` packets (with their header) the viewer
  got for each step;
- `entity/mob/testdata/bds-1.26.51-boss-bar.json`: the `BossEvent` packets, the
  milliseconds between them, and where dragon and player were at beats that
  brought one and at beats that did not.
"""

from __future__ import annotations

import json
import math
import struct
import sys
from pathlib import Path

SRC = Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'src'
LOCATOR = SRC / 'server' / 'game' / 'testdata' / 'bds-1.26.51-locator-bar.json'
BOSS = SRC / 'entity' / 'mob' / 'testdata' / 'bds-1.26.51-boss-bar.json'
PEARL, SPAWNING = 'dimensions-pearl-20261225T044026Z', 'dimensions-spawning-20261225T050028Z'
STASIS = 'dimensions-stasis-20261225T043108Z'
# Feet to eyes, as BDS's 32-bit positions have it.
EYE = 1.62001
END, KILLED = 'dimensions-end-20261225T045651Z', 'dimensions-travellers-20261225T044417Z'


class Reader:
    """The few wire types the packets here are made of."""

    def __init__(self, packet: dict) -> None:
        self.data, self.at = bytes.fromhex(packet['hex']), 0
        self.varuint()

    def byte(self) -> int:
        self.at += 1
        return self.data[self.at - 1]

    def varuint(self) -> int:
        value = shift = 0
        while True:
            byte = self.byte()
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    def floats(self, count: int) -> list[float]:
        self.at += 4 * count
        return list(struct.unpack(f'<{count}f', self.data[self.at - 4 * count:self.at]))


def packets(captures: Path, run: str, session: str) -> list[dict]:
    with (captures / run / session / 'packets.jsonl').open(encoding='utf-8') as lines:
        return [json.loads(line) for line in lines]


def inputs(session: list[dict]) -> list[list[float]]:
    """The eye position of every `PlayerAuthInput`."""
    return [Reader(p).floats(5)[2:] for p in session if p['name'] == 'PlayerAuthInputPacket']


def told(session: list[dict], *seqs: int) -> list[str]:
    by_seq = {p['seq']: p for p in session}
    chosen = [by_seq[seq] for seq in seqs]
    assert all(p['name'] in ('PlayerLocationPacket', 'LocatorBarPacket') for p in chosen)
    return [p['hex'] for p in chosen]


def step(viewer: list[float], target: list[float] | None, packets: list[str] | None, state: str = 'alive') -> dict:
    return {'viewer': viewer, 'target': target, 'state': state, 'packets': packets}


def apart(captures: Path) -> list[dict]:
    seen = packets(captures, PEARL, 'BDSObserver')
    ground, above = -60 + EYE, 301 + EYE
    here, near, side, far = ([x, ground, z] for x, z in ((4.5, 4.5), (8.5, 8.5), (28.5, 8.5), (700.5, 8.5)))
    away = packets(captures, STASIS, 'BDSObserver')
    watch = [12.5, ground, 14.5]
    return [{
        'name': 'a first join, apart, spectator, dead',
        'steps': [
            step(here, [0.5, 32768 + EYE, 0.5], told(seen, 447, 448)),
            step(here, near, told(seen, 464)),
            step(here, [308.5, ground, 8.5], told(seen, 2226, 2227)),
            step(here, near, told(seen, 2435)),
            step(here, near, told(seen, 3282, 3283), 'spectator'),
            step(here, near, told(seen, 3731)),
            step(here, near, told(seen, 3881), 'dead'),
            step(here, side, told(seen, 3897)),
        ],
    }, {
        # The player was in the Nether between: its dot was last put at `side`.
        'name': 'far apart, above, gone and back',
        'steps': [
            step(here, side, None),
            step(here, far, told(seen, 6662, 6663)),
            step([720.5, ground, 8.5], far, told(seen, 6668)),
            step(here, far, told(seen, 7124)),
            step(here, near, told(seen, 7521)),
            step(here, [8.5, above, 8.5], told(seen, 8117, 8118)),
            step(here, None, told(seen, 8618)),
            step(here, [8.5, above, 8.5], told(seen, 8807, 8808)),
            step(here, near, told(seen, 8875)),
        ],
    }, {
        'name': 'a rejoin in sight, dead',
        'steps': [
            step(watch, side, told(away, 2337)),
            step(watch, side, told(away, 2915), 'dead'),
            step(watch, side, told(away, 2931)),
        ],
    }]


def falls(captures: Path) -> list[dict]:
    """The fall of one player from its tower, as the four others and, for its
    own bar, the falling player saw it. `None` packets: the recording starts
    in another dimension there, so the first state is not compared."""
    faller = packets(captures, SPAWNING, 'Crimson')
    path = [p for p in inputs(faller) if -114 < p[0] < -112.4 and 28 < p[1] < 90]
    stood, top = [-112.5, 27.689, -104.5], [-112.5, 88 + EYE, -104.5]
    start = next(i for i, p in enumerate(path) if abs(p[1] - top[1]) < 0.01)
    scenes = []
    for session, eye, until, seqs in (
            ('Basalt', [62.5, 96.62, 42.5], 1023, [(954, 955), 991, (1009, 1010), (1023, 1024)]),
            ('Wastes', [12.5, 64.62, -60.5], 4137, [(3948, 3949), (4109, 4110), (4137, 4138)]),
            ('SoulSand', [-72.5, 46.62, 40.5], 2208, [(2053, 2054), (2168, 2169), (2189, 2190), (2208, 2209)])):
        seen = packets(captures, SPAWNING, session)
        last = next(p for p in seen if p['seq'] == until)
        end = min(range(len(path)), key=lambda i: math.dist(path[i], location(last)))
        scenes.append({
            'name': f'a fall seen from {session}',
            'steps': [step(eye, stood, None)],
            'path': {'of': 'target', 'still': eye, 'points': [top, *path[start:end + 1]]},
            'packets': [h for seq in seqs for h in told(seen, *(seq if isinstance(seq, tuple) else (seq,)))],
        })
    basalt = [62.5, 96.62, 42.5]
    scenes.append({
        'name': 'the bar of the player that falls',
        'steps': [step(stood, basalt, None)],
        'path': {'of': 'viewer', 'still': basalt, 'points': [top, *path[start:end + 1]]},
        'packets': told(faller, 6070, 6214),
    })
    return scenes


def location(packet: dict) -> list[float]:
    """The coordinates a `PlayerLocation` ends with."""
    return list(struct.unpack('<3f', bytes.fromhex(packet['hex'])[-12:]))


def boss_bar(captures: Path) -> dict:
    """Beats of the dragon's bar. Its place is the last `AddActor` or
    `MoveActorDelta` before the beat, the player's its last input."""
    session = packets(captures, END, 'BDSSweep')
    dragon, place, eye = None, [0.0] * 3, None
    track: list[tuple[int, list[float], list[float]]] = []
    sent: list[int] = []
    for packet in session:
        name = packet['name']
        reader = Reader(packet)
        if name == 'AddActorPacket':
            reader.varuint()
            runtime_id = reader.varuint()
            length = reader.varuint()
            if reader.data[reader.at:reader.at + length] == b'minecraft:ender_dragon':
                reader.at += length
                dragon, place = runtime_id, reader.floats(3)
        elif name == 'MoveActorDeltaPacket' and reader.varuint() == dragon:
            place = [reader.floats(1)[0] if reader.byte() else old for old in place]
        elif name == 'PlayerAuthInputPacket':
            eye = reader.floats(5)[2:]
        elif name == 'BossEventPacket':
            sent.append(packet['t_ms'])
        if dragon is not None and eye is not None:
            track.append((packet['t_ms'], place, eye))
    beats = []
    for before, after in zip(sent, sent[1:]):
        count = round((after - before) / 1035)
        for index in range(count):
            when = before + (after - before) * index / count
            _, dragon_at, eye_at = [entry for entry in track if entry[0] <= when + 30][-1]
            beats.append({'boss': [round(v, 3) for v in dragon_at], 'eyes': [round(v, 3) for v in eye_at],
                          'sent': index == 0, 'at_ms': round(when)})
    # The player was in the overworld for these: no beat could reach it.
    changes = [p['t_ms'] for p in session if p['name'] == 'ChangeDimensionPacket']
    absences = [(changes[i], changes[i + 1] + 600) for i in range(1, len(changes) - 1, 2)]
    beats = [beat for beat in beats if not any(a <= beat['at_ms'] <= b for a, b in absences)]
    distances = sorted((math.dist(b['boss'], b['eyes']), b['sent']) for b in beats)
    assert max(d for d, was in distances if was) < 125 < min(d for d, was in distances if not was), distances
    first = next(p['hex'] for p in session if p['name'] == 'BossEventPacket')
    last = [p['hex'] for p in packets(captures, KILLED, 'BDSSweep') if p['name'] == 'BossEventPacket'][-1]
    return {
        'packets': {'alive': first, 'dead': last},
        'gaps_ms': [b - a for a, b in zip(sent, sent[1:]) if b - a < 1500],
        'beats': beats,
    }


def write(path: Path, fixture: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(fixture, separators=(',', ':')) + '\n', encoding='utf-8', newline='\n')
    print(path, path.stat().st_size)


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    captures = Path(sys.argv[1])
    write(LOCATOR, {'bds': '1.26.51', 'scenes': [*apart(captures), *falls(captures)]})
    write(BOSS, {'bds': '1.26.51', **boss_bar(captures)})
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
