"""Play a recorded scene on another BDS version and say, block by block or item by item, whether it answers alike.

    BDS_RUNTIME=... BDS_PORT=... BDS_VERSION=1.26.71 BDS_VENV=... python tools/bds-sweep/replay.py SCENE [--from DIR ...]
    python tools/bds-sweep/replay.py script:NAME dimension:NAME ... --old-runtime DIR --old-tools DIR
    python tools/bds-sweep/replay.py --list

A scene is a sweep (`sweep.py`) whose 1.26.51 table is in `crates/unastar-data/data/measured/`. The new run is made
into a table of the same form (`summarize.py`, written elsewhere) and compared with it, cell by cell. `--from` takes
finished sweep directories instead of playing.

A `script:NAME` is a tick script (`scripts/NAME.txt`, `script.py`). Few of those have a table that a new run could be held
against, so 1.26.51 plays them again: `--old-runtime` is a slot of it (port `--old-port`), `--old-tools` holds a
`bds-sweep-client.exe` and `bds-extractor.exe` of protocol 2193. One server runs at a time: old, new, old, and new once more
when something differs, because what spawns by luck differs too (`replay_wire.py`). Their subject is the script. A `dimension:NAME` is a scene of
`dimensions.py` (`DIMENSIONS`), played the same way; there the console's answers and the saved blocks count as well.

`drops-chance` plays both versions too: 4,000 draws of every cell whose drops vary in the table (400 there), and of the blocks whose
loot table changed (`CHANGED_TABLES`), whose new counts are always written.

A session in which the server fell behind 20 ticks a second (`bds_runtime.kept_pace`) is played again, twice at most.

What comes out goes to `crates/bds-extractor/captures/<version>/replayed.jsonl`, up to three lines a scene, one for each
result, in place of the lines the scene had:

    {"scene", "old", "new", "result", "cells", "subjects"}

- `same`: every cell of these subjects (a block, an item) answers alike, and the comparison would have shown a change.
  Only this carries a checked row over.
- `differs`: `subjects` says for each what it was and what it is; the new cells are in `replayed/<scene>.json`.
- `luck`: nothing speaks for a change, but the numbers are too small to rule one out.

When is a cell alike? Values without chance have to be equal. Break times are read once a tick, so they may be one
tick off; below ten ticks that would hide a change of a tenth, which is `luck` unless every trial is equal. Counts
of chance are compared as two samples: `differs` when they would lie so far apart less than once in a thousand scenes,
`same` when a chance halved or doubled would have been noticed nine times in ten, else `luck`.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import replay_wire  # noqa: E402
import summarize  # noqa: E402
from sweep import state_key  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
OLD = '1.26.51'
SAME, DIFFERS, LUCK = 'same', 'differs', 'luck'
Verdict = tuple[str, str]
Cells = dict[str, dict[str, object]]


def exact(old, new) -> Verdict:
    return (SAME, '') if old == new else (DIFFERS, f'{json.dumps(old)} -> {json.dumps(new)}')


def ticks(old: dict, new: dict) -> Verdict:
    """Break times (`mining_ticks.json`): the ticks of each trial, and the wear."""
    if 'ticks' not in old or 'ticks' not in new:
        return exact(old, new)
    if old.get('wear') != new.get('wear') and None not in (old.get('wear'), new.get('wear')):
        return DIFFERS, f'wear {old["wear"]} -> {new["wear"]}'
    was, now = old['median'], new['median']
    if was is None or now is None:
        return exact(was, now)
    if abs(was - now) > 1:
        return DIFFERS, f'{was} -> {now} ticks'
    if was >= 10 or set(old['ticks']) == set(new['ticks']):
        return SAME, ''
    return LUCK, f'{old["ticks"]} -> {new["ticks"]} ticks'


def one_tick(old: int, new: int) -> Verdict:
    return (SAME, '') if abs(old - new) <= 1 else (DIFFERS, f'{old} -> {new} ticks')


def tail(z: float) -> float:
    """How often a normal value lies further than `z` from its mean."""
    return math.erfc(abs(z) / math.sqrt(2))


def counts(old: dict[str, int], new: dict[str, int], tests: int) -> Verdict:
    """Two samples of the same draw, `{outcome: times}`; `tests` cells are compared in the scene."""
    n, m = sum(old.values()), sum(new.values())
    limit = 0.001 / max(tests, 1)
    weak = []
    outcomes = sorted(old.keys() | new.keys())
    for outcome in outcomes:
        a, b = old.get(outcome, 0), new.get(outcome, 0)
        share = (a + b) / (n + m)
        spread = math.sqrt(share * (1 - share) * (1 / n + 1 / m))
        if spread and tail((a / n - b / m) / spread) < limit / len(outcomes):
            return DIFFERS, f'{outcome or "nothing"}: {a} of {n} -> {b} of {m}'
        # Would half as much, or twice as much (or as little of the rest), have been seen?
        part = min(share, 1 - share)
        if part and part / 2 < (Z_LIMIT + Z_POWER) * math.sqrt(part * (1 / n + 0.5 / m)):
            weak.append(outcome or 'nothing')
    return (LUCK, f'too few of {", ".join(weak[:4])}') if weak else (SAME, '')


# One in a thousand to call luck a change, nine in ten to notice a halved chance.
Z_LIMIT, Z_POWER = 3.29, 1.28


@dataclass
class Scene:
    """`sweeps`: argument lists for `sweep.py`; `kind`: what `summarize.py` calls it; `cells`: reads the table under
    a measured folder as `{subject: {cell: value}}`; `compare`: two values and the number of cells to a verdict."""
    sweeps: list[list[str]]
    kind: str
    cells: Callable[[Path], Cells]
    compare: Callable[[object, object, int], Verdict]
    note: str = ''
    extra: list[str] = field(default_factory=list)


def plain(function: Callable[[object, object], Verdict]) -> Callable[[object, object, int], Verdict]:
    return lambda old, new, _tests: function(old, new)


def table(name: str) -> Callable[[Path], Cells]:
    """A table `{subject: {cell: value}}`, or `{subject: value}` with one cell each."""
    def read(measured: Path) -> Cells:
        rows = json.loads((measured / name).read_text(encoding='utf-8'))
        return {subject: value if isinstance(value, dict) else {'': value} for subject, value in rows.items()}
    return read


def drops(measured: Path) -> Cells:
    cells: Cells = {}
    for path in sorted((measured / 'block_drops').glob('*.json')):
        block = json.loads(path.read_text(encoding='utf-8'))
        subject = cells.setdefault(block['block'], {})
        for case in block['cases']:
            for state in case['states']:
                for tool in case['tools']:
                    subject[f'{json.dumps(state, sort_keys=True)} {tool}'] = case.get('observed')
    return cells


def drop_counts(old, new, tests: int) -> Verdict:
    return exact(old, new) if old is None or new is None else counts(old, new, tests)


SCENES = {
    'mining': Scene([['mining', '--variants', 'effects'], ['mining', '--blocks', 'slice'],
                     ['mining', '--variants', 'held', '--trials', '1']], 'mining', table('mining_ticks.json'), plain(ticks)),
    'armor-slots': Scene([['armor-slots', '--items', 'all']], 'armor-slots', table('armor_slots.json'), plain(exact)),
    'armor-values': Scene([['armor-values']], 'armor-values', table('armor_values.json'), plain(exact)),
    'armor-wear': Scene([['armor-wear']], 'armor-wear', table('armor_wear.json'), plain(exact)),
    'attack': Scene([['attack', '--gamemode', 'survival']], 'attack', table('attack_damage.json'), plain(exact)),
    'fuel': Scene([['fuel', '--items', 'all']], 'fuel', table('fuel_burn_ticks.json'), plain(one_tick)),
    'drops': Scene([['drops', '--blocks', 'all', '--samples', '400']], 'drops', drops, drop_counts,
                   'the first state of every block; the table has all of them'),
}


def judge(scene: Scene, old: Cells, new: Cells) -> dict[str, dict[str, str]]:
    """`{result: {subject: what differs}}`. A subject only one version has is no answer to compare."""
    pairs = [(subject, cell) for subject in sorted(old.keys() & new.keys()) for cell in sorted(old[subject].keys() & new[subject].keys())]
    verdicts: dict[str, dict[str, list[str]]] = {}
    for subject, cell in pairs:
        result, why = scene.compare(old[subject][cell], new[subject][cell], len(pairs))
        verdicts.setdefault(subject, {}).setdefault(result, []).append(f'{cell}: {why}'.removeprefix(': ') if why else '')
    judged: dict[str, dict[str, str]] = {SAME: {}, DIFFERS: {}, LUCK: {}}
    for subject, results in verdicts.items():
        result = next(name for name in (DIFFERS, LUCK, SAME) if name in results)
        judged[result][subject] = '; '.join(results[result]) if result != SAME else ''
    return judged


def lines_of(name: str, judged: dict[str, dict[str, str]]) -> list[dict]:
    return [{'scene': name, 'old': OLD, 'new': bds_runtime.VERSION, 'result': result, 'count': len(subjects),
             'subjects': sorted(subjects) if result == SAME else subjects}
            for result, subjects in judged.items() if subjects]


# Scenes of `dimensions.py` that need nothing but themselves. `regions` is the Overworld, which has changed and is measured
# anew; `gateway` and `respawn` go on from the world of `end`.
DIMENSIONS = ('travel', 'answers', 'terrain', 'frames', 'travellers', 'pillars', 'links', 'kept', 'builds', 'forced', 'places', 'waits',
              'bubbles', 'stasis', 'pearl-chunk', 'pearl', 'rules', 'water', 'elsewhere', 'spawning', 'end', 'dragon', 'perch', 'bottles',
              'crystals', 'crystal-loss', 'dragon-far', 'egg', 'breeze', 'fight-record', 'shulker', 'compass', 'lights', 'buckets',
              'piglins', 'filters', 'caps', 'fortress', 'locate', 'beds', 'deaths', 'idle')


def play_dimension(name: str, args: argparse.Namespace) -> list[dict]:
    """The line of one scene of `dimensions.py`."""
    root = bds_runtime.SWEEPS / f'replay-{name}-{time.strftime("%Y%m%dT%H%M%S")}'
    old_side = {**os.environ, 'BDS_VERSION': OLD, 'BDS_RUNTIME': str(args.old_runtime), 'BDS_PORT': str(args.old_port)}
    script = Path(__file__).with_name('dimensions.py')
    text = script.read_text(encoding='utf-8')

    def once(label: str, environment: dict[str, str], tools: Path):
        out = root / label
        command = [sys.executable, str(script), name, '--out']
        out = at_pace(out, lambda folder: subprocess.run([*command, str(folder)], env={**environment, 'BDS_SWEEP_BIN': str(tools)},
                                                         check=True, stdout=subprocess.DEVNULL))
        said = replay_wire.console(out / 'bds.log')
        for packets in sorted(out.glob('*/packets.jsonl')):
            said += replay_wire.answers(replay_wire.decode(tools / 'bds-extractor.exe', packets), text)
            shutil.rmtree(packets.parent)
        return said, out / 'world'

    def judge_all():
        result, why, steady = replay_wire.compare([said for said, _ in old], [said for said, _ in new])
        if all(world.exists() for _, world in [*old, *new]):
            blocks = replay_wire.worlds([world for _, world in old], [world for _, world in new])
            if blocks:
                return DIFFERS, [*blocks, *(why if result == DIFFERS else [])], steady
        return result, why, steady

    tools = args.client.resolve().parent
    old = [once('old-1', old_side, args.old_tools)]
    new = [once('new-1', dict(os.environ), tools)]
    old.append(once('old-2', old_side, args.old_tools))
    result, why, steady = judge_all()
    if result != SAME:
        new.append(once('new-2', dict(os.environ), tools))
        result, why, steady = judge_all()
    shutil.rmtree(root)
    return [{'scene': f'dimension:{name}', 'old': OLD, 'new': bds_runtime.VERSION, 'result': result, 'count': steady,
             'subjects': [name] if result == SAME else {name: '; '.join(why)}}]


def play_script(name: str, args: argparse.Namespace) -> list[dict]:
    """The line of one tick script."""
    script = Path(__file__).parent / 'scripts' / f'{name}.txt'
    root = bds_runtime.SWEEPS / f'replay-{name}-{time.strftime("%Y%m%dT%H%M%S")}'
    old_side = {**os.environ, 'BDS_VERSION': OLD, 'BDS_RUNTIME': str(args.old_runtime), 'BDS_PORT': str(args.old_port)}
    text = script.read_text(encoding='utf-8')
    observer = script.with_name(f'{name}-observer.txt')

    def once(label: str, environment: dict[str, str], tools: Path):
        out = root / label
        command = [sys.executable, str(Path(__file__).with_name('script.py')), str(script),
                   '--client', str(tools / 'bds-sweep-client.exe')]
        if observer.exists():
            command += ['--observer', str(observer)]
        out = at_pace(out, lambda folder: subprocess.run([*command, '--out', str(folder)], env=environment, check=True,
                                                         stdout=subprocess.DEVNULL))
        said = replay_wire.answers(replay_wire.decode(tools / 'bds-extractor.exe', out / 'client-capture' / 'packets.jsonl'), text)
        # A capture is 10 to 100 MB; the comparison needs only what was said.
        shutil.rmtree(out)
        return said

    tools = args.client.resolve().parent
    old = [once('old-1', old_side, args.old_tools)]
    new = [once('new-1', dict(os.environ), tools)]
    old.append(once('old-2', old_side, args.old_tools))
    result, why, steady = replay_wire.compare(old, new)
    if result != SAME:
        new.append(once('new-2', dict(os.environ), tools))
        result, why, steady = replay_wire.compare(old, new)
    return [{'scene': f'script:{name}', 'old': OLD, 'new': bds_runtime.VERSION, 'result': result, 'count': steady,
             'subjects': [name] if result == SAME else {name: '; '.join(why)}}]


def record(scene: str, lines: list[dict]) -> Path:
    """Puts the lines of a scene in the ledger, in place of the ones it had."""
    captures = REPO / 'crates' / 'bds-extractor' / 'captures' / bds_runtime.VERSION
    ledger = captures / 'replayed.jsonl'
    kept = [line for line in (ledger.read_text(encoding='utf-8').splitlines() if ledger.exists() else [])
            if json.loads(line)['scene'] != scene]
    ledger.write_text('\n'.join(sorted([*kept, *map(json.dumps, lines)])) + '\n', encoding='utf-8', newline='\n')
    return captures


def report(lines: list[dict]) -> None:
    for line in lines:
        print(line['scene'], line['result'], line['count'],
              '' if line['result'] == SAME else json.dumps(line['subjects'])[:1500], flush=True)


def at_pace(out: Path, run: Callable[[Path], object]) -> Path:
    """Plays into `out`, and again beside it while the server did not keep its pace."""
    for attempt in range(3):
        folder = out if not attempt else out.with_name(f'{out.name}-again{attempt}')
        run(folder)
        if bds_runtime.kept_pace(folder):
            return folder
        print(f'{folder.name}: the server fell behind', flush=True)
    raise RuntimeError(f'{out.name}: the server fell behind three times; the machine is too busy')


def sweep(arguments: list[str], out: Path, client: Path, environment: dict[str, str] | None = None) -> Path:
    command = [sys.executable, str(Path(__file__).with_name('sweep.py')), *arguments, '--client', str(client), '--timeout', '7200']
    return at_pace(out, lambda folder: subprocess.run([*command, '--out', str(folder)], env=environment, check=True))


def play(scene: Scene, name: str, client: Path) -> list[Path]:
    root = bds_runtime.SWEEPS / f'replay-{name}-{time.strftime("%Y%m%dT%H%M%S")}'
    return [sweep(arguments, root / str(index), client) for index, arguments in enumerate(scene.sweeps)]


CHANGED_TABLES = ('minecraft:red_shrub', 'minecraft:shelf_mushroom')


def chance_keys(measured: Path) -> list[str]:
    """The cells of `drops-chance`, named as `sweep.py` does. A block that popped off while it was sampled (a button
    without a wall) only looks like chance in the table; its cases are not `empirical`."""
    keys = []
    for path in sorted((measured / 'block_drops').glob('*.json')):
        block = json.loads(path.read_text(encoding='utf-8'))
        for case in block['cases']:
            if case.get('observed') and (block['block'] in CHANGED_TABLES or len(case['observed']) > 1 and case['fit'] == 'empirical'):
                keys += [f'{state_key(block["block"], state)}|{tool}' for state in case['states'] for tool in case['tools']]
    return keys


def replay_chance(args: argparse.Namespace) -> None:
    keys = chance_keys(summarize.MEASURED)
    root = bds_runtime.SWEEPS / f'replay-drops-chance-{time.strftime("%Y%m%dT%H%M%S")}'
    root.mkdir(parents=True)
    (root / 'keys.json').write_text(json.dumps(keys), encoding='utf-8')
    arguments = ['drops', '--blocks', ','.join(sorted({key.split('[')[0] for key in keys})), '--states', 'all', '--samples', '4000',
                 '--keys', str(root / 'keys.json')]
    old_side = {**{key: value for key, value in os.environ.items() if key != 'BDS_VENV'}, 'BDS_VERSION': OLD,
                'BDS_RUNTIME': str(args.old_runtime), 'BDS_PORT': str(args.old_port),
                **({'BDS_VENV': str(args.old_venv)} if args.old_venv else {})}

    def cells(run: Path) -> Cells:
        found: Cells = {}
        for row in summarize.results(run):
            subject, cell = row['key'].split('[', 1)
            found.setdefault(subject, {})[f'[{cell}'] = row.get('outcomes')
        return found

    new = cells(sweep(arguments, root / 'new', args.client.resolve()))
    old = cells(sweep(arguments, root / 'old', (args.old_tools / 'bds-sweep-client.exe').resolve(), old_side))
    judged = judge(Scene([], '', drops, drop_counts), old, new)
    lines = lines_of('drops-chance', judged)
    folder = record('drops-chance', lines) / 'replayed'
    folder.mkdir(exist_ok=True)
    rows = ',\n'.join(f' {json.dumps(s)}: {json.dumps(new[s], sort_keys=True)}'
                      for s in sorted({*judged[DIFFERS], *CHANGED_TABLES} & new.keys()))
    (folder / 'drops-chance.json').write_text('{\n' + rows + '\n}\n', encoding='utf-8', newline='\n')
    report(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('scene', nargs='*')
    parser.add_argument('--list', action='store_true')
    parser.add_argument('--from', dest='runs', nargs='+', type=Path, help='finished sweep directories to compare')
    parser.add_argument('--client', type=Path, default=REPO / 'target' / 'debug' / 'bds-sweep-client.exe')
    parser.add_argument('--old-runtime', type=Path)
    parser.add_argument('--old-port', type=int, default=19142)
    parser.add_argument('--old-tools', type=Path)
    parser.add_argument('--old-venv', type=Path, help='the environment with the Endstone of 1.26.51')
    args = parser.parse_args()
    if args.list or not args.scene:
        for name, scene in SCENES.items():
            print(name, '|', '; '.join(' '.join(arguments) for arguments in scene.sweeps), '|', scene.note)
        return 0
    if bds_runtime.VERSION == OLD:
        parser.error(f'BDS_VERSION names the version to compare with {OLD}')
    for name in args.scene:
        kind, _, part = name.partition(':')
        if kind in ('script', 'dimension'):
            if not (args.old_runtime and args.old_tools):
                parser.error('a script needs --old-runtime and --old-tools')
            if kind == 'dimension' and part not in DIMENSIONS:
                parser.error(f'no dimension scene {part}')
            lines = (play_script if kind == 'script' else play_dimension)(part, args)
            record(name, lines)
            report(lines)
        elif name == 'drops-chance':
            if not (args.old_runtime and args.old_tools):
                parser.error('drops-chance needs --old-runtime and --old-tools')
            replay_chance(args)
        elif name in SCENES:
            replay_table(name, args)
        else:
            parser.error(f'no scene {name}')
    return 0


def replay_table(name: str, args: argparse.Namespace) -> None:
    scene = SCENES[name]
    runs = args.runs or play(scene, name, args.client.resolve())
    measured = summarize.MEASURED
    old = scene.cells(measured)
    with tempfile.TemporaryDirectory() as folder:
        summarize.MEASURED = Path(folder)
        old_arguments, sys.argv = sys.argv, ['summarize.py', scene.kind, *map(str, runs)]
        try:
            if summarize.main():
                raise RuntimeError('summarize.py made no table')
        finally:
            sys.argv, summarize.MEASURED = old_arguments, measured
        new = scene.cells(Path(folder))
    judged = judge(scene, old, new)
    lines = lines_of(name, judged)
    cells = record(name, lines) / 'replayed' / f'{name}.json'
    cells.unlink(missing_ok=True)
    if judged[DIFFERS]:
        cells.parent.mkdir(exist_ok=True)
        rows = ',\n'.join(f' {json.dumps(s)}: {json.dumps(new[s], sort_keys=True)}' for s in sorted(judged[DIFFERS]))
        cells.write_text('{\n' + rows + '\n}\n', encoding='utf-8', newline='\n')
    report(lines)
    print('only', OLD, len(old.keys() - new.keys()), '| only', bds_runtime.VERSION, len(new.keys() - old.keys()))


if __name__ == '__main__':
    sys.exit(main())
