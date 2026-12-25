"""What a viewer was told of the player, input by input, for scenarios whose inputs BDS may throw away.

    python tools/movement-diff/relays.py RUN RUN

`movement-diff extract` stops at an input without a relay; `corpus-nan.json` is about just those. Takes two runs of it
(`bds_run.py`, whose extraction fails), stops when they differ and writes
`crates/unastar-data/data/measured/technical/nan_pitch.json`: per scenario the feet after every input, `null` where nobody was told of it.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / 'tools' / 'bds-sweep'))
import summarize  # noqa: E402

DUMP = REPO / 'target' / 'debug' / 'bds-sweep-dump.exe'
MOVE = re.compile(r'actor_runtime_id: (\d+) \}, position: Vec3 \{ x: ([^,]+), y: ([^,]+), z: ([^ ]+) \}.*?inputtick: (\d+)')


def feet(run: Path) -> dict:
    """The feet after each input of each scenario, as the viewer was told them."""
    dumped = subprocess.run([str(DUMP), str(run / 'viewer' / 'packets.jsonl'), '--name', 'MovePlayer', '--dir', 's2c'], capture_output=True, check=True)
    told: dict[tuple, list] = {}
    for line in dumped.stdout.decode('utf-8', 'replace').splitlines():
        if at := MOVE.search(line):
            told[int(at[1]), int(at[5])] = [round(float(at[2]), 4), round(float(at[3]) - 1.62001, 4), round(float(at[4]), 4)]
    return {one['name']: [told.get((one['runtime_id'], one['first_input'] + n)) for n in range(one['ticks'])]
            for one in json.loads((run / 'scenarios.json').read_text(encoding='utf-8'))}


def main() -> None:
    runs = [Path(one).resolve() for one in sys.argv[1:3]]
    first, second = map(feet, runs)
    if first != second:
        raise SystemExit(f'the runs differ in {[name for name in first if first[name] != second.get(name)]}')
    lines = ',\n'.join(f' {json.dumps(name)}: {json.dumps(path, separators=(",", ":"))}' for name, path in first.items())
    text = f'{{\n{lines}\n}}\n'
    path = 'technical/nan_pitch.json'
    (summarize.MEASURED / path).write_bytes(text.encode())
    summarize.update_manifest('technical_nan_pitch', {
        'source': 'movement_diff', 'bds_version': summarize.BDS_VERSION, 'harness': f'tools/movement-diff (relays.py) at {summarize.harness_revision()}',
        'sweeps': [{'dir': run.name, 'items': len(first)} for run in runs],
        'files': [{'path': path, 'rows': len(first), 'sha256': hashlib.sha256(text.encode()).hexdigest()}],
        'method': 'corpus-nan.json: a player whose inputs carry a pitch that is no number for a while; the feet a viewer was told after each input, null where it was told nothing',
    })
    for name, path_of in first.items():
        print(name, len(path_of), 'inputs,', path_of.count(None), 'nobody was told of')


if __name__ == '__main__':
    main()
