"""The movement attributes BDS sent the player in a run, packet by packet, for chosen scenarios.

    python tools/movement-diff/attributes.py RUN SCENARIO ... [--out FILE]

A trace keeps only the attribute's value (`movement_speeds`). This keeps every `UpdateAttributes` with a movement attribute whole:
the input it is stamped with (1 is the scenario's first), and each row with its limits, defaults and modifiers, in the order sent. An
input whose packet says the same as the one before is counted in `inputs`, not repeated.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DUMP = REPO / 'target' / 'debug' / 'bds-sweep-dump.exe'
NUMBERS = ('min_value', 'max_value', 'current_value', 'default_min_value', 'default_max_value', 'default_value')
ROW = re.compile(r'AttributeData \{ ' + ', '.join(f'{name}: ([^,]+)' for name in NUMBERS) + r', name: "([^"]*)", modifiers: \[(.*?)\] \}')
MODIFIER = re.compile(r'AttributeModifier \{ id: "([^"]*)", name: "([^"]*)", amount: ([^,]+), operation: (\d+), operand: (\d+), is_serializable: (\w+) \}')


def sent(run: Path) -> list[tuple[int, list]]:
    """The input tick and the movement rows of every `UpdateAttributes` for the player."""
    done = subprocess.run([str(DUMP), str(run / 'subject' / 'packets.jsonl'), '--name', 'UpdateAttributes', '--dir', 's2c'], capture_output=True, check=True)
    player = json.loads((run / 'scenarios.json').read_text(encoding='utf-8'))[0]['runtime_id']
    out = []
    for line in done.stdout.decode('utf-8', 'replace').splitlines():
        if f'target_runtime_id: ActorRuntimeId {{ actor_runtime_id: {player} }}' not in line:
            continue
        rows = []
        for *numbers, name, modifiers in ROW.findall(line):
            if name.endswith('movement') or 'sneak' in name:
                rows.append({'name': name, **{key: float(value) for key, value in zip(NUMBERS, numbers)},
                             'modifiers': [{'id': id_, 'name': label, 'amount': float(amount), 'operation': int(operation), 'operand': int(operand), 'is_serializable': kept == 'true'}
                                           for id_, label, amount, operation, operand, kept in MODIFIER.findall(modifiers)]})
        if rows:
            out.append((int(re.search(r'inputtick: (\d+)', line)[1]), rows))
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('run', type=Path)
    parser.add_argument('scenarios', nargs='+')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    packets, result = sent(args.run), {}
    for one in json.loads((args.run / 'scenarios.json').read_text(encoding='utf-8')):
        if one['name'] not in args.scenarios:
            continue
        kept: list[dict] = []
        for tick, rows in packets:
            number = tick - one['first_input'] + 1
            if 1 <= number <= one['ticks']:
                if kept and kept[-1]['rows'] == rows and kept[-1]['inputs'][1] == number - 1:
                    kept[-1]['inputs'][1] = number
                else:
                    kept.append({'inputs': [number, number], 'rows': rows})
        result[one['name']] = kept
    lines = ',\n'.join(f' {json.dumps(name)}: [\n  ' + ',\n  '.join(map(json.dumps, kept)) + '\n ]' if kept else f' {json.dumps(name)}: []' for name, kept in result.items())
    text = f'{{\n{lines}\n}}\n'
    if args.out:
        args.out.write_text(text, encoding='utf-8', newline='\n')
    for name, kept in result.items():
        print(name)
        for one in kept:
            print('  inputs', one['inputs'], [(row['name'][10:], row['current_value'], [(m['name'], m['amount'], m['operation']) for m in row['modifiers']]) for row in one['rows']])


if __name__ == '__main__':
    main()
