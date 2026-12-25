#!/usr/bin/env python3
"""What `/locate structure` answered in runs of `dimensions.py locate`, as a
fixture: per structure the points asked from, each with the place it named.

    locate_fixture.py CAPTURE [CAPTURE ...]
"""
import json
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / 'crates/unastar/tests/fixtures/bds_1_26_51_seed_12345_structures.json'
ASKED = re.compile(r'execute in (\w+) positioned (-?\d+) 64 (-?\d+) run locate structure (\w+)')
ANSWER = re.compile(r'is at block (-?\d+), \(?y\?\)?, (-?\d+) \((\d+) blocks away\)')


def answers_of(capture: Path) -> list[tuple[tuple[str, ...], tuple[str, ...]]]:
    asked = [ASKED.search(event.get('line', '')) for event in json.loads((capture / 'phases.json').read_text('utf-8'))]
    asked = [match.groups() for match in asked if match]
    answers = [match.groups() for match in map(ANSWER.search, (capture / 'bds.log').read_text('utf-8', 'replace').splitlines()) if match]
    if len(asked) != len(answers):
        raise SystemExit(f'{len(asked)} questions, {len(answers)} answers')
    return list(zip(asked, answers))


def main() -> int:
    table: dict[str, dict] = {}
    # The same point asked twice gives one row.
    for (dimension, x, z, name), (to_x, to_z, away) in dict.fromkeys(row for capture in sys.argv[1:] for row in answers_of(Path(capture))):
        entry = table.setdefault(name, {'dimension': dimension, 'found': [], 'asked': []})
        spot = [int(to_x), int(to_z)]
        if spot not in entry['found']:
            entry['found'].append(spot)
        entry['asked'].append([int(x), int(z), *spot, int(away)])
    for entry in table.values():
        entry['found'].sort()
    lines = []
    for name, entry in table.items():
        rows = ', '.join(json.dumps(row) for row in entry['asked'])
        lines.append(f' "{name}": {{"dimension": "{entry["dimension"]}",\n  "found": {json.dumps(entry["found"])},\n  "asked": [{rows}]}}')
    text = ('{"source": "BDS 1.26.51, tools/bds-sweep/dimensions.py locate, seed 12345, asked rows: x, z, found x, found z, blocks away",\n'
            + ',\n'.join(lines) + '}\n')
    json.loads(text)
    OUT.write_text(text, encoding='utf-8', newline='\n')
    print(OUT.name, len(text), {name: len(entry['found']) for name, entry in table.items()})
    return 0


if __name__ == '__main__':
    sys.exit(main())
