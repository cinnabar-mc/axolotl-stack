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
import queue
import re
import subprocess
import time
from pathlib import Path

import slot

HERE = Path(__file__).resolve().parent
VANILLA = HERE.parents[1] / 'crates/unastar-data/data/vanilla_bp/behavior_pack'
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


def changed(changes: list[list[str]]) -> dict[str, str]:
    """Definitions of the vanilla pack with one value of theirs replaced: `[path in the pack, key, JSON value]`."""
    files: dict[str, str] = {}
    for path, key, value in changes:
        text = files.get(path) or (VANILLA / path).read_text(encoding='utf-8')
        files[path], found = re.subn(rf'("{re.escape(key)}"\s*:\s*)[^\s,{{}}\[\]]+', lambda match: match[1] + value, text)
        if found != 1:
            raise SystemExit(f'{key} is {found} times in {path}: only a value that is there once can be changed')
    return files


def find(name: str) -> Path:
    path = Path(name)
    path = path if path.suffix == '.js' else HERE / 'scenarios' / f'{name}.js'
    if not path.is_file():
        raise SystemExit(f'no scenario file {path}')
    return path.resolve()


def distinct(paths: list[Path]) -> None:
    """Arenas and the result are named after the file: two of one name would replace each other."""
    seen: dict[str, Path] = {}
    for path in paths:
        if path.stem in seen:
            raise SystemExit(f'two scenario files are named {path.stem}: {seen[path.stem]} and {path}. Rename one or play them apart')
        seen[path.stem] = path


class Watch:
    """What the console of a run told so far."""

    def __init__(self):
        self.joiner = Joiner()
        self.rows: list[dict] = []
        self.trouble: list[str] = []
        self.end: dict | None = None

    def take(self, line: str) -> bool:
        """Whether the run is over with this line."""
        if row := self.joiner.feed(line):
            self.rows.append(row)
            if 'done' in row:
                self.end = row
            if 'failed' in row:
                self.trouble.append(f'failed: {row["failed"]}')
            return 'done' in row or 'failed' in row
        if not LINE.search(line) and SCRIPT_ERROR.search(line):
            self.trouble.append(line)
            return 'failed to create context' in line or 'requested invalid' in line or 'main.js]' in line
        return False

    def result(self) -> dict:
        """`planned` is None when the probe did not get as far as to say it. `complete`: every planned arena
        played to its end. `failed`: arena to what was wrong with it, those never reached too."""
        arenas = assemble(self.rows)
        planned = next((row['planned'] for row in self.rows if 'planned' in row), None)
        failed = {}
        for name in planned or arenas:
            arena = arenas.get(name)
            if wrong := ['did not start'] if arena is None else arena['errors'] + ['did not end'] * (arena['ticks'] is None):
                failed[name] = wrong
        ended = all(name in arenas and arenas[name]['ticks'] is not None for name in planned or ())
        return {'complete': bool(self.end and planned and ended), 'planned': planned, 'failed': failed,
                'trouble': self.trouble, 'server_ticks': (self.end or {}).get('ticks'), 'arenas': arenas}


def run(args) -> int:
    paths = [find(name) for name in args.scenarios]
    distinct(paths)
    runtime = slot.use(args.slot, args.port, args.version)
    stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    name = '+'.join(path.stem for path in paths)
    out = args.out or runtime.CAPTURES / 'gametest' / f'{name}-{stamp}.json'
    log = out.with_suffix('.log')
    options = {'together': args.together, 'spacing': 96, 'settle': 20, 'limit': args.limit, 'only': args.only, 'wait': args.wait or int(bool(args.observer))}
    session = slot.Session(runtime, log, {'gametest': (MODULES, {**plan(paths, options), **changed(args.change)})}, keep_world=args.keep_world)
    watch = Watch()
    began = time.monotonic()
    booted = played = None
    # Whatever ends the run, what was seen until then is written.
    try:
        with session as bds:
            booted = time.monotonic()
            try:
                play(bds, watch, runtime, args, out.with_suffix(''))
            finally:
                played = time.monotonic()
    except runtime.Busy as error:
        raise SystemExit(f'{error}. Nothing was played or changed') from None
    except (Exception, KeyboardInterrupt) as error:
        if booted is None:
            for line in session.bds.history:
                watch.take(line)
        watch.trouble.append(f'{type(error).__name__}: {error}')
    ended = time.monotonic()
    booted = booted or ended
    played = played or ended
    clock = {'boot': booted - began, 'play': played - booted, 'stop': ended - played, 'whole': ended - began}
    result = {'bds': args.version, 'modules': MODULES, 'changed': args.change, 'played': stamp, 'seconds': {k: round(v, 1) for k, v in clock.items()},
              **watch.result()}
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, separators=(',', ':')), encoding='utf-8')
    arenas = result['arenas']
    ticks = sum(arena['ticks'] or 0 for arena in arenas.values())
    print(f'{out} ({out.stat().st_size // 1024} KB)\n{len(arenas)} arenas, {ticks} arena ticks in {result["server_ticks"]} server ticks; seconds: {result["seconds"]}')
    for name, wrong in result['failed'].items():
        print(f'! {name}: ' + ' | '.join(wrong))
    for line in result['trouble']:
        print(f'! {line}')
    if not result['complete']:
        print(f'! {"not complete" if arenas else "nothing played"} (log {log})')
    return int(bool(result['failed'] or result['trouble'] or not result['complete']))


def play(bds, watch: Watch, runtime, args, folder: Path) -> None:
    """Feeds `watch` until the run is over. The observer, if one is wanted, records into `folder`."""
    observer = None
    try:
        if args.observer:
            folder.mkdir(parents=True, exist_ok=True)
            with (folder / 'observer.log').open('w', encoding='utf-8') as told:
                observer = subprocess.Popen([str(args.observer), *runtime.CLIENT_ADDRESS, '--name', 'Observer',
                                             '--capture-dir', str(folder)], stdout=told, stderr=subprocess.STDOUT)
        for line in follow(bds, args.timeout, observer):
            if watch.take(line):
                break
    finally:
        if observer:
            observer.terminate()
            observer.wait(timeout=10)


def follow(bds, timeout: float, observer=None):
    """Console lines from the start on, until BDS or the observer ends or `timeout` seconds pass."""
    yield from list(bds.history)
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        # Asked before the wait for a line: what they printed last is still read.
        stopped, left = bds.process.poll(), observer and observer.poll()
        try:
            yield bds.lines.get(timeout=0.5)
            # A busy console never has a quiet moment: with the observer gone, only what waits is read.
            while left is not None and not bds.lines.empty():
                yield bds.lines.get_nowait()
        except queue.Empty:
            pass
        else:
            if left is None:
                continue
        if stopped is not None:
            raise RuntimeError(f'BDS exited with {stopped} (log {bds.log_path})')
        if left is not None:
            raise RuntimeError(f'the observer exited with {left} before the run was over (see its observer.log)')
    raise TimeoutError(f'not done after {timeout:.0f} s (log {bds.log_path})')


def show(args) -> int:
    """The arenas as text: every event and note, and the wanted fields of the tracks."""
    fields = args.fields.split(',')
    result = json.loads(args.file.read_text(encoding='utf-8'))
    if not result.get('complete', True):
        print('! not complete: ' + ' | '.join(result['trouble'] or result['failed']))
    for name, arena in result['arenas'].items():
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
    p.add_argument('--wait', type=int, default=0, help='begin when so many clients that you started have joined')
    p.add_argument('--change', nargs=3, action='append', default=[], metavar=('FILE', 'KEY', 'VALUE'), help='play with one value of a vanilla definition replaced')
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
