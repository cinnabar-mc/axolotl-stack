"""What hurt a player that stands in a fire block, hit by hit (case `fire` of `pvp_race_scripts.py`).

    python tools/bds-sweep/fire_hurts.py EVENTS [EVENTS ...] [--out FILE]

Per trial and hurt: `[server tick, input, cause, health]`. The server's tick is not on the wire: it is counted in BDS's send bursts to the player, one a
tick, from the burst that brought the fire (0); `input` is the number of the player's last input BDS had handled, stamped on the health, counted from the
last one sent before the fire.
"""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

BURST_GAP_US = 12_000
TICK = re.compile(r'inputtick: (\d+)')


def trials(path: Path):
    current, me, last, burst, sent = None, None, None, 0, 0
    for line in path.open(encoding='utf-8'):
        record = json.loads(line)
        if 'mark' in record:
            if record['mark'].startswith('runtime id A'):
                me = record['mark'].split()[-1]
            elif 'case=fire' in record['mark']:
                current = {'variant': record['mark'].split('variant=')[1].split(' trial=')[0], 'base': sent, 'burst': None, 'rows': [], 'cause': None, 'gaps': []}
                yield current
            continue
        if record['player'] != 'A':
            continue
        if record['dir'] == 'c2s':
            if record['name'] == 'PlayerAuthInputPacket' and (current is None or not current['rows'] and current['burst'] is None):
                sent = int(TICK.search(record['debug'])[1])
            continue
        if last is not None and record['t_us'] - last > BURST_GAP_US:
            # A burst BDS was late with counts for the ticks it took.
            burst += max(1, round((record['t_us'] - last) / 50_000))
        last = record['t_us']
        if current is None:
            continue
        name, debug = record['name'], record['debug']
        if current['burst'] is None and name == 'UpdateBlockPacket' and 'BlockPos { x: 0, y: -60, z: 0 }' in debug:
            current['burst'] = burst
        if current['burst'] is None or f'actor_runtime_id: {me} ' not in debug:
            continue
        if name == 'ActorEventPacket' and (hurt := re.search(r'event_id: Hurt, data: (-?\d+)', debug)):
            current['cause'] = [burst - current['burst'], int(hurt[1])]
        if name == 'UpdateAttributesPacket' and (health := re.search(r'current_value: ([-\d.e]+)(?:(?!current_value).)*?name: "minecraft:health"', debug)) and current['cause']:
            tick, cause = current.pop('cause')
            current['cause'] = None
            current['rows'].append([tick, int(TICK.search(debug)[1]) - current['base'], cause, float(health[1])])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('events', type=Path, nargs='+')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    table: dict[str, list] = {}
    for path in args.events:
        for trial in list(trials(path)):
            table.setdefault(trial['variant'], []).append(trial['rows'])
    text = '{\n' + ',\n'.join(f' {json.dumps(variant)}: [\n' + ',\n'.join(f'  {json.dumps(rows)}' for rows in runs) + '\n ]' for variant, runs in table.items()) + '\n}\n'
    print(text)
    if args.out:
        args.out.write_text(text, encoding='utf-8', newline='\n')


if __name__ == '__main__':
    main()
