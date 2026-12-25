"""Compact tables out of the runs that answer docs/research/verification-backlog.md, with what our own data says.

    python tools/bds-sweep/backlog_tables.py stack-sizes

Each command takes the last two runs of its group (`technical.py run GROUP --repeat 2`), stops when they differ
where nothing is random, writes a file under `crates/unastar-data/data/measured/` with its manifest entry and prints
the rows that differ from ours.
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import summarize  # noqa: E402

REPO = Path(__file__).resolve().parents[2]


def runs(name: str, count: int = 2) -> list[Path]:
    """The last runs whose files are called `name`."""
    found = [path for path in (bds_runtime.RUNTIME / 'captures' / 'technical').glob(f'{name}-*.json')
             if re.fullmatch(rf'{re.escape(name)}-\d{{8}}T\d{{6}}Z', path.stem)]
    if len(found) < count:
        raise SystemExit(f'{name}: {len(found)} runs, {count} needed')
    return sorted(found)[-count:]


def rows(path: Path, scenario: str) -> dict:
    case = json.loads(path.read_text(encoding='utf-8'))[scenario]
    if case.get('errors'):
        raise SystemExit(f'{path.name}: {case["errors"][:3]}')
    return {what: value for _, what, value in case['rows']}


def commit(family: str, path: str, text: str, entries: int, sources: list[Path], method: str) -> None:
    (summarize.MEASURED / path).parent.mkdir(parents=True, exist_ok=True)
    (summarize.MEASURED / path).write_bytes(text.encode())
    summarize.update_manifest(family, {
        'source': 'bds_sweep', 'bds_version': summarize.BDS_VERSION,
        'harness': f'tools/bds-sweep (technical.py, backlog_tables.py) at {summarize.harness_revision()}',
        'sweeps': [{'dir': source.stem, 'items': entries} for source in sources],
        'files': [{'path': path, 'rows': entries, 'sha256': hashlib.sha256(text.encode()).hexdigest()}],
        'method': method,
    })


def lines(name: str, table: dict) -> str:
    """A JSON object, one entry a line."""
    body = ',\n'.join(f'  {json.dumps(key)}: {json.dumps(value, separators=(", ", ": "))}' for key, value in sorted(table.items()))
    return f' {json.dumps(name)}: {{\n{body}\n }}'


def stack_sizes() -> None:
    sources = runs('stack_sizes')
    first, second = (rows(path, 'stack_sizes') for path in sources)
    if first != second:
        raise SystemExit('the two runs differ')
    # [first slot, slots used, last slot, the script API's word, given, names given instead].
    sizes = {item: row[0] for item, row in first.items()}
    instead = {item: row[5] for item, row in first.items() if len(row) > 5}
    if wrong := [item for item, row in first.items() if row[3] != row[0]]:
        raise SystemExit(f'the script API says something else for {wrong}')
    text = '{\n' + lines('stack_size', sizes) + ',\n' + lines('gives_instead', instead) + '\n}\n'
    commit('stack_sizes', 'stack_sizes.json', text, len(sizes), sources,
           '/give of 65 to an empty inventory for every item /give knows: the count in the first slot; the script API says the '
           'same for every one. gives_instead: the item a group name hands out.')
    ours = dict(re.findall(r'^item "?([^\s"]+)"? .*?max_stack_size=(\d+)', (REPO / 'crates/unastar-data/output/items.kdl')
                           .read_text(encoding='utf-8'), re.M))
    differ = {item: (size, ours.get(item)) for item, size in sizes.items() if str(size) != ours.get(item)}
    print(f'{len(sizes)} items, {len(sizes) - len(differ)} as ours; BDS and ours: {differ}')


if __name__ == '__main__':
    {'stack-sizes': stack_sizes}[sys.argv[1]]()
