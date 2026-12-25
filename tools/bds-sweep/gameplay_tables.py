"""Sweeps that settle single gameplay questions, to measured tables.

    python tools/bds-sweep/gameplay_tables.py infested SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py powder SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py sight SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py doors SWEEP_DIR...

- `infested`: `infested_creative`, `infested_destroy` and `infested_blast`
  (`infested.py`) to `measured/infested/infested_release.json`: per way of
  removing an infested block and set of rules, how many went and how many
  silverfish came out, and per released silverfish where it stood.
- `powder`: the `liquids_powder_*` families (`powder.py`) to
  `measured/liquids/<family>.json`, rows as `summarize.py liquids` writes
  them; repeats that came out alike are kept once, with their number.
- `sight`: `melee-sight` sweeps to the replay fixture
  `crates/unastar/src/entity/mob/testdata/bds-1.26.51-melee-sight.json`:
  per trial where the mob and the player stood, the commands that put the
  blocks between them, and the ticks of the hits while they stood there and
  while they did not.
- `doors`: `door-halves` sweeps to `bds-1.26.51-door-halves.json` beside it:
  per run the stored halves and when, if ever, the body came through.
"""

from __future__ import annotations

import json
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import summarize  # noqa: E402
from summarize import short  # noqa: E402


def jobs(sweep: Path) -> dict:
    return {item['key']: item for item in json.loads((sweep / 'job.json').read_text(encoding='utf-8'))['items']}


def names(row: dict) -> tuple[str, list]:
    family, *parts = row['key'].split('|')
    return family, [json.loads(part) for part in parts]


def commit(family: str, sweeps: list[Path], files: list[dict], method: str) -> None:
    """Adds `files` to the manifest entry of `family` and prints them."""
    old = json.loads((summarize.MEASURED / 'manifest.json').read_text(encoding='utf-8'))['families'].get(family, {})
    kept = [text for text in old.get('method', '').split(' // ') if text and text != method]
    entry = {**summarize.provenance('scenarios', sweeps), 'files': files, 'method': ' // '.join([*kept, method])}
    summarize.update_manifest(family, summarize.merge_manifest_files(family, entry))
    for f in files:
        print(f['path'], f['rows'], f['sha256'][:12])


# ---------------------------------------------------------------- infested

INFESTED_METHOD = (
    'sweep.py scenarios --family infested_creative,infested_destroy and --family infested_blast '
    '(tools/bds-sweep/infested.py): infested blocks removed by the scripted player, by a command with or without '
    '`destroy`, or by a TNT or creeper beside eight of them, with every actor near them read every tick. One row '
    'per way, block, difficulty and rules: `gone` infested blocks removed over `trials` runs, `silverfish` that '
    'came out of them, all in the tick the block went and all with full health (8). `spots` (first row only): '
    'per silverfish let out by a command, the block and where the silverfish stood in it on its first tick. '
    'Every spot is where a silverfish ends up that starts on the block\'s lowest corner, inside the block that '
    'is still there, and is pushed out of it by its half width along x or z, whichever overlap is the smaller in '
    'single precision, x when they are equal.'
)
INFESTED_ROW = '{way, block, difficulty, tile_drops, mob_griefing, trials, gone, silverfish, spots?}'


def infested_case(family: str, name: list) -> dict:
    """The way and the rules an item's name holds."""
    if family == 'infested_blast':
        source, block, _, difficulty, drops, griefing = name
        return {'way': source, 'block': short(block), 'difficulty': difficulty, 'tile_drops': drops == 'drops',
                'mob_griefing': griefing == 'griefing'}
    if family == 'infested_destroy':
        block, way, _, difficulty, drops = name
    else:
        block, hand, _, mode, difficulty, drops = name
        way = f'{mode}_{hand}'
    return {'way': way, 'block': short(block), 'difficulty': difficulty, 'tile_drops': drops == 'drops',
            'mob_griefing': True}


def infested(sweeps: list[Path]) -> None:
    cases: dict[str, dict] = {}
    spots = []
    for sweep in sweeps:
        items = jobs(sweep)
        for row in summarize.results(sweep):
            family, [name] = names(row)
            if name[0] == 'charged':
                # Charging a creeper that is already lit puts it out: no blast.
                continue
            case = infested_case(family, name)
            line = next(step for step in items[row['key']]['steps'] if step[0] == 'timeline')
            block = 'minecraft:' + case['block']
            gone = {k: t for t, k, b, _ in row['traces']['trace'] if t and b != block}
            fish = {}
            for t, actors in row.get('actor_traces', []):
                for actor in actors:
                    if actor[1] == 'minecraft:silverfish':
                        fish.setdefault(actor[0], (t, actor[2:5], actor[8]))
            late = [f for f in fish.values() if f[0] not in gone.values() or f[2] != 8]
            if late:
                raise SystemExit(f'{row["key"]}: a silverfish came late or hurt: {late}')
            entry = cases.setdefault(json.dumps(case, sort_keys=True), {**case, 'trials': 0, 'gone': 0, 'silverfish': 0})
            entry['trials'] += 1
            entry['gone'] += len(gone)
            entry['silverfish'] += len(fish)
            if family == 'infested_destroy':
                at = [b + o for b, o in zip(row['base'], line[4][0])]
                spots += [[at, [round(p - o, 3) for p, o in zip(pos, line[4][0])]] for _, pos, _ in fish.values()]
    rows = [cases[key] for key in sorted(cases)]
    rows[0]['spots'] = sorted(map(json.loads, {json.dumps(spot) for spot in spots}))
    header = {'method': INFESTED_METHOD, 'row': INFESTED_ROW}
    commit('infested', sweeps, [summarize.write_rows('infested/infested_release.json', header, rows)],
           INFESTED_METHOD)


# ------------------------------------------------------------------ powder

POWDER_METHOD = summarize.LIQUID_METHOD.replace('tools/bds-sweep/liquids.py', 'tools/bds-sweep/powder.py') + (
    ' `repeats` is how often the cell came out exactly so: equal repeats are kept once (the `base` of the first).')
POWDER_ROW = '[name, base, steps, trace, packets, repeats]'


def powder(sweeps: list[Path]) -> None:
    hashes = summarize.block_hashes()
    found: dict[str, dict] = defaultdict(dict)
    for sweep in sweeps:
        items = jobs(sweep)
        packets = summarize.tick_packets(sweep / 'client-capture' / 'packets.jsonl', hashes)
        for row in summarize.results(sweep):
            family, name = names(row)
            steps = items[row['key']]['steps']
            ticks = next(step[1] for step in steps if step[0] == 'timeline')
            cell = summarize.liquid_cell_packets(packets, str(row['wave']), row['base'], 9, ticks)
            out = [[short(p) if isinstance(p, str) else p for p in name[:-1]], row['base'],
                   summarize.short_steps(steps), summarize.liquid_trace(row), cell]
            same = json.dumps([out[0], *out[2:4]], sort_keys=True)
            found[family].setdefault(same, [*out, 0])[5] += 1
    files = []
    for family, rows in sorted(found.items()):
        header = {'family': family, 'method': POWDER_METHOD, 'row': POWDER_ROW}
        files.append(summarize.write_rows(f'liquids/{family}.json', header, [rows[key] for key in sorted(rows)]))
    commit('liquids', sweeps, files, 'concrete powder: ' + POWDER_METHOD)


# ------------------------------------------------------- sight and doors

FIXTURES = summarize.REPO / 'crates' / 'unastar' / 'src' / 'entity' / 'mob' / 'testdata'


def write_fixture(name: str, method: str, sweeps: list[Path], rows: list[dict]) -> None:
    """One row a line, the sweeps named in the header."""
    head = {'method': method, 'bds_version': summarize.BDS_VERSION, 'harness': summarize.harness_revision(),
            'sweeps': [sweep.name for sweep in sweeps]}
    lines = ',\n'.join(json.dumps(row, separators=(',', ':')) for row in rows)
    path = FIXTURES / name
    path.write_bytes((json.dumps(head)[:-1] + f', "rows": [\n{lines}\n]}}\n').encode('utf-8'))
    print(path.name, len(rows), 'rows', path.stat().st_size, 'bytes')


SIGHT_METHOD = (
    'sweep.py melee-sight (tools/bds-sweep/sight.py): a frozen mob (Slowness 255) at `mob_feet` and the survival '
    'player at `player_feet` less than 0.8 blocks apart, put back every 5 and 10 ticks; `put` places the blocks on '
    'ticks 50, 140 and 230 and `take` removes them 60 ticks later. `hits` are the ticks the mob hit the player, '
    'counted from the placing, one list per placing; `open_hits` is the number of hits in the four spells '
    'without the blocks. In `crawl` and `swim` the player lies in a tunnel one block high and the blocks are its '
    'ceiling (BDS makes the body 0.6 tall 5 ticks after they are placed).'
)


def sight(sweeps: list[Path]) -> None:
    from sight import HELD, PLACED
    rows = {}
    for sweep in sweeps:
        items = jobs(sweep)
        for row in summarize.results(sweep):
            mob, case = row['key'].split('|')
            spec = items[row['key']]
            first = row['first_tick']
            hits = [d[0] - first for d in row['damage'] if d[1] == 'minecraft:player' and d[3] == 'entity_attack']
            inside = [[t - placed for t in hits if placed < t < placed + HELD] for placed in PLACED]
            commands = {action['t']: action['commands'] for action in spec['actions']}
            teleport = ('tp ',)
            put = [c for c in commands[PLACED[0]] if not c.startswith(teleport)]
            take = [c for c in commands[PLACED[0] + HELD] if not c.startswith(teleport)]
            out = {'mob': mob, 'case': case, 'mob_feet': [round(v, 4) for v in spec['at'][:3]],
                   'player_feet': spec['player'][:3], 'put': put, 'take': take, 'hits': inside,
                   'open_hits': len(hits) - sum(map(len, inside))}
            if out['open_hits'] < 3:
                raise SystemExit(f'{row["key"]}: the mob did not fight without the blocks either: {out}')
            rows[row['key']] = out
    write_fixture('bds-1.26.51-melee-sight.json', SIGHT_METHOD, sweeps, [rows[key] for key in sorted(rows)])


DOORS_METHOD = (
    'sweep.py door-halves (tools/bds-sweep/sight.py): a stone wall at x=3 with an oak door at z=0 (its closed '
    'panel on the west side, x 3 to 3.1875), placed by `/setblock` with both halves alike and then clicked by the '
    'player or not, `testforblock` confirming the stored `open_bit` of each half. `zombie`: it starts at x=6.5 and '
    'the survival player stands at x=0.5; `walk`: the player holds forward from x=5.5 to the west for 53 ticks. '
    '`crossed`: the tick its feet were first west of x=3, null when they never were; `nearest`: its least x.'
)


def doors(sweeps: list[Path]) -> None:
    from sight import HALVES
    rows = []
    for sweep in sweeps:
        for row in summarize.results(sweep):
            if row['failed_commands']:
                raise SystemExit(f'{row["key"]}: the stored halves are not as wanted: {row["failed_commands"]}')
            body, name = row['key'].split('|')
            placed, clicked = HALVES[name.rsplit('-', 1)[0]]
            path = [(s['t'], s['mob' if body == 'zombie' else 'player']) for s in row['samples']]
            xs = [(t, state['pos'][0]) for t, state in path if state]
            rows.append({'body': body, 'lower_open': placed != clicked, 'upper_open': placed,
                         'crossed': next((t for t, x in xs if x < 3), None), 'nearest': round(min(x for _, x in xs), 3)})
    rows.sort(key=lambda row: json.dumps(row))
    write_fixture('bds-1.26.51-door-halves.json', DOORS_METHOD, sweeps, rows)


TABLES = {'infested': infested, 'powder': powder, 'sight': sight, 'doors': doors}


def main() -> int:
    if len(sys.argv) < 3 or sys.argv[1] not in TABLES:
        print(__doc__)
        return 2
    TABLES[sys.argv[1]]([Path(arg).resolve() for arg in sys.argv[2:]])
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
