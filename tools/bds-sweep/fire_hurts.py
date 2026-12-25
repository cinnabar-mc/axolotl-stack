"""What hurt a player that stands in a fire block, hit by hit (case `fire` of `pvp_race_scripts.py`).

    python tools/bds-sweep/fire_hurts.py EVENTS [EVENTS ...] [--commit]

Per trial and hurt: `[ticks, input, cause, health]`. `ticks`: how long after BDS told of the fire it told of the hurt, in twentieths of a second (its own tick is not
on the wire). `input`: the number of the player's last input BDS had handled, stamped on the health, counted from the last one sent before the fire.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

TICK = re.compile(r'inputtick: (\d+)')


def trials(path: Path):
    current, me, sent = None, None, 0
    for line in path.open(encoding='utf-8'):
        record = json.loads(line)
        if 'mark' in record:
            if record['mark'].startswith('runtime id A'):
                me = record['mark'].split()[-1]
            elif 'case=fire' in record['mark']:
                current = {'variant': record['mark'].split('variant=')[1].split(' trial=')[0], 'base': sent, 'lit': None, 'rows': [], 'cause': None}
                yield current
            continue
        if record['player'] != 'A':
            continue
        name, debug = record['name'], record['debug']
        if record['dir'] == 'c2s':
            if name == 'PlayerAuthInputPacket':
                sent = int(TICK.search(debug)[1])
            continue
        if current is None:
            continue
        if current['lit'] is None and name == 'UpdateBlockPacket' and 'BlockPos { x: 0, y: -60, z: 0 }' in debug:
            current['lit'] = record['t_us']
        # Until the water comes.
        if current['lit'] is None or record['t_us'] - current['lit'] > 140 * 50_000 or f'actor_runtime_id: {me} ' not in debug:
            continue
        if name == 'ActorEventPacket' and (hurt := re.search(r'event_id: Hurt, data: (-?\d+)', debug)):
            current['cause'] = [round((record['t_us'] - current['lit']) / 50_000), int(hurt[1])]
        if name == 'UpdateAttributesPacket' and current['cause'] and (health := re.search(r'current_value: ([-\d.e]+)(?:(?!current_value).)*?name: "minecraft:health"', debug)):
            tick, cause = current['cause']
            current['cause'] = None
            current['rows'].append([tick, int(TICK.search(debug)[1]) - current['base'], cause, float(health[1])])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('events', type=Path, nargs='+')
    parser.add_argument('--commit', action='store_true', help='write `technical/fire_hurts.json` and its manifest entry')
    args = parser.parse_args()
    table: dict[str, list] = {}
    for path in args.events:
        for trial in list(trials(path)):
            table.setdefault(trial['variant'], []).append(trial['rows'])
    text = '{\n' + ',\n'.join(f' {json.dumps(variant)}: [\n' + ',\n'.join(f'  {json.dumps(rows)}' for rows in runs) + '\n ]' for variant, runs in table.items()) + '\n}\n'
    print(text)
    if args.commit:
        import backlog_tables
        backlog_tables.commit('technical_fire_hurts', 'technical/fire_hurts.json', text, sum(map(len, table.values())), [path.parent for path in args.events],
                              f'a player stands in a fire block for 140 ticks, natural regeneration off, {len(args.events)} session(s) of three trials: with an input every tick, with none for the first 100, with '
                              'two every second tick, and in soul fire. Every hurt: [ticks since the fire was told of, number of the input BDS had handled last, cause, health after it]; a hurt in the very '
                              'tick of the fire may be missing')


if __name__ == '__main__':
    main()
