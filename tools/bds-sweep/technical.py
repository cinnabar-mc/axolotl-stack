"""Contraptions on BDS 1.26.51, tick by tick (findings: docs/research/technical-bds-1.26.51.md).

    python tools/bds-sweep/technical.py run GROUP [GROUP ...] [--repeat 2] [--player]
    python tools/bds-sweep/technical.py show FILE [KEY ...]
    python tools/bds-sweep/technical.py fixture GROUP [FILE FILE] [--method TEXT]

`run` puts `technical/main.js` and one group of `technical/scenarios/` as a behaviour pack into a
fresh flat world of plain BDS (no Endstone, no client unless a group needs one), waits until every
scenario is played and writes `<runtime>/captures/technical/GROUP-<UTC>.json`: per scenario the rows
`[tick, what, value]` of everything that changed. A refused command is an `errors` line of its
scenario. With `--repeat 2` the group is played on two worlds and what differs is printed.
`fixture` commits two runs of a group as `crates/unastar-data/data/measured/technical/GROUP.json`:
`rows` are those both runs share, `only` the rows of the one and of the other.

The runner waits until 4 GB can still be committed: the machine is shared.
"""

from __future__ import annotations

import argparse
import ctypes
import datetime as dt
import hashlib
import importlib.util
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import le_nbt  # noqa: E402
from le_nbt import BYTE, COMPOUND, FLOAT, INT, LIST, LONG, STRING  # noqa: E402

HERE = Path(__file__).resolve().parent / 'technical'
REPO = Path(__file__).resolve().parents[2]
LEVEL = 'bds-sweep-technical'
VANILLA = REPO / 'crates/unastar-data/data/vanilla_bp/behavior_pack/entities'
MEASURED = REPO / 'crates/unastar-data/data/measured/technical'
API = '2.0.0'
CLIENT = Path(os.environ.get('BDS_SWEEP_BIN', REPO / 'target' / 'debug')).resolve() / 'bds-sweep-client.exe'
# BDS refuses a second login from one address right after another.
LOGIN_GAP_S = 7.0
# Each client comes from a loopback address of its own, so the first logins need not wait.
FIRST_LOGINS_GAP_S = 0.5
LINE = re.compile(r'TECH (\d+) (\d+)/(\d+) (.*)$')


def headroom() -> float:
    """GB Windows can still commit."""
    class Status(ctypes.Structure):
        _fields_ = [('length', ctypes.c_ulong), ('load', ctypes.c_ulong),
                    *((name, ctypes.c_ulonglong) for name in 'tp ap tc ac tv av x'.split())]
    status = Status()
    status.length = ctypes.sizeof(status)
    ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status))
    return status.ac / 2**30


def wait_for_memory(needed: float = 4.0, timeout: float = 900.0) -> None:
    deadline = time.monotonic() + timeout
    while headroom() < needed:
        if time.monotonic() > deadline:
            raise RuntimeError(f'less than {needed} GB free for {timeout:.0f} s')
        time.sleep(3)


def structure(size: tuple[int, int, int], blocks: list[tuple], entities: list) -> bytes:
    """An `.mcstructure` of `blocks` (name, block actor data, for a command block where it faces), in its order (z fastest, x slowest)."""
    palette = (COMPOUND, [('block_palette', (LIST, (COMPOUND, [
        [('name', (STRING, f'minecraft:{name}')), ('states', (COMPOUND, [('facing_direction', (INT, facing[0]))] if facing else [])),
         ('version', (INT, 18163713))] for name, _, *facing in blocks]))),
        ('block_position_data', (COMPOUND, [
            (str(i), (COMPOUND, [('block_entity_data', data)])) for i, (_, data, *_) in enumerate(blocks) if data]))])
    root = (COMPOUND, [
        ('format_version', (INT, 1)), ('size', (LIST, (INT, list(size)))),
        ('structure', (COMPOUND, [
            ('block_indices', (LIST, (LIST, [(INT, list(range(len(blocks)))), (INT, [-1] * len(blocks))]))),
            ('entities', (LIST, (COMPOUND, entities))),
            ('palette', (COMPOUND, [('default', palette)]))])),
        ('structure_world_origin', (LIST, (INT, [0, 0, 0])))])
    return le_nbt.write('', root)


def command_block(kind: str, line: str, auto: bool = True, delay: int = 0, facing: int = 1) -> tuple[str, tuple, int]:
    """A command block, and where it faces (up). Unless `auto` it needs power; `delay` ticks pass before it runs, a repeating one between its runs."""
    mode = {'command_block': 0, 'repeating_command_block': 1, 'chain_command_block': 2}[kind]
    values = [('Command', STRING, line), ('CustomName', STRING, ''), ('ExecuteOnFirstTick', BYTE, 1),
              ('LPCommandMode', INT, mode), ('LPCondionalMode', BYTE, 0), ('LPRedstoneMode', BYTE, int(not auto)),
              ('LastExecution', LONG, 0), ('LastOutput', STRING, ''), ('SuccessCount', INT, 0), ('TickDelay', INT, delay),
              ('TrackOutput', BYTE, 0), ('Version', INT, 38), ('auto', BYTE, int(auto)), ('conditionMet', BYTE, 0),
              ('conditionalMode', BYTE, 0), ('id', STRING, 'CommandBlock'), ('isMovable', BYTE, 1),
              ('powered', BYTE, 0), ('x', INT, 0), ('y', INT, 0), ('z', INT, 0)]
    return kind, (COMPOUND, [(name, (tag, value)) for name, tag, value in values]), facing


def command_cart(line: str) -> list:
    """A command block minecart in the middle of its block."""
    return [('identifier', (STRING, 'minecraft:command_block_minecart')),
            ('Pos', (LIST, (FLOAT, [0.5, 0.35, 0.5]))), ('Rotation', (LIST, (FLOAT, [0.0, 0.0]))),
            ('Command', (STRING, line)), ('CustomName', (STRING, '')), ('LastExecution', (LONG, 0)), ('LastOutput', (STRING, '')),
            ('SuccessCount', (INT, 0)), ('TickDelay', (INT, 0)), ('TrackOutput', (BYTE, 0)), ('Version', (INT, 38)),
            ('ExecuteOnFirstTick', (BYTE, 1)), ('Ticking', (BYTE, 1)), ('CurrentTickCount', (INT, 0))]


def extras(plan: Path) -> dict:
    """What a group brings besides its scenarios (`extras()` of the Python file beside it): `functions`,
    `tick` (functions run every tick), `blocks` and `carts` (structures of command blocks, bottom up, each
    (kind, line) and more of `command_block`, and of a command block minecart), `summonable` (actors BDS lets nobody summon, which the scenarios may make), `changed` (actors whose definition a function changes), `actors` (structures of one actor each, by kind), `shared` (data for the scenarios), `console` (lines typed some seconds after
    the cells loaded), `players` (names of scripted clients the scenarios wait for), `properties` and `restart` (the server is
    stopped at the group's `options.stop` tick, and a second session reads on from its first; with `back` its players join again, with `kill` the server is
    killed there instead of stopped)."""
    source = plan.with_suffix('.py')
    if not source.exists():
        return {}
    spec = importlib.util.spec_from_file_location(source.stem, source)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.extras()


def vanilla(kind: str) -> dict:
    """The game's own definition of an actor, comments left out."""
    file = VANILLA / f'{kind}.json'
    if not file.exists():
        file = next(path for path in VANILLA.glob('*.json') if f'"identifier": "minecraft:{kind}"' in path.read_text(encoding='utf-8'))
    text = file.read_text(encoding='utf-8')
    text = re.sub(r'/\*.*?\*/', '', text, flags=re.S)
    return json.loads(re.sub(r'(?m)(^|[\s,{\[])//[^\n]*$', r'\1', text))


def install(world: Path, plan: Path, more: dict) -> None:
    """The probe and its plan as a behaviour pack of `world`."""
    pack = world / 'behavior_packs' / 'technical'
    shutil.rmtree(pack, ignore_errors=True)
    (pack / 'scripts').mkdir(parents=True)
    for script in HERE.glob('*.js'):
        shutil.copyfile(script, pack / 'scripts' / script.name)
    shutil.copyfile(plan, pack / 'scripts' / 'plan.js')
    (pack / 'scripts' / 'shared.js').write_text(f'export const shared = {json.dumps(more.get("shared", {}))};\n',
                                                encoding='utf-8')
    for name, lines in more.get('functions', {}).items():
        file = pack / 'functions' / 'tech' / f'{name}.mcfunction'
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text('\n'.join(lines) + '\n', encoding='utf-8')
    for kind in more.get('summonable', []):
        # The game's own definition with nothing changed but that a script may make the actor.
        whole = vanilla(kind)
        whole['minecraft:entity']['description']['is_summonable'] = True
        (pack / 'entities').mkdir(exist_ok=True)
        (pack / 'entities' / f'{kind}.json').write_text(json.dumps(whole), encoding='utf-8')
    for kind, change in more.get('changed', {}).items():
        whole = vanilla(kind)
        change(whole['minecraft:entity'])
        (pack / 'entities').mkdir(exist_ok=True)
        (pack / 'entities' / f'{kind}.json').write_text(json.dumps(whole), encoding='utf-8')
    if more.get('tick'):
        (pack / 'functions' / 'tick.json').write_text(
            json.dumps({'values': [f'tech/{name}' for name in more['tick']]}), encoding='utf-8')
    saved = {name: structure((1, len(lines), 1), [command_block(*line) for line in lines], [])
             for name, lines in more.get('blocks', {}).items()}
    saved |= {name: structure((1, 1, 1), [('activator_rail', None)], [command_cart(line)])
              for name, line in more.get('carts', {}).items()}
    # An actor /summon refuses comes out of a structure.
    saved |= {name: structure((1, 1, 1), [('air', None)], [[('identifier', (STRING, f'minecraft:{kind}')), ('Pos', (LIST, (FLOAT, [0.5, 0.0, 0.5]))),
                                                               ('Rotation', (LIST, (FLOAT, [0.0, 0.0])))]]) for name, kind in more.get('actors', {}).items()}
    for name, data in saved.items():
        (pack / 'structures' / 'tech').mkdir(parents=True, exist_ok=True)
        (pack / 'structures' / 'tech' / f'{name}.mcstructure').write_bytes(data)
    ids = [str(uuid.uuid5(uuid.NAMESPACE_URL, f'technical-{part}')) for part in ('pack', 'script')]
    manifest = {
        'format_version': 2,
        'header': {'name': 'technical', 'description': 'probe', 'uuid': ids[0], 'version': [1, 0, 0],
                   'min_engine_version': [1, 21, 0]},
        'modules': [{'type': 'script', 'language': 'javascript', 'uuid': ids[1], 'version': [1, 0, 0],
                     'entry': 'scripts/main.js'},
                    *([{'type': 'data', 'uuid': str(uuid.uuid5(uuid.NAMESPACE_URL, 'technical-data')), 'version': [1, 0, 0]}]
                      if more.get('summonable') or more.get('changed') else [])],
        'dependencies': [{'module_name': '@minecraft/server', 'version': API}],
    }
    (pack / 'manifest.json').write_text(json.dumps(manifest), encoding='utf-8')
    (world / 'world_behavior_packs.json').write_text(
        json.dumps([{'pack_id': ids[0], 'version': [1, 0, 0]}]), encoding='utf-8')


def collect(lines: list[str]) -> list[dict]:
    """The probe's rows out of console lines (long rows come in parts)."""
    parts: dict[str, dict[int, str]] = {}
    rows = []
    for line in lines:
        match = LINE.search(line)
        if not match:
            continue
        key, part, total, text = match[1], int(match[2]), int(match[3]), match[4]
        mine = parts.setdefault(key, {})
        mine[part] = text
        if len(mine) == total:
            rows.append(json.loads(''.join(mine[n] for n in range(1, total + 1))))
            del parts[key]
    return rows


def follow(bds: bds_runtime.Bds, until: str, timeout: float, clients: list[subprocess.Popen], captures: Path) -> None:
    """Waits for a console line that matches `until` and does what the scenarios ask of the runner meanwhile:
    `["console", LINE]` types a line, `["join", NAME]` logs a client in (its `n`th identity with `["join", NAME, n]`)."""
    if any(re.search(until, line) for line in bds.history):
        return
    deadline = time.monotonic() + timeout
    last_login = 0.0
    while time.monotonic() < deadline:
        try:
            line = bds.lines.get(timeout=0.5)
        except queue.Empty:
            if bds.process and bds.process.poll() is not None:
                raise RuntimeError(f'BDS exited with {bds.process.returncode} (log {bds.log_path})') from None
            continue
        bds.history.append(line)
        for row in collect([line]):
            if 'ask' not in row:
                continue
            what, *rest = row['ask']
            if what == 'console':
                bds.command(rest[0])
            elif what == 'join':
                time.sleep(max(0.0, last_login + LOGIN_GAP_S - time.monotonic()))
                clients.append(join(rest[0], rest[1] if len(rest) > 1 else len(clients), captures))
                last_login = time.monotonic()
        if re.search(until, line):
            return
    raise TimeoutError(f'BDS console did not print /{until}/ within {timeout}s')


def join(name: str, n: int, captures: Path) -> subprocess.Popen:
    """A scripted client with a fixed identity; its packets are kept in `captures/NAME`."""
    captures.mkdir(parents=True, exist_ok=True)
    log = (captures / f'{name}.log').open('a', encoding='utf-8')
    return subprocess.Popen([str(CLIENT), '--addr', bds_runtime.ADDR, '--name', name, '--capture-dir',
                             str(captures / name), '--uuid', f'11111111-2222-4333-8444-66666666660{n}', '--from', f'127.0.0.{n + 2}'],
                            cwd=REPO, stdout=log, stderr=subprocess.STDOUT)


def type_later(bds: bds_runtime.Bds, lines: list[tuple[float, str]]) -> None:
    started = time.monotonic()
    for after, line in lines:
        time.sleep(max(0.0, started + after - time.monotonic()))
        bds.command(line)


def serve(properties: dict, log: Path, more: dict, until: str, timeout: float, group: str, stamp: str) -> None:
    """One start of BDS on the world as it is, stopped once it printed `until`."""
    clients: list[subprocess.Popen] = []
    with bds_runtime.Bds(properties, log, endstone=False) as bds:
        try:
            for n, name in enumerate(more.get('players', [])):
                time.sleep(FIRST_LOGINS_GAP_S if n else 0)
                clients.append(join(name, n, log.parent / f'{group}-{stamp}'))
            if more.get('console'):
                bds.wait_for(r'"(loaded|failed)":', timeout)
                threading.Thread(target=type_later, args=(bds, more['console']), daemon=True).start()
            follow(bds, until, timeout, clients, log.parent / f'{group}-{stamp}')
            if more.get('kill') and '"stop"' in until and bds.process:
                bds.process.kill()
                bds.process.wait()
        finally:
            if '"stop"' not in until:
                time.sleep(0.5)
                for client in clients:
                    client.terminate()
                    client.wait(timeout=10)
    for client in clients:
        client.terminate()


def gather(cases: dict, log: Path, suffix: str = '') -> None:
    """Adds a log's scenarios to `cases`."""
    for row in collect(log.read_text(encoding='utf-8').splitlines()):
        if 'failed' in row:
            raise RuntimeError(f'{row["failed"]} (log {log})')
        if 'key' in row:
            case = cases.setdefault(row['key'] + suffix, {'rows': []})
            case['rows'] += row['rows']
            if row['errors']:
                case.setdefault('errors', []).extend(row['errors'])
        elif 'tick' in row:
            cases.setdefault('last tick', {'rows': [[0, 'tick', 0]]})['rows'][0][2] = row['tick']


def play(group: str, timeout: float, overrides: dict | None = None, label: str = '') -> Path:
    """One session of one group on a fresh world; its files are called after `label` or the group."""
    wait_for_memory()
    stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    out = bds_runtime.RUNTIME / 'captures' / 'technical'
    out.mkdir(parents=True, exist_ok=True)
    if bds_runtime.bds_processes():
        raise RuntimeError(f'a BDS runs from {bds_runtime.SERVER}: one session at a time')
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    shutil.rmtree(world, ignore_errors=True)
    world.mkdir(parents=True)
    plan = HERE / 'scenarios' / f'{group}.js'
    more = extras(plan)
    install(world, plan, more)
    properties = bds_runtime.base_properties(LEVEL, **{
        'level_type': 'FLAT', 'gamemode': 'survival', 'difficulty': 'normal', 'view_distance': 6, 'tick_distance': 4,
        'content_log_console_output_enabled': 'true', 'content_log_file_enabled': 'false', 'max_players': 8,
        **more.get('properties', {}), **(overrides or {})})
    name = label or group
    log = out / f'{name}-{stamp}.log'
    cases: dict = {}
    try:
        if more.get('restart'):
            # Sessions after the second one are the second one again.
            for session in range(1, more.get('sessions', 2) + 1):
                until = r'"stop":true' if session == 1 else r'"(done|failed)":'
                more['shared'] = {**more.get('shared', {}), 'session': min(session, 2)}
                install(world, plan, more)
                part = log.with_name(f'{name}-{stamp}-{session}.log')
                serve(properties, part, more if session == 1 or more.get('back') else {}, until, timeout, f'{name}@{session}' if more.get('back') else name, stamp)
                gather(cases, part, f'@{session}')
                # What a group does to the world while the server is down, and what it reads out of it in the end.
                if hook := more.get('between' if session == 1 else 'after'):
                    cases[f'world@{session}'] = {'rows': [[0, what, value] for what, value in hook(world).items()]}
        else:
            serve(properties, log, more, r'"(done|failed)":', timeout, name, stamp)
            gather(cases, log)
            if hook := more.get('after'):
                cases['world'] = {'rows': [[0, what, value] for what, value in hook(world).items()]}
    finally:
        shutil.rmtree(world, ignore_errors=True)
    file = out / f'{name}-{stamp}.json'
    file.write_text(json.dumps(cases, indent=1), encoding='utf-8')
    return file


def differing(one: dict, two: dict) -> list[str]:
    return [key for key in one if one[key]['rows'] != two.get(key, {}).get('rows')]


def show(file: Path, keys: list[str]) -> None:
    for key, case in json.loads(file.read_text(encoding='utf-8')).items():
        if keys and not any(key.startswith(wanted) for wanted in keys):
            continue
        print(f'== {key}')
        for line in case.get('errors', []):
            print(f'  ! {line}')
        by_tick: dict = {}
        for tick, what, value in case['rows']:
            by_tick.setdefault(tick, []).append(f'{what}={value if isinstance(value, str) else json.dumps(value)}')
        for tick, texts in by_tick.items():
            print(f'  {tick:>4} ' + ' | '.join(texts))


def thin(rows: list) -> list:
    """Without the ticks in which an entity only went on moving: a moving entity is kept every tenth tick,
    and when it appears, stops being there or carries something else."""
    kept, last = [], {}
    for row in rows:
        tick, what, value = row
        if '#' in what and value and what in last and isinstance(tick, int):
            before, was = last[what]
            if tick - before < 10 and was and value[6:] == was[6:]:
                continue
        last[what] = (tick, value)
        kept.append(row)
    return kept


def fixture(group: str, one: Path, two: Path, whole: bool, method: str, leave_out: str = '', without: str = '') -> None:
    """Commits two runs of a group and lists them in the manifest of the measured tables."""
    import summarize
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in (one, two))
    if first.keys() != second.keys():
        raise SystemExit('the runs hold different scenarios')
    if without:
        first, second = ({key: case for key, case in run.items() if not re.fullmatch(without, key)} for run in (first, second))
        method += f' (without the scenarios {without}, which did not play as meant)'
    if broken := [key for run in (first, second) for key, case in run.items() if case.get('errors')]:
        raise SystemExit(f'scenarios with refused commands: {sorted(set(broken))}')
    if leave_out:
        for case in (case for run in (first, second) for case in run.values()):
            case['rows'] = [row for row in case['rows'] if not re.fullmatch(leave_out, row[1])]
    cases = {}
    for key in first:
        a, b = (run[key]['rows'] if whole or key.startswith(('corrections: ', 'wire: ')) else thin(run[key]['rows']) for run in (first, second))
        shared = {json.dumps(row) for row in a} & {json.dumps(row) for row in b}
        rest = [[row for row in rows if json.dumps(row) not in shared] for rows in (a, b)]
        cases[key] = {'rows': [row for row in a if json.dumps(row) in shared],
                      **({'only': rest} if any(rest) else {})}
    MEASURED.mkdir(parents=True, exist_ok=True)
    lines = [f'  {json.dumps(key)}: {json.dumps(case, separators=(",", ":"))}' for key, case in cases.items()]
    text = '{\n "cases": {\n' + ',\n'.join(lines) + '\n }\n}\n'
    file = MEASURED / f'{group}.json'
    file.write_bytes(text.encode())
    entry = {
        'source': 'bds_sweep', 'bds_version': summarize.BDS_VERSION,
        'harness': f'tools/bds-sweep (technical.py) at {summarize.harness_revision()}',
        'sweeps': [{'dir': path.stem, 'items': len(cases)} for path in (one, two)],
        'files': [{'path': f'technical/{group}.json', 'rows': len(cases),
                   'sha256': hashlib.sha256(text.encode()).hexdigest()}],
    }
    manifest = json.loads((summarize.MEASURED / 'manifest.json').read_text(encoding='utf-8'))['families']
    old = manifest.get('technical', {})
    methods = dict(part.split(': ', 1) for part in old.get('method', '').split(' // ') if ': ' in part)
    methods[group] = method or methods.get(group, '')
    entry['files'] = sorted([f for f in old.get('files', []) if f['path'] != entry['files'][0]['path']] + entry['files'],
                            key=lambda f: f['path'])
    names = {path.stem for path in (one, two)}
    entry['sweeps'] = sorted([s for s in old.get('sweeps', []) if s['dir'].rsplit('-', 1)[0] != group and s['dir'] not in names]
                             + entry['sweeps'], key=lambda s: s['dir'])
    entry['method'] = ' // '.join(f'{name}: {text}' for name, text in sorted(methods.items()))
    summarize.update_manifest('technical', entry)
    print(f'{group}: {len(cases)} scenarios, {sum("only" in c for c in cases.values())} differ between the runs, '
          f'{len(text) // 1024} KB')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='action', required=True)
    p = sub.add_parser('run')
    p.add_argument('groups', nargs='+')
    p.add_argument('--repeat', type=int, default=1)
    p.add_argument('--timeout', type=float, default=240)
    p.add_argument('--property', action='append', default=[], help='KEY=VALUE for server.properties')
    p.add_argument('--label', default='', help='name of the output files (the group without it)')
    p = sub.add_parser('show')
    p.add_argument('file', type=Path)
    p.add_argument('keys', nargs='*')
    p = sub.add_parser('fixture')
    p.add_argument('group')
    p.add_argument('files', nargs='*', type=Path, help='two runs (the last two without it)')
    p.add_argument('--whole', action='store_true', help='keep every tick of moving entities')
    p.add_argument('--without', default='', help='scenarios of these names (a regular expression) stay out, and the method says so')
    p.add_argument('--leave-out', default='', help='rows of these names (a regular expression) stay out of the fixture')
    p.add_argument('--method', default='', help='what the group plays, for the manifest')
    args = parser.parse_args()
    if args.action == 'show':
        show(args.file, args.keys)
    elif args.action == 'fixture':
        runs = [path for path in (bds_runtime.RUNTIME / 'captures' / 'technical').glob(f'{args.group}-*.json')
                if re.fullmatch(rf'{args.group}-\d{{8}}T\d{{6}}Z', path.stem)]
        fixture(args.group, *(args.files or sorted(runs)[-2:]), args.whole, args.method, args.leave_out, args.without)
    else:
        for group in args.groups:
            files = [play(group, args.timeout, dict(p.split('=', 1) for p in args.property), args.label) for _ in range(args.repeat)]
            print(*files, sep='\n')
            runs = [json.loads(file.read_text(encoding='utf-8')) for file in files]
            errors = sum(len(case.get('errors', [])) for run in runs for case in run.values())
            print(f'{group}: {len(runs[0])} scenarios, {errors} errors'
                  + (f', differing: {differing(*runs[:2]) or "none"}' if len(runs) > 1 else ''))


if __name__ == '__main__':
    main()
