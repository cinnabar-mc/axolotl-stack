"""Plays script scenarios side by side on one BDS and writes what they saw as JSON (README.md).

    python tools/bds-gametest/harness.py --slot DIR --port N run SCENARIO [SCENARIO ...] [--only REGEX]
    python tools/bds-gametest/harness.py show FILE [ARENA] [--fields pos,hp] [--every N]

SCENARIO is a file of `scenarios/` by its name, or a path. The result goes to
`<slot>/captures/<version>/gametest/NAME-<UTC>.json` (`--out` for another file).
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import subprocess
import time
from pathlib import Path

import slot

HERE = Path(__file__).resolve().parent
MODULES = {'@minecraft/server': 'beta', '@minecraft/server-gametest': 'beta'}
LINE = re.compile(r'GT (\d+) (\d+)/(\d+) (.*)$')
# What BDS itself says about a script that does not load or throws.
SCRIPT_ERROR = re.compile(r'\bERROR\].*\[Scripting\]|\[Scripting\].*(?:error|failed)', re.I)


class Joiner:
    """Rows out of console lines (long rows come in parts)."""

    def __init__(self):
        self.parts: dict[str, dict[int, str]] = {}

    def feed(self, line: str) -> dict | None:
        if not (match := LINE.search(line)):
            return None
        key, part, total, text = match[1], int(match[2]), int(match[3]), match[4]
        mine = self.parts.setdefault(key, {})
        mine[part] = text
        if len(mine) < total:
            return None
        del self.parts[key]
        return json.loads(''.join(mine[n] for n in range(1, total + 1)))


def assemble(rows: list[dict]) -> dict:
    """`{arena: {phase, ticks, tracks, events, notes, errors}}`. A track is `{field: [[tick, value], ...]}`
    with a row where the value changed: it holds until the next one."""
    arenas: dict[str, dict] = {}
    phase: dict = {}
    for row in rows:
        if 'phase' in row:
            phase = row['phase']
            for name in row['arenas']:
                arenas[name] = {'phase': phase, 'ticks': None, 'tracks': {}, 'events': [], 'notes': [], 'errors': []}
        elif 'arena' in row:
            arena = arenas[row['arena']]
            for tick, label, field, value in row['rows']:
                arena['tracks'].setdefault(label, {}).setdefault(field, []).append([tick, value])
            for key in ('events', 'notes', 'errors'):
                arena[key] += row[key]
            if 'ticks' in row:
                arena['ticks'] = row['ticks']
    return arenas


def value_at(track: list, tick: int):
    """What a field of a track was at `tick`."""
    found = None
    for at, value in track:
        if at > tick:
            break
        found = value
    return found


def plan(paths: list[Path], options: dict) -> dict[str, str]:
    """The pack's scripts: the probe, the scenario files and the list of what to play."""
    files = {f'scripts/{path.name}': path.read_text(encoding='utf-8') for path in (HERE / 'pack').glob('*.js')}
    lines, merged = [], []
    for n, path in enumerate(paths):
        # A scenario file may import what lies beside it, and the probe as '../arena.js'.
        for near in path.parent.glob('*.js'):
            files[f'scripts/set{n}/{near.name}'] = near.read_text(encoding='utf-8')
        lines.append(f"import {{ scenarios as set{n} }} from './set{n}/{path.name}';")
        merged.append(f'...Object.entries(set{n}).map(([name, one]) => [{json.dumps(path.stem)} + " " + name, one])')
    lines += [f'export const options = {json.dumps(options)};',
              f'export const scenarios = Object.fromEntries([{", ".join(merged)}]);']
    files['scripts/plan.js'] = '\n'.join(lines) + '\n'
    return files


def find(name: str) -> Path:
    path = Path(name)
    path = path if path.suffix == '.js' else HERE / 'scenarios' / f'{name}.js'
    if not path.is_file():
        raise SystemExit(f'no scenario file {path}')
    return path.resolve()


def run(args) -> int:
    runtime = slot.use(args.slot, args.port, args.version)
    paths = [find(name) for name in args.scenarios]
    stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    name = '+'.join(path.stem for path in paths)
    out = args.out or runtime.CAPTURES / 'gametest' / f'{name}-{stamp}.json'
    log = out.with_suffix('.log')
    options = {'together': args.together, 'spacing': 96, 'settle': 20, 'limit': args.limit, 'only': args.only, 'wait': int(bool(args.observer))}
    began = time.monotonic()
    session = slot.Session(runtime, log, keep_world=args.keep_world)
    slot.new_world(runtime.SERVER, {'gametest': (MODULES, plan(paths, options))})
    rows: list[dict] = []
    joiner = Joiner()
    observer = None
    end: dict = {}
    trouble: list[str] = []
    with session as bds:
        booted = time.monotonic()
        try:
            if args.observer:
                folder = out.with_suffix('')
                folder.mkdir(parents=True, exist_ok=True)
                with (folder / 'observer.log').open('w', encoding='utf-8') as told:
                    observer = subprocess.Popen([str(args.observer), *runtime.CLIENT_ADDRESS, '--name', 'Observer',
                                                 '--capture-dir', str(folder)], stdout=told, stderr=subprocess.STDOUT)
            for line in follow(bds, args.timeout):
                if row := joiner.feed(line):
                    rows.append(row)
                    if 'done' in row or 'failed' in row:
                        end = row
                        break
                elif not LINE.search(line) and SCRIPT_ERROR.search(line):
                    trouble.append(line)
                    if 'failed to create context' in line or 'requested invalid' in line or 'main.js]' in line:
                        end = {'failed': line}
                        break
        finally:
            played = time.monotonic()
            if observer:
                observer.terminate()
                observer.wait(timeout=10)
    arenas = assemble(rows)
    clock = {'boot': booted - began, 'play': played - booted, 'stop': time.monotonic() - played, 'whole': time.monotonic() - began}
    result = {'bds': args.version, 'modules': MODULES, 'played': stamp, 'seconds': {k: round(v, 1) for k, v in clock.items()},
              'server_ticks': end.get('ticks'), 'arenas': arenas}
    out.write_text(json.dumps(result, separators=(',', ':')), encoding='utf-8')
    ticks = sum(arena['ticks'] or 0 for arena in arenas.values())
    print(f'{out} ({out.stat().st_size // 1024} KB)\n{len(arenas)} arenas, {ticks} arena ticks in {end.get("ticks")} server ticks; seconds: {result["seconds"]}')
    broken = {name: arena['errors'] for name, arena in arenas.items() if arena['errors'] or arena['ticks'] is None}
    for name, errors in broken.items():
        print(f'! {name}: ' + (' | '.join(errors) or 'did not end'))
    for line in [*trouble, *([f'failed: {end["failed"]}'] if 'failed' in end else [])]:
        print(f'! {line}')
    if not arenas:
        print(f'! nothing played (log {log})')
    return int(bool(broken or trouble or 'done' not in end or not arenas))


def follow(bds, timeout: float):
    """Console lines from the start on, until BDS ends or `timeout` seconds pass."""
    import queue
    yield from list(bds.history)
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            yield bds.lines.get(timeout=0.5)
        except queue.Empty:
            if bds.process and bds.process.poll() is not None:
                raise RuntimeError(f'BDS exited with {bds.process.returncode} (log {bds.log_path})') from None
    raise TimeoutError(f'not done after {timeout:.0f} s (log {bds.log_path})')


def show(args) -> int:
    """The arenas as text: every event and note, and the wanted fields of the tracks."""
    fields = args.fields.split(',')
    for name, arena in json.loads(args.file.read_text(encoding='utf-8'))['arenas'].items():
        if not re.search(args.arena, name):
            continue
        print(f'== {name} ({arena["phase"]["difficulty"]}, {arena["ticks"]} ticks)')
        lines = [(0, f'! {error}') for error in arena['errors']]
        lines += [(tick, f'{what} {json.dumps(value)}') for tick, what, value in arena['notes']]
        lines += [(tick, f'{what}: ' + ' '.join(f'{k}={v}' for k, v in row.items())) for tick, what, row in arena['events']
                  if re.search(args.events, what)]
        for label, track in arena['tracks'].items():
            for field, changes in track.items():
                if field in fields or field.split(' ')[0] in fields:
                    shown = -args.every
                    for tick, value in changes:
                        if tick - shown >= args.every:
                            lines.append((tick, f'{label} {field} {json.dumps(value)}'))
                            shown = tick
        for tick, text in sorted(lines, key=lambda line: line[0]):
            print(f'  {tick:>5} {text}')
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--slot', help='your BDS slot (or BDS_RUNTIME)')
    parser.add_argument('--port', type=int, help='its port (or BDS_PORT)')
    parser.add_argument('--version', default='1.26.71', help='of the BDS in the slot')
    sub = parser.add_subparsers(dest='action', required=True)
    p = sub.add_parser('run')
    p.add_argument('scenarios', nargs='+')
    p.add_argument('--only', default='', help='play the arenas whose name (`FILE NAME`, or `FILE NAME@2` of a repeated one) matches this regular expression')
    p.add_argument('--together', type=int, default=40, help='arenas played at once')
    p.add_argument('--limit', type=int, default=2400, help='ticks a scenario without `ticks` may take')
    p.add_argument('--timeout', type=float, default=300, help='seconds for the whole play')
    p.add_argument('--out', type=Path)
    p.add_argument('--keep-world', action='store_true')
    p.add_argument('--observer', type=Path, help='a bds-sweep-client that joins first and records every packet')
    p.set_defaults(act=run)
    p = sub.add_parser('show')
    p.add_argument('file', type=Path)
    p.add_argument('arena', nargs='?', default='')
    p.add_argument('--fields', default='hp,effect,rides,target')
    p.add_argument('--events', default='')
    p.add_argument('--every', type=int, default=1, help='ticks between two shown values of a field')
    p.set_defaults(act=show)
    args = parser.parse_args()
    return args.act(args)


if __name__ == '__main__':
    raise SystemExit(main())
