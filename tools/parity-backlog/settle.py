"""Moves what is certain in docs/parity into the fields for it (decision 0138); no status changes.

    python tools/parity-backlog/settle.py          # says what it would move
    python tools/parity-backlog/settle.py --write  # moves it; then run `parity generate` and `parity check`

- A `provisional` text that `sessions.toml` calls `ours` is a limit of our server: it moves to `limits`. Read the list
  before you write: a text that stands in for a vanilla value stays provisional, and its pattern leaves `ours`.
- A `done` row of an item that BDS gives nobody gets `no_recording = "ungiven"`.

Run it again when lanes that wrote rows the old way have been merged.
"""

from __future__ import annotations

import json
import sys
from collections import Counter
from pathlib import Path

import backlog

# The order `parity generate` writes.
FIELDS = ('status', 'owner', 'tests', 'evidence', 'gaps', 'provisional', 'notes', 'limits', 'no_recording')


def render(row: str, entry: dict) -> str:
    """The row's line; `parity generate` puts its label back and picks the quotes."""
    fields = (f'{field} = {json.dumps(entry[field], ensure_ascii=False)}' for field in FIELDS if entry.get(field))
    return f'{json.dumps(row)} = {{ {", ".join(fields)} }}'


def settled(domain: str, text: str, sessions: backlog.Sessions, ungiven: set[str]) -> tuple[str, dict[str, list[str]]]:
    """The status file with its certain rows moved, and per moved row what moved."""
    lines = backlog.split(domain, text)
    moved, replaced = {}, {}
    for name, entry in backlog.parse(domain, lines).items():
        row = name.split(':', 1)[1]
        texts = entry.get('provisional', [])
        ours = [item for item in texts if sessions.of('ask', f'{name} | {item}') == 'ours']
        what = [f'limit: {item}' for item in ours]
        if ours:
            entry['provisional'] = [item for item in texts if item not in ours]
            entry['limits'] = list(dict.fromkeys(entry.get('limits', []) + ours))
        if (domain == 'items' and entry['status'] == 'done' and not entry.get('no_recording')
                and row.split('/')[0] in ungiven):
            entry['no_recording'] = 'ungiven'
            what.append('ungiven')
        if what:
            family = entry.pop('family')
            if unknown := entry.keys() - set(FIELDS):
                raise SystemExit(f'{name} ({family}) has fields this script would lose: {sorted(unknown)}')
            moved[name] = what
            replaced[lines[row][1]] = render(row, entry)
    return ''.join(replaced.get(line.rstrip('\r\n'), line.rstrip('\r\n')) + '\n' for line in text.splitlines()), moved


def main() -> None:
    sys.stdout.reconfigure(encoding='utf-8', newline='\n')
    write = sys.argv[1:] == ['--write']
    if sys.argv[1:] and not write:
        raise SystemExit(__doc__)
    sessions = backlog.Sessions((Path(__file__).parent / 'sessions.toml').read_text(encoding='utf-8'))
    ungiven, counts = backlog.ungiven(), Counter()
    for domain in backlog.DOMAINS:
        path = backlog.ROOT / backlog.CATALOG / f'{domain}.toml'
        text, moved = settled(domain, path.read_text(encoding='utf-8'), sessions, ungiven)
        for row, what in moved.items():
            counts[domain, 'limits'] += any(item.startswith('limit: ') for item in what)
            counts[domain, 'ungiven'] += 'ungiven' in what
            for item in what:
                if item != 'ungiven':
                    print(f'{row}: {item}')
        if write and moved:
            path.write_text(text, encoding='utf-8', newline='\n')
    for (domain, field), rows in counts.items():
        if rows:
            print(f'{domain}: {rows} rows {"moved" if write else "to move"} to {field}')


if __name__ == '__main__':
    main()
