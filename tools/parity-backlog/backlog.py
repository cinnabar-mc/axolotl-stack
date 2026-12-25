"""What is left before the parity catalog is checked against BDS, and which session answers it.

    python tools/parity-backlog/backlog.py                 # rows per domain and family
    python tools/parity-backlog/backlog.py texts [--top N] # provisional texts, most rows first
    python tools/parity-backlog/backlog.py sessions        # rows each BDS session settles
    python tools/parity-backlog/backlog.py session ID      # everything one session is asked
    python tools/parity-backlog/backlog.py finish          # the numbers of the finish line

`--with REF` (repeatable, before the command) counts as if a git ref, such as an open branch, were merged:
of the rows it changed since it left HEAD's history, the texts it dropped go, those it added come, and
the further status counts.

It reads `docs/parity/*.toml` and `sessions.toml` beside this file, which gives every open text and
every `done` row without a recording to one session. Nothing is written (`settle.py` beside it writes).
The questions themselves are in docs/research/verification-backlog.md.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CATALOG = 'docs/parity'
DOMAINS = ('entities', 'blocks', 'items', 'commands', 'protocol', 'worldgen', 'systems')
RANK = {'not_applicable': 0, 'missing': 1, 'partial': 2, 'done': 3, 'verified': 4}
# Not questions to BDS: ours on purpose, answered already, compared with Java Edition instead, items BDS gives nobody.
CLASSES = ('ours', 'answered', 'java', 'ungiven')
MEASURED = 'crates/unastar-data/data/measured'
CREATIVE = 'crates/unastar-data/output/creative.kdl'
COLUMNS = ('verified', 'done, no recording needed', 'done, recording named', 'done, own tests', 'done, provisional', 'partial', 'missing')
# A `# family (rows)` comment heads the rows of each family in a status file.
FAMILY = re.compile(r'^# (\S.*) \(\d+\)$')
ROW = re.compile(r'^(?:"([^"]+)"|([\w.-]+)) = \{')


def git(*args: str, stdin: str = '') -> bytes:
    return subprocess.run(['git', *args], cwd=ROOT, input=stdin.encode(), capture_output=True, check=True).stdout


def blobs(ref: str) -> dict[str, str]:
    """The status files of a git ref, read through one git process."""
    names = [f'{ref}:{CATALOG}/{domain}.toml' for domain in DOMAINS]
    out = git('cat-file', '--batch', stdin='\n'.join(names))
    files = {}
    for domain, name in zip(DOMAINS, names):
        head, _, out = out.partition(b'\n')
        if not head.split()[-1].isdigit():
            raise SystemExit(f'git has no {name}')
        size = int(head.split()[-1])
        files[domain], out = out[:size].decode('utf-8'), out[size + 1:]
    return files


def split(domain: str, text: str) -> dict[str, tuple[str, str]]:
    """Per row its family and its line: the canonical form of a status file has a row on a line."""
    lines, family = {}, None
    for line in text.splitlines():
        if heading := FAMILY.match(line):
            family = heading[1]
        elif row := ROW.match(line):
            if family is None:
                raise SystemExit(f'{domain}: {line[:80]} stands under no family heading')
            lines[row[1] or row[2]] = (family, line)
        elif line and not line.startswith('#'):
            raise SystemExit(f'{domain}: a line that is neither a row nor a comment: {line[:80]}')
    return lines


def parse(domain: str, lines: dict[str, tuple[str, str]]) -> dict[str, dict]:
    rows = tomllib.loads('\n'.join(line for _, line in lines.values()))
    return {f'{domain}:{row}': {**entry, 'family': lines[row][0]} for row, entry in rows.items()}


def merge(rows: dict[str, dict], before: dict[str, dict], after: dict[str, dict]) -> None:
    """Puts a branch's changed rows, `after`, into `rows`; `before` is how they were where it left."""
    for row, entry in after.items():
        old = rows.get(row, entry)
        best = entry if RANK[entry['status']] > RANK[old['status']] else old
        was = before.get(row, {}).get('provisional', [])
        now = entry.get('provisional', [])
        kept = [text for text in old.get('provisional', []) if text not in was or text in now]
        added = [text for text in now if text not in was]
        rows[row] = {**best, 'provisional': list(dict.fromkeys(kept + added))}


def catalog(refs: list[str]) -> dict[str, dict]:
    rows = {}
    for domain in DOMAINS:
        text = (ROOT / CATALOG / f'{domain}.toml').read_text(encoding='utf-8')
        rows |= parse(domain, split(domain, text))
    for ref in refs:
        fork = git('merge-base', 'HEAD', ref).decode().strip()
        old, new = blobs(fork), blobs(ref)
        for domain in DOMAINS:
            was, now = split(domain, old[domain]), split(domain, new[domain])
            changed = {row: line for row, line in now.items() if was.get(row) != line}
            merge(rows, parse(domain, {row: was[row] for row in changed if row in was}), parse(domain, changed))
    return rows


def recorded(entry: dict) -> bool:
    return entry.get('evidence', 'none') != 'none'


def column(entry: dict) -> str | None:
    """Where a row stands, one of COLUMNS; None for a row that does not apply."""
    status = entry['status']
    if status == 'not_applicable':
        return None
    if status != 'done':
        return status
    if entry.get('provisional'):
        return 'done, provisional'
    if entry.get('no_recording'):
        return 'done, no recording needed'
    return 'done, recording named' if recorded(entry) else 'done, own tests'


class Sessions:
    """`sessions.toml`: the first entry with a matching pattern takes a question."""

    def __init__(self, text: str) -> None:
        self.entries = tomllib.loads(text)['session']
        self.by_id = {entry['id']: entry for entry in self.entries}
        if len(self.by_id) != len(self.entries):
            raise SystemExit('sessions.toml names a session twice')
        for entry in self.entries:
            for key in ('ask', 'recheck', 'gaps'):
                entry[key] = [re.compile(pattern) for pattern in entry.get(key, [])]
        # What is no question comes first, whatever its place in the file.
        self.order = sorted(self.entries, key=lambda entry: entry['id'] not in CLASSES)

    def of(self, key: str, subject: str) -> str | None:
        for entry in self.order:
            if any(pattern.search(subject) for pattern in entry[key]):
                return entry['id']
        return None


def ungiven() -> set[str]:
    """The items BDS gives nobody: refused by its commands, not in the creative inventory, dropped by
    no block, picked from no actor. `parity check` proves it again, with the recipes too."""
    def read(path: Path) -> dict:
        return json.loads(path.read_text(encoding='utf-8'))
    found = {'minecraft:written_book'}  # made by signing
    found |= set(re.findall(r'minecraft:[\w.]+', (ROOT / CREATIVE).read_text(encoding='utf-8')))
    found |= {actor['item'] for actor in read(ROOT / MEASURED / 'actor_pick_items.json')['actors'].values()}
    for table in (ROOT / MEASURED / 'block_drops').glob('*.json'):
        for case in read(table)['cases']:
            for outcome in case['observed'] or ():
                found |= {stack.split('@')[0] for stack in outcome.split(';')}
    return set(read(ROOT / MEASURED / 'item_blocks.json')['not_given']) - found


def assign(rows: dict[str, dict], sessions: Sessions) -> dict[str, list[tuple[str | None, str | None]]]:
    """Per row what is open: (session, provisional text), or (session, None) for a `done` row that
    neither names a recording, nor shows that it needs none, nor has a provisional value."""
    open_rows, unknown = {}, ungiven()
    for row, entry in rows.items():
        if texts := entry.get('provisional'):
            open_rows[row] = [(sessions.of('ask', f'{row} | {text}'), text) for text in texts]
        elif column(entry) == 'done, own tests':
            item = row.removeprefix('items:').split('/')[0] if row.startswith('items:') else None
            open_rows[row] = [('ungiven' if item in unknown else sessions.of('recheck', row), None)]
    return open_rows


def table(head: list[str], body: list[list]) -> None:
    print('| ' + ' | '.join(head) + ' |')
    print('|' + '|'.join('---' if i == 0 else '---:' for i in range(len(head))) + '|')
    for line in body:
        print('| ' + ' | '.join(str(cell) for cell in line) + ' |')


def print_families(rows: dict[str, dict]) -> None:
    counts = defaultdict(Counter)
    for row, entry in rows.items():
        if place := column(entry):
            domain = row.split(':', 1)[0]
            counts[domain, ''][place] += 1
            counts[domain, entry['family']][place] += 1
    body = []
    for domain in DOMAINS:
        families = sorted((key for key in counts if key[0] == domain), key=lambda key: (key[1] != '', key[1]))
        for key in families:
            name = f'**{domain}**' if key[1] == '' else f'{domain} / {key[1]}'
            body.append([name, *(counts[key][place] for place in COLUMNS)])
    table(['Domain / family', *COLUMNS], body)


def print_texts(rows: dict[str, dict], sessions: Sessions, top: int | None) -> None:
    where = defaultdict(list)
    for row, entry in rows.items():
        for text in entry.get('provisional', []):
            where[text].append(row)
    ordered = sorted(where.items(), key=lambda item: (-len(item[1]), item[0]))
    print(f'{len(where)} provisional texts in {len({row for named in where.values() for row in named})} rows\n')
    for text, named in ordered[:top]:
        homes = sorted({sessions.of('ask', f'{row} | {text}') or 'NO SESSION' for row in named})
        print(f'{len(named):4}  [{", ".join(homes)}] {text}')
        print(f'        {", ".join(named)}')


def tally(open_rows: dict) -> dict[str | None, Counter]:
    """Per session: `rows` it is asked about, `closes` those nobody else has to answer for (what is ours
    or answered does not count as open), `texts`, and `recheck` the rows that only lack a recording."""
    counts, texts = defaultdict(Counter), defaultdict(set)
    for questions in open_rows.values():
        homes = {session for session, _ in questions}
        left = homes - {'ours', 'answered'}
        for session in homes:
            counts[session]['rows'] += 1
            counts[session]['closes'] += left <= {session}
            counts[session]['recheck'] += questions[0][1] is None
        for session, text in questions:
            if text is not None:
                texts[session].add(text)
    for session, named in texts.items():
        counts[session]['texts'] = len(named)
    return counts


def gaps(rows: dict[str, dict], sessions: Sessions) -> dict[str, list[str]]:
    """Per session the `partial` rows whose gap is, at least in part, that nobody measured."""
    named = defaultdict(list)
    for row, entry in rows.items():
        if entry['status'] == 'partial' and (home := sessions.of('gaps', f'{row} | {entry["gaps"]}')):
            named[home].append(row)
    return named


def print_sessions(rows: dict[str, dict], sessions: Sessions) -> None:
    counts = tally(assign(rows, sessions))
    partial = gaps(rows, sessions)
    asked = [entry for entry in sessions.entries if entry['id'] not in CLASSES]
    asked.sort(key=lambda entry: (-counts[entry['id']]['closes'] / entry['work'], entry['id']))
    others = [sessions.by_id[name] for name in CLASSES]
    body = [[f'{entry["id"]} {entry["title"]}', counts[entry['id']]['rows'], counts[entry['id']]['closes'],
             counts[entry['id']]['recheck'], counts[entry['id']]['texts'], len(partial[entry['id']]), entry.get('work', '')]
            for entry in [*asked, *others]]
    if None in counts:
        body.append(['NO SESSION', *(counts[None][key] for key in ('rows', 'closes', 'recheck', 'texts')), '', ''])
    table(['Session', 'Rows asked about', 'Rows it closes', 'of them only a recording', 'Texts',
           'Partial rows it helps', 'Work'], body)


def print_session(rows: dict[str, dict], sessions: Sessions, name: str) -> None:
    if name != 'none' and name not in sessions.by_id:
        raise SystemExit(f'no session {name}; there are {", ".join(sessions.by_id)} and none')
    wanted = None if name == 'none' else name
    where = defaultdict(list)
    for row, questions in assign(rows, sessions).items():
        for session, text in questions:
            if session == wanted:
                where[text or 'only a recording is missing'].append(row)
    for row in gaps(rows, sessions)[name]:
        where['gap: ' + rows[row]['gaps']].append(row)
    for text, named in sorted(where.items(), key=lambda item: (-len(item[1]), item[0])):
        print(f'{len(named):4}  {text}\n        {", ".join(named)}')


def print_finish(rows: dict[str, dict], sessions: Sessions) -> None:
    places = Counter(filter(None, map(column, rows.values())))
    open_rows = assign(rows, sessions)
    java = sum(1 for questions in open_rows.values() if questions[0] == ('java', None))
    unsettled = sum(1 for questions in open_rows.values() for session, _ in questions if session in ('ours', 'ungiven'))
    checked = places['verified'] + places['done, no recording needed']
    texts = {(session, text) for questions in open_rows.values() for session, text in questions if text}
    table(['Number', 'Now', 'Finished'], [
        ['rows that apply', sum(places.values()), 'all of them'],
        ['**checked**: the next two lines', checked, 'all of them'],
        ['verified', places['verified'], 'all but the next line'],
        ['done, shown to need no recording', places['done, no recording needed'], 'the rest'],
        ['done, recording named but not verified', places['done, recording named'], 0],
        ['done, only our own tests', places['done, own tests'], 0],
        ['of them the Java generator, without frames of Java Edition', java, 0],
        ['done or partial with provisional values', sum(1 for entry in rows.values() if entry.get('provisional')), 0],
        ['limits of ours and ungiven items `settle.py` has still to mark', unsettled, 0],
        ['partial', places['partial'], 0],
        ['missing', places['missing'], 0],
        ['provisional texts for BDS', sum(1 for session, _ in texts if session not in CLASSES), 0],
        ['provisional texts answered on a branch, not copied', sum(1 for s, _ in texts if s == 'answered'), 0],
        ['questions without a session', sum(1 for qs in open_rows.values() for s, _ in qs if s is None), 0],
    ])


def main() -> None:
    sys.stdout.reconfigure(encoding='utf-8', newline='\n')
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--with', dest='refs', action='append', default=[], metavar='REF')
    commands = parser.add_subparsers(dest='command')
    commands.add_parser('texts').add_argument('--top', type=int)
    commands.add_parser('sessions')
    commands.add_parser('session').add_argument('id')
    commands.add_parser('finish')
    args = parser.parse_args()
    rows = catalog(args.refs)
    if args.command is None:
        print_families(rows)
        return
    sessions = Sessions((Path(__file__).parent / 'sessions.toml').read_text(encoding='utf-8'))
    match args.command:
        case 'texts':
            print_texts(rows, sessions, args.top)
        case 'sessions':
            print_sessions(rows, sessions)
        case 'session':
            print_session(rows, sessions, args.id)
        case 'finish':
            print_finish(rows, sessions)


if __name__ == '__main__':
    main()
