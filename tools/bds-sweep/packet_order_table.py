"""What came of each packet order: the trials of an `order_probe` capture of `pvp_race_scripts.py`, by variant.

    python tools/bds-sweep/packet_order_table.py EVENTS [EVENTS ...] [--case NAME] [--raw | --short]

One line a variant with every outcome and how often it came, over all captures. An outcome is what the server sent from the race tick on until 19 ticks
later, in its order, without the ticks: `C` is the bystander's view (hits, health, motion, sounds, blocks, things that appear, what A holds), `A` what
only the attacker was told (its slots, answers to its requests, corrections). `--raw` keeps the ticks and the bursts, `--short` only
hits, health, what is held, thrown, placed, broken and dropped, and answers. Trials in which BDS stalled for
more than 150 ms are left out.
"""

from __future__ import annotations

import argparse
import collections
import json
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUTPUT = HERE.parents[1] / 'crates' / 'unastar-data' / 'output'
STALL_US, BURST_GAP_US, WINDOW = 150_000, 12_000, 19
RUNTIME = re.compile(r'actor_runtime_id: (\d+)')
VEC = re.compile(r'Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+) \}')


def item_names() -> dict[int, str]:
    text = (OUTPUT / 'items.kdl').read_text(encoding='utf-8')
    return {int(number): name for name, number in re.findall(r'^item "?minecraft:([^\s"]+)"? runtime_id=(-?\d+)', text, re.M)} | {0: 'nothing'}


ITEMS = item_names()


def item(debug: str) -> str:
    """The first item of a packet: name, count and damage where it has one."""
    found = re.search(r'\bid: (-?\d+), stacksize: (\d+)', debug)
    if not found or found[1] == '0':
        return 'nothing'
    return f'{ITEMS.get(int(found[1]), found[1])}*{found[2]}'


class Reader:
    def __init__(self) -> None:
        self.names: dict[int, str] = {}
        self.blocks: dict[str, str] = {}
        self.last_health: dict[str, float] = {}

    def event(self, record: dict) -> tuple[str, str] | None:
        """(who was told, what), or nothing worth a word."""
        name, debug, who = record['name'].removesuffix('Packet'), record['debug'], record['player']
        if who not in 'AC':
            return None
        if name == 'AddActor':
            kind = re.search(r'actor_type: \w*\(?"minecraft:(\w+)"', debug)
            self.names[int(re.search(r'target_runtime_id: ActorRuntimeId \{ actor_runtime_id: (\d+)', debug)[1])] = kind[1] if kind else 'actor'
            return (who, f'{kind[1]} appears') if who == 'C' and kind and kind[1] != 'cow' else None
        if name == 'AddItemActor':
            return (who, f'drops {item(debug)}') if who == 'C' else None
        target = RUNTIME.search(debug)
        whom = self.names.get(int(target[1]), target[1]) if target else ''
        if who == 'C':
            if name == 'ActorEvent' and (event := re.search(r'event_id: (Hurt|Death)\b', debug)):
                return who, f'{whom} {event[1].lower()}'
            if name == 'UpdateAttributes' and 'minecraft:health"' in debug:
                value, most = (float(v) for v in re.search(r'current_value: ([-\d.e]+), default_min_value: [-\d.e]+, default_max_value: ([-\d.e]+), default_value: [-\d.e]+, name: "minecraft:health"', debug).groups())
                before, self.last_health[target[1]] = self.last_health.get(target[1], most), value
                return (who, f'{whom} loses {round(before - value, 2):g}') if before > value else None
            if name == 'SetActorMotion':
                x, y, z = (round(float(v), 2) for v in VEC.search(debug).groups())
                return who, f'{whom} moves {x:g},{y:g},{z:g}'
            if name == 'LevelSoundEvent':
                sound = re.search(r'sound_event: "([^"]*)"', debug)[1]
                return (who, f'sound {sound}') if sound.startswith(('attack', 'throw', 'place', 'break', 'hit', 'block')) else None
            if name == 'MobEquipment' and 'container_id: 0' in debug:
                return who, f'{whom} holds {item(debug)}'
            # The particles of a broken block; the block itself goes to viewers only sometimes.
            if name == 'LevelEvent' and re.search(r'event_id: \D*2001\b', debug):
                x, y, z = (float(v) for v in VEC.search(debug).groups())
                return (who, 'block breaks') if abs(x + 0.5) < 1 and abs(y + 59.5) < 1 and abs(z - 0.5) < 1 else None
            if name == 'UpdateBlock':
                at = re.search(r'BlockPos \{ x: (-?\d+), y: (-?\d+), z: (-?\d+) \}', debug)
                return who, f'block {self.block(debug)}' if at.groups() == ('-1', '-60', '0') else None
        elif name == 'InventorySlot' and 'container_id: 0' in debug:
            return who, f'slot {re.search(r" slot: (\d+)", debug)[1]} is {item(debug)}'
        elif name == 'InventoryContent' and 'container_id: 0' in debug:
            return who, 'whole inventory'
        elif name == 'ItemStackResponse':
            return who, 'answer ' + ', '.join(re.findall(r'result: (\w+)', debug))
        elif name == 'CorrectPlayerMovePrediction':
            return who, 'corrected'
        elif name == 'MobEquipment':
            return who, f'told {whom} holds {item(debug)}'
        return None

    def block(self, debug: str) -> str:
        number = re.search(r'block_runtime_id: (\d+)|runtime_id: (\d+)', debug)
        text = next(v for v in number.groups() if v)
        return self.blocks.setdefault(text, BLOCKS.get(int(text), text))


def block_names() -> dict[int, str]:
    names, name = {}, ''
    for line in (OUTPUT / 'blocks.kdl').read_text(encoding='utf-8').splitlines():
        if found := re.match(r'block "?minecraft:([^\s"]+)', line):
            name = found[1]
        if number := re.search(r'\bnetwork_hash=(\d+)', line):
            names[int(number[1])] = name
    return names


BLOCKS = block_names()


def trials(path: Path, window: int = WINDOW):
    reader, current, last, burst = Reader(), None, None, 0
    for line in path.open(encoding='utf-8'):
        record = json.loads(line)
        if 'mark' in record:
            if record['mark'].startswith('runtime id'):
                *_, who, number = record['mark'].split()
                reader.names[int(number)] = who
                continue
            fields = dict(part.split('=', 1) for part in record['mark'].split(' ') if '=' in part)
            fields['variant'] = record['mark'].split('variant=')[1].split(' trial=')[0]
            current = {**fields, 'tick': record['tick'], 'events': [], 'stalled': False}
            last, burst = record['t_us'], 0
            yield current
            continue
        if record['dir'] != 's2c':
            continue
        told = reader.event(record)
        if current is None or not 0 <= record['tick'] - current['tick'] <= window:
            continue
        if record['player'] == 'C':
            gap = record['t_us'] - last
            current['stalled'] |= gap > STALL_US
            burst += gap > BURST_GAP_US
            last = record['t_us']
        if told and told[1]:
            current['events'].append((record['tick'] - current['tick'], burst, *told))


# What `--short` leaves out: it follows from the rest, or comes with every transaction.
ASIDE = re.compile(r'whole inventory|sound |moves |xp_orb|corrected|told |slot ')


def short(case: str, captures: list[Path], last: int = WINDOW) -> dict[str, dict[str, int]]:
    """Every variant's outcomes as `--short` prints them, with how often each came; of a break also the tick it was told in."""
    table: dict[str, collections.Counter] = collections.defaultdict(collections.Counter)
    for path in captures:
        for trial in list(trials(path, max(last, WINDOW))):
            if trial['case'] == case:
                words = [f'{who}: {what}' + (f' at {tick}' if case == 'break-time' and what == 'block breaks' else '') for tick, _, who, what in trial['events'] if not ASIDE.search(what)]
                table[trial['variant']]['STALLED' if trial['stalled'] else ' | '.join(words) or 'nothing'] += 1
    return {variant: dict(outcomes.most_common()) for variant, outcomes in table.items()}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('events', type=Path, nargs='+')
    parser.add_argument('--case')
    parser.add_argument('--raw', action='store_true')
    parser.add_argument('--short', action='store_true')
    parser.add_argument('--window', type=int, default=WINDOW, help='ticks after the race tick')
    args = parser.parse_args()
    table: dict[tuple[str, str], collections.Counter] = collections.defaultdict(collections.Counter)
    for path in args.events:
        for trial in list(trials(path, args.window)):
            if args.case and trial['case'] != args.case:
                continue
            words = [f'+{tick}/{burst} {who}: {what}' if args.raw else f'{who}: {what}' for tick, burst, who, what in trial['events']
                     if not (args.short and ASIDE.search(what))]
            table[trial['case'], trial['variant']]['STALLED' if trial['stalled'] else ' | '.join(words) or 'nothing'] += 1
    for (case, variant), outcomes in table.items():
        print(f'{case} {variant}')
        for outcome, count in outcomes.most_common():
            print(f'   {count}x {outcome}')


if __name__ == '__main__':
    main()
