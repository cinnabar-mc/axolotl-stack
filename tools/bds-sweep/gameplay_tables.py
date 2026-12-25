"""Sweeps that settle single gameplay questions, to measured tables.

    python tools/bds-sweep/gameplay_tables.py infested SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py powder SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py sight SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py doors SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py light SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py tile-drops SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py causes SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py recipes SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py ambient SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py enderman SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py enchanting SWEEP_DIR...
    python tools/bds-sweep/gameplay_tables.py equip SWEEP_DIR...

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
- `light`: the `light_*` families and `light-spawn` sweeps (`light.py`) to
  `measured/light/crops.json`, `emitters.json`, `grass.json`, `ice.json`, `open.json` and `spawns.json`.
- `tile-drops`: `tile_drops` and `tile_drops_blast` (`tile_drops.py`) to
  `measured/block_updates/tile_drops.json`.
- `causes`: `armor-causes` sweeps (`armor.py`) to
  `measured/armor_causes.json`: what each set takes from each damage cause.
- `recipes`: `recipes` sweeps (with `--client-capture`, `bds-sweep-dump`
  built) to the fixture
  `crates/unastar/src/crafting/testdata/bds-1.26.51-recipe-unlocks.json`: per
  case its commands and the `UnlockedRecipes` and `ItemStackResponse` packets
  with their ticks; repeats that came out alike are kept once.
- `ambient`: `drowned-ambient` sweeps (with `--client-capture`) to
  `bds-1.26.51-drowned-ambient.json` beside the sight fixture: per run the
  water's depth and the ambient sound names in the actor data, with their ticks.
- `enderman`: `enderman-more` sweeps to `bds-1.26.51-enderman-more.json`
  there: hurts under each roof, shots dodged by projectile, shots dodged with
  few places to land, and random teleports under block light.
- `enchanting`: `enchanting` sweeps (with `--client-capture`) to
  `crates/unastar/src/server/game/inventory/stations/testdata/bds-enchanting-requests.json`:
  each request, the offers shown, BDS's status and what the player had left;
  `closed` from a sweep made before the client took its items back.
- `equip`: `equip-sounds` sweeps (with `--client-capture`) to
  `crates/unastar/src/command/exec/testdata/bds-equip-sounds.json`: the sound of
  each piece, where it sounds, and which `/gamemode` BDS announces.
"""

from __future__ import annotations

import json
import re
import subprocess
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


def refuse_spoiled(sweep: Path, row: dict, *expected: str) -> None:
    """Stops at a run in which BDS refused a command: its cell was not built, or
    its players not equipped, as the item says. `expected` are patterns of
    refusals that belong to the item (each caller says why)."""
    refused = [c if isinstance(c, str) else c['command']
               for c in (row['command_failures'] if 'command_failures' in row else row['failed_commands'])]
    spoiled = [c for c in refused if not any(re.fullmatch(pattern, c) for pattern in expected)]
    if spoiled:
        raise SystemExit(f'{sweep.name} {row["key"]}: BDS refused {spoiled}')


def commit(family: str, sweeps: list[Path], files: list[dict], method: str, kind: str = 'scenarios') -> None:
    """Adds `files` to the manifest entry of `family` and prints them."""
    old = json.loads((summarize.MEASURED / 'manifest.json').read_text(encoding='utf-8'))['families'].get(family, {})
    # The method of an earlier build of the same table goes: it starts alike.
    kept = [text for text in old.get('method', '').split(' // ')
            if text and text.partition(' (')[0] != method.partition(' (')[0]]
    entry = {**summarize.provenance(kind, sweeps), 'files': files, 'method': ' // '.join([*kept, method])}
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
            # `/fill ... air destroy` answers "0 blocks filled", but the block goes.
            refuse_spoiled(sweep, row, *([r'fill .* air destroy'] if gone else []))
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
            refuse_spoiled(sweep, row)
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
    'the ticks of `placed`; they go (air) `held` ticks later. `hits` are the ticks the mob hit the player, '
    'counted from the placing, one list per placing (null: before its first hit of the trial); `open_hits` is the number of hits in the four spells '
    'without the blocks. In `crawl` and `swim` the player lies in a tunnel one block high and the blocks are its '
    'ceiling (BDS makes the body 0.6 tall 5 ticks after they are placed).'
)


def sight(sweeps: list[Path]) -> None:
    rows = {}
    for sweep in sweeps:
        items = jobs(sweep)
        for row in summarize.results(sweep):
            # A door's lower half brings the upper one: nothing left to fill.
            refuse_spoiled(sweep, row, r'fill .* wooden_door \[.*"upper_block_bit"=true.*\]')
            mob, case = row['key'].split('|')
            spec = items[row['key']]
            first = row['first_tick']
            # The first zombie sweep had longer spells and did not name them.
            placed, held = spec.get('placed', (50, 140, 230)), spec.get('held', 60)
            hits = [d[0] - first for d in row['damage'] if d[1] == 'minecraft:player' and d[3] == 'entity_attack']
            # A spell before the mob's first hit says nothing: it may not have
            # turned on the player yet.
            inside = [[t - start for t in hits if start < t < start + held]
                      if any(t < start + held for t in hits) else None for start in placed]
            commands = {action['t']: action['commands'] for action in spec['actions']}
            teleport = ('tp ',)
            put = [c for c in commands[placed[0]] if not c.startswith(teleport)]
            out = {'mob': mob, 'case': case, 'mob_feet': [round(v, 4) for v in spec['at'][:3]],
                   'player_feet': spec['player'][:3], 'put': put, 'placed': list(placed),
                   'held': held, 'hits': inside,
                   'open_hits': len(hits) - sum(len(spell or ()) for spell in inside)}
            if out['open_hits'] < 1 or inside[-1] is None:
                print('left out, the mob did not fight without the blocks either:', row['key'], sweep.name)
                continue
            rows[row['key']] = out
    write_fixture('bds-1.26.51-melee-sight.json', SIGHT_METHOD, sweeps, [rows[key] for key in sorted(rows)])


DOORS_METHOD = (
    'sweep.py door-halves (tools/bds-sweep/sight.py): a stone wall at x=3 with an oak door at z=0 (its closed '
    'panel on the west side, x 3 to 3.1875), placed by `/setblock` with both halves alike and then clicked by the '
    'player or not, `testforblock` confirming the stored `open_bit` of each half. `zombie`: it starts at x=6.5 and '
    'the survival player stands at x=0.5; `walk`: the player holds forward from x=5.5 to the west for 53 ticks. '
    '`crossed`: the tick its feet were first west of x=3 in the doorway (z 0 to 1), null when they never were; '
    '`nearest`: its least x there. One zombie walked round the wall\'s end instead.'
)


def doors(sweeps: list[Path]) -> None:
    from sight import HALVES
    rows = []
    for sweep in sweeps:
        for row in summarize.results(sweep):
            # Also when the stored halves are not as wanted (`testforblock`).
            refuse_spoiled(sweep, row)
            body, name = row['key'].split('|')
            placed, clicked = HALVES[name.rsplit('-', 1)[0]]
            path = [(s['t'], s['mob' if body == 'zombie' else 'player']) for s in row['samples']]
            # Through the doorway (z 0 to 1), not round the wall's end.
            xs = [(t, state['pos'][0]) for t, state in path if state and 0 <= state['pos'][2] <= 1]
            rows.append({'body': body, 'lower_open': placed != clicked, 'upper_open': placed,
                         'crossed': next((t for t, x in xs if x < 3), None), 'nearest': round(min(x for _, x in xs), 3)})
    rows.sort(key=lambda row: json.dumps(row))
    write_fixture('bds-1.26.51-door-halves.json', DOORS_METHOD, sweeps, rows)


# ------------------------------------------------------------------- light

LIGHT_METHOD = (
    'sweep.py scenarios --family {family} (tools/bds-sweep/light.py) at midnight, `randomtickspeed` 128 for 1200 '
    'ticks, every cell sealed in stone, four cells a case'
)
OPEN_METHOD = (
    'sweep.py scenarios --family light_open (tools/bds-sweep/light.py): `randomtickspeed` 128 for 1200 ticks under the '
    'open sky with the time of day held at the one each row names, eight cells a case'
)
SPAWN_METHOD = (
    'sweep.py light-spawn (tools/bds-sweep/light.py): the creative player stands still at the origin of the '
    'superflat world at midnight on normal; a layer of light blocks three blocks over the floor of every loaded chunk '
    'gives every floor cell the block light `feet` (null: no light blocks; 0: the layer at level 3, its light ending '
    'above the floor), `roof` covers it all with stone seven blocks up; every monster is recorded and removed the '
    'moment it appears. `monsters` and `kinds` count those on the floor; `on_roof` those that spawned on top of the '
    'roof, under the night sky, where the light blocks do not reach.'
)
SPAWN_ROOF = -54
# The chunks loaded round the still player: a layer is one `/fill` a chunk.
SPAWN_CHUNKS = 57


def new_layers(items: dict) -> dict[str, int]:
    """Per spawn item how many of its layers are not there already, from the
    items before it (the world starts with air in both)."""
    held: dict[str, str] = {}
    new = {}
    for key, item in items.items():
        layers = {words[2]: words[-1] for words in map(str.split, item['fills'])}
        new[key] = sum(held.get(y, 'air') != block for y, block in layers.items())
        held.update(layers)
    return new


def light(sweeps: list[Path]) -> None:
    crops, emitters, grass, ice, open_, spawns = *(defaultdict(list) for _ in range(5)), []
    families = {'light_crops': crops, 'light_emitters': emitters, 'light_grass': grass, 'light_ice': ice, 'light_open': open_}
    for sweep in sweeps:
        items = jobs(sweep)
        rows = summarize.results(sweep)
        layers = new_layers(items) if any('fills' in item for item in items.values()) else {}
        # A later sweep of a family replaces an earlier one.
        for family in {row['key'].split('|')[0] for row in rows} & set(families):
            families[family].clear()
        for row in rows:
            family, _, rest = row['key'].partition('|')
            name = rest if family == 'light' else json.loads(rest)
            if family == 'light':
                if row['filled'] != layers[row['key']] * SPAWN_CHUNKS:
                    raise SystemExit(f'{sweep.name} {row["key"]}: {row["filled"]} chunk layers filled, not '
                                     f'{layers[row["key"]]} in each of {SPAWN_CHUNKS} chunks')
                cover, feet = name.split('-')
                kinds, on_roof = defaultdict(int), defaultdict(int)
                for spawn in row['spawns']:
                    mount = ''.join(f' on {short(other)}' for other in spawn.get('beside', []) if 'horse' in other)
                    above = cover == 'roof' and spawn['pos'][1] > SPAWN_ROOF
                    (on_roof if above else kinds)[short(spawn['type']) + mount] += 1
                spawns.append({'roof': cover == 'roof', 'feet': None if feet == 'none' else int(feet),
                               'ticks': items[row['key']]['ticks'], 'monsters': sum(kinds.values()),
                               'kinds': dict(sorted(kinds.items())),
                               **({'on_roof': dict(sorted(on_roof.items()))} if cover == 'roof' else {})})
                continue
            # `light_crops` sets the light block of its build step once more, only
            # to give every item the same steps: BDS will not place it twice.
            refuse_spoiled(sweep, row, *([r'setblock .* minecraft:light_block_\d+ \[\] replace']
                                         if family == 'light_crops' else []))
            families[family][tuple(name[:2])].append([[short(b), s] for b, s in row['reads']['r4']])
    files = []

    def put(file: str, family: str, row: str, rows: list) -> None:
        if rows:
            method = OPEN_METHOD if family == 'light_open' else LIGHT_METHOD.format(family=family)
            files.append(summarize.write_rows(f'light/{file}.json', {'method': method + '.', 'row': row}, rows))

    put('crops', 'light_crops',
        '[between the light block and the wheat, its level, growth of each wheat at the end (or the block there '
        'instead), the block beside the light block at the end]. `nothing`: they touch; `above`: the light block is '
        'over the wheat, stone beside it; `water` and `leaves_in_water` stand between two glass blocks',
        [[*case, [cells[0][1].get('growth') if cells[0][0] == 'wheat' else cells[0][0] for cells in runs],
          sorted({cells[1][0] for cells in runs})] for case, runs in sorted(crops.items())])
    put('emitters', 'light_emitters',
        '[the emitter, the light left at the wheat if its neighbour has one less than it emits, growth of each wheat]',
        [[*case, [cells[0][1].get('growth') if cells[0][0] == 'wheat' else cells[0][0] for cells in runs]]
         for case, runs in sorted(emitters.items())])
    put('grass', 'light_grass',
        '[which of the two cells holds the light block, its level (the other cell has one less), the grass block at '
        'the end in each cell, the dirt block beside it at the end]',
        [[*case, [cells[0][0] for cells in runs], [cells[1][0] for cells in runs]]
         for case, runs in sorted(grass.items())])
    put('ice', 'light_ice',
        '[the cell between the light block and the cell over the dirt, the light block\'s level, the dirt block at the '
        'end in each cell, the cell between at the end]',
        [[*case, [cells[0][0] for cells in runs], sorted({cells[1][0] for cells in runs})]
         for case, runs in sorted(ice.items())])
    put('open', 'light_open',
        '[time of day, a light block of 15 near or not, growth of each wheat at the end, how many of the three dirt '
        'blocks beside a grass block turned to grass]',
        [[time, lit, [cells[0][1].get('growth') if cells[0][0] == 'wheat' else cells[0][0] for cells in runs],
          [sum(cell[0] == 'grass_block' for cell in cells[1:]) for cells in runs]]
         for (time, lit), runs in sorted(open_.items())])
    if spawns:
        spawns.sort(key=lambda s: (s['roof'], -1 if s['feet'] is None else s['feet']))
        files.append(summarize.write_rows('light/spawns.json', {
            'method': SPAWN_METHOD, 'row': '{roof, feet, ticks, monsters, kinds, on_roof?}'}, spawns))
    commit('light', sweeps, files, '; '.join((LIGHT_METHOD.format(family='light_*'), OPEN_METHOD, SPAWN_METHOD)))


# -------------------------------------------------------------- tile drops

DROPS_METHOD = (
    'sweep.py scenarios --family tile_drops and --family tile_drops_blast (tools/bds-sweep/tile_drops.py): each '
    'case with `doTileDrops` on and off, three times. `items` that lay in the cell at the end (the player picks '
    'up some of what it mines), `item_actors` the most stacks seen at one time, `orbs` whether an experience orb was seen in it, `silverfish` how '
    'many were there at the end, `gone` how many of the watched blocks had changed. The '
    'orb of the one `control_break` that has one is not the stone\'s: it is an actor of the ore a command destroyed six '
    'blocks away in the same wave, and rolled over.'
)


def tile_drops(sweeps: list[Path]) -> None:
    found: dict[str, list] = {}
    for sweep in sweeps:
        items = jobs(sweep)
        for row in summarize.results(sweep):
            family, [name] = names(row)
            refuse_spoiled(sweep, row)
            traces = row.get('actor_traces', [])
            last = traces[-1][1] if traces else []
            stacks: dict[str, int] = defaultdict(int)
            for item, _, count in row['items']:
                stacks[short(item)] += count
            most = max((sum(actor[1] == 'minecraft:item' for actor in seen) for _, seen in traces), default=0)
            changed = {k for t, k, *_ in row['traces']['trace'] if t}
            out = {'case': name[0] if family == 'tile_drops' else 'blast', 'tile_drops': name[1] == 'on',
                   'items': dict(sorted(stacks.items())), 'item_actors': most,
                   'orbs': any(actor[1] == 'minecraft:xp_orb' for _, seen in traces for actor in seen),
                   'silverfish': sum(actor[1] == 'minecraft:silverfish' for actor in last), 'gone': len(changed)}
            found.setdefault(json.dumps(out, sort_keys=True), [out, 0])[1] += 1
    rows = sorted(({**out, 'runs': runs} for out, runs in found.values()),
                  key=lambda r: (r['case'], not r['tile_drops'], json.dumps(r['items'])))
    header = {'method': DROPS_METHOD, 'row': '{case, tile_drops, items, item_actors, orbs, silverfish, gone, runs}'}
    commit('block_updates', sweeps, [summarize.write_rows('block_updates/tile_drops.json', header, rows)],
           DROPS_METHOD)


# ----------------------------------------------------------- damage causes

CAUSES_METHOD = (
    'sweep.py armor-causes (tools/bds-sweep/armor.py): the survival player (2000 health, no regeneration, normal '
    'difficulty) takes `/damage <player> 40 <cause>` twice per set worn: nothing, four unbreakable diamond pieces, '
    'and the same with a level 4 enchantment on each piece (feather falling on the boots only); for some causes also '
    'the helmet alone and the set without it. The slots are emptied before each set. `dealt` is the damage of the '
    'server\'s hurt event, the same for both hits and, to a point, the health lost; null: BDS refuses the command '
    'for this cause.'
)


def causes(sweeps: list[Path]) -> None:
    table: dict[str, dict] = defaultdict(dict)
    for sweep in sweeps:
        for row in summarize.results(sweep):
            _, worn = row['key'].split('|')
            hits = {round(damage, 3) for damage, _ in row['event_damage']}
            if not row['refused'] and (len(hits) != 1 or abs(max(hits) * row['hits'] - row['health_lost']) > 1.01):
                raise SystemExit(f'{sweep.name} {row["key"]}: hits {hits}, health lost {row["health_lost"]}')
            dealt = None if row['refused'] else max(hits)
            if table[row['cause']].setdefault(worn, dealt) != dealt:
                raise SystemExit(f'{sweep.name} {row["key"]}: {dealt}, earlier {table[row["cause"]][worn]}')
    rows = [[cause, dealt] for cause, dealt in sorted(table.items())]
    header = {'method': CAUSES_METHOD, 'row': '[cause, {set: dealt}]'}
    entry = summarize.write_rows('armor_causes.json', header, rows)
    commit('armor_causes', sweeps, [entry], CAUSES_METHOD, 'armor-causes')


# ----------------------------------------------------------------- recipes

RECIPES_METHOD = (
    'sweep.py recipes --client-capture (tools/bds-sweep/recipes.py) on the superflat world: per case the console '
    'commands of each tick (`{player}` is the scripted player; `bds-sweep:craft RECIPE COUNT TO SLOT...` is its '
    'craft in the 2 x 2 grid, by the recipe\'s network id in the 1.26.51 CraftingData) and what BDS sent it: '
    '`["unlocked", tick, recipes in packet order]` and `["response", tick, [status of each request]]` (a craft is three '
    'requests: the items into the grid, the craft, and the items back out of the grid, which fails when the craft '
    'has used them). Every case starts with an empty inventory and `/recipe take '
    '{player} *` on tick 0. `runs`: how many repeats came out exactly so.'
)
DUMPS = ('target/bin/bds_sweep_dump.exe', 'target/debug/bds-sweep-dump.exe')


def dumped(capture: Path, packets: str) -> list[str]:
    tool = next((summarize.REPO / path for path in DUMPS if (summarize.REPO / path).exists()), None)
    if tool is None:
        raise SystemExit('bds-sweep-dump is not built (cargo build -p bds-sweep)')
    return subprocess.run([str(tool), str(capture), '--dir', 's2c', '--name', packets], capture_output=True, text=True,
                          encoding='utf-8', check=True).stdout.splitlines()


def recipe_events(sweep: Path) -> dict[str, list]:
    """Per item key the packets of its capture, on the tick of the chat marker before them."""
    events: dict[str, list] = defaultdict(list)
    here = None
    for line in dumped(sweep / 'client-capture' / 'packets.jsonl', 'UnlockedRecipes,ItemStackResponse,Text'):
        mark = re.search(r'bds-sweep:mark (\S+) (\d+)', line)
        if mark:
            here = (mark[1], int(mark[2]))
        elif here and 'UnlockedRecipesPacket' in line:
            events[here[0]].append(['unlocked', here[1], [short(name) for name in re.findall(r'"([^"]+)"', line)]])
        elif here and 'ItemStackResponsePacket' in line:
            events[here[0]].append(['response', here[1], re.findall(r'result: (\w+)', line)])
    return events


def recipes(sweeps: list[Path]) -> None:
    found: dict[str, list] = {}
    for sweep in sweeps:
        items, events = jobs(sweep), recipe_events(sweep)
        rows = summarize.results(sweep)

        def case_of(row: dict) -> str:
            return re.sub(r'-\d+$', '', row['key'].split('|')[1])

        # A later sweep of a case replaces an earlier one.
        again = {case_of(row) for row in rows}
        found = {key: entry for key, entry in found.items() if entry[0]['case'] not in again}
        for row in rows:
            case = case_of(row)
            commands = [[action['t'], [re.sub(r'^tellraw .*?"text":"([^"]+)".*$', r'\1', c).replace('"BDSSweep"', '{player}')
                                       for c in action['commands']]] for action in items[row['key']]['actions'][1:]]
            out = {'case': case, 'commands': commands, 'packets': events.get(row['key'], [])}
            entry = found.setdefault(json.dumps(out), [out, 0, []])
            entry[1] += 1
            entry[2].append((sweep, row))
    for _, _, runs in found.values():
        for sweep, row in runs:
            # Nothing to clear, and a recipe that is locked (or known) already:
            # both belong to the case.
            refuse_spoiled(sweep, row, r'clear "BDSSweep"', r'recipe (take|give) "BDSSweep" minecraft:\w+')
    out_rows = sorted(({**out, 'runs': runs} for out, runs, _ in found.values()), key=lambda r: (r['case'], -r['runs']))
    head = {'method': RECIPES_METHOD, 'bds_version': summarize.BDS_VERSION, 'harness': summarize.harness_revision(),
            'sweeps': [sweep.name for sweep in sweeps]}
    path = summarize.REPO / 'crates' / 'unastar' / 'src' / 'crafting' / 'testdata' / 'bds-1.26.51-recipe-unlocks.json'
    path.parent.mkdir(exist_ok=True)
    lines = ',\n'.join(json.dumps(row, separators=(',', ':')) for row in out_rows)
    path.write_bytes((json.dumps(head)[:-1] + f', "rows": [\n{lines}\n]}}\n').encode('utf-8'))
    print(path.name, len(out_rows), 'rows', path.stat().st_size, 'bytes')


# ----------------------------------------------------------- ambient sounds

AMBIENT_METHOD = (
    'sweep.py drowned-ambient --client-capture (tools/bds-sweep/hazards.py): twelve drowned in glass pens one block '
    'wide, held still, summoned about ten ticks before tick 0 in `depth` blocks of still water, watched for 1200 '
    'ticks at midnight. `names`: every ambient sound event name a drowned was given, `[packet, name, tick, how many '
    'drowned]` (tick 0 also holds what came before it). No LevelSoundEvent named an ambient sound.'
)
DEPTHS = {'dry': 0, 'feet': 1, 'two': 2, 'three': 3}


def ambient(sweeps: list[Path]) -> None:
    rows = []
    for sweep in sweeps:
        names_of: dict[str, dict] = defaultdict(lambda: defaultdict(int))
        waiting: list[tuple[str, str]] = []
        lines = dumped(sweep / 'client-capture' / 'packets.jsonl', 'AddActor,SetActorData,LevelSoundEvent,Text')
        # Other mobs have ambient sounds too: count the drowned's packets only.
        drowned = set()
        for line in lines:
            mark = re.search(r'bds-sweep:mark drowned-ambient\|(\S+) (\d+)', line)
            if mark:
                for packet, name in waiting:
                    names_of[mark[1]][packet, name, int(mark[2])] += 1
                waiting = []
                continue
            runtime = re.search(r'(?:target_runtime_id|runtime_id): ActorRuntimeId \{ actor_runtime_id: (\d+)', line)
            if 'LevelSoundEventPacket' in line and '"ambient' in line:
                raise SystemExit(f'{sweep}: BDS sent an ambient sound: {line[:300]}')
            if runtime and 'AddActorPacket' in line and '"minecraft:drowned"' in line:
                drowned.add(runtime[1])
            if runtime and runtime[1] in drowned:
                packet = 'AddActor' if 'AddActorPacket' in line else 'SetActorData'
                waiting += [(packet, name) for name in re.findall(r'value: "(ambient[^"]*)"', line)]
        for row in summarize.results(sweep):
            refuse_spoiled(sweep, row)
            case = row['key'].split('|')[1]
            rows.append({'depth': DEPTHS[case.split('-')[0]], 'drowned': len(row['samples'][0]['tracked']),
                         'names': [[*key, count] for key, count in sorted(names_of[case].items(), key=lambda i: i[0][2])]})
    rows.sort(key=lambda row: row['depth'])
    write_fixture('bds-1.26.51-drowned-ambient.json', AMBIENT_METHOD, sweeps, rows)


# --------------------------------------------------------------- enderman

ENDERMAN_METHOD = (
    'sweep.py enderman-more (tools/bds-sweep/hazards.py): a frozen enderman at midnight on normal, put back to its '
    'spot every few ticks. `cover`: rain under a roof 20 blocks up or one block two over its head; `hurts`, and how '
    'many of them came in the tick a teleport took it away (`leaving`), over the `ticks` it stood on its spot. '
    '`shot`: a dispenser two blocks away; shots at a spot it had left and shots of an empty dispenser are not '
    'counted. `tries`: arrows while water covers the floor but for `posts` posts one block wide in its teleport '
    'cube (32 blocks a side): one try lands with the chance `landing`, from the measured rule that it draws a point '
    'in the cube and drops it. `lit`: random teleports in 2000 quiet ticks with a light block of 15 three over '
    'every cell of its platform, at midnight and under a roof at noon. `rate`: the same with every pair of time, roof (seven blocks up) and light, counted '
    'only while it stood on its spot. `climate`: rain in natural biomes; `weather`: whether '
    'snow settled and water froze on the same platform within 490 ticks of rain at randomtickspeed 2000.'
)
SHOT_AFTER, SHOT_WINDOW = 5, 10


def moved(a: dict | None, b: dict | None) -> bool:
    return bool(a and b) and max(abs(x - y) for x, y in zip(a['pos'], b['pos'])) > 0.6


def enderman(sweeps: list[Path]) -> None:
    from hazards import PROJECTILES
    rows: dict[str, dict] = {}
    for sweep in sweeps:
        for row in summarize.results(sweep):
            key = row['key'].split('|')[1]
            if key.startswith('weather-'):
                missed = [f['command'] for f in row['failed_commands']]
                rows[key] = {'kind': 'weather', 'case': key.partition('-')[2],
                             'snow_settles': not any('snow_layer' in c for c in missed),
                             'water_freezes': not any('replace ice' in c for c in missed)}
            if row['mob'] is None:
                continue
            mob = {s['t']: s['mob'] for s in row['samples']}
            hurts = [(d[0] - row['first_tick'], d[3]) for d in row['damage'] if d[1] == 'minecraft:enderman']
            home = row['spec']['at']
            there = [t for t, m in mob.items() if m and max(abs(m['pos'][k] - home[k]) for k in (0, 2)) < 0.05]
            kind, _, rest = key.partition('-')
            if kind == 'falling':
                # Shots from above, dropped as a trial: they never reached it.
                continue
            # An enderman that has died is no target; clearing air fills nothing.
            refuse_spoiled(sweep, row, r'tp @e\[type=minecraft:enderman\] .*',
                           r'effect @e\[type=minecraft:enderman\] instant_health .*', r'fill .* air')
            actions = {a['t']: a['commands'] for a in row['spec']['actions']}
            back = {t for t, commands in actions.items() if any(c.startswith('tp @e') for c in commands)}
            if kind in ('cover', 'climate'):
                name = rest.rsplit('-', 1)[0]
                out = rows.setdefault(f'{kind}|{name}', {'kind': kind, 'case': name, 'runs': 0, 'ticks': 0, 'hurts': 0,
                                                         'leaving': 0})
                out['runs'] += 1
                out['ticks'] += len(there)
                out['hurts'] += len(hurts)
                out['leaving'] += sum(moved(mob.get(t), mob.get(t + 1)) for t, _ in hurts)
            elif kind in ('shot', 'tries'):
                fires = [t for t, commands in actions.items() if any('redstone_block' in c for c in commands)]
                if kind == 'shot':
                    # Slots hold one trident or potion each, nine in all.
                    assert rest in PROJECTILES
                    fires = fires[:9] if rest in ('trident', 'splash_potion') else fires
                    out = rows.setdefault(key, {'kind': kind, 'projectile': rest, 'shots': 0, 'dodged': 0, 'hit': 0})
                else:
                    posts = int(rest.split('-')[0])
                    # The posts and its own from half the cube's heights, the
                    # dispenser's column from 14 of 32.
                    landing = round(((posts + 1) * 0.5 + 14 / 32) / 1024, 5)
                    out = rows.setdefault(f'tries|{posts:03}', {'kind': kind, 'posts': posts, 'landing': landing,
                                                                'shots': 0, 'dodged': 0, 'hit': 0})
                for fire in fires:
                    window = range(fire, fire + SHOT_WINDOW)
                    if fire + 1 not in there:
                        continue
                    hit = any(t in window and cause == 'projectile' for t, cause in hurts)
                    out['shots'] += 1
                    out['hit'] += hit
                    out['dodged'] += not hit and (kind == 'tries' or any(moved(mob.get(t), mob.get(t + 1)) for t in window))
            elif kind == 'rate':
                time, cover, light = rest.split('-')[:3]
                out = rows.setdefault(f'rate|{rest}', {'kind': kind, 'time': time, 'roof': cover == 'roof',
                                                       'lit': light == 'lit', 'ticks': 0, 'teleports': 0})
                stands = [t for t in there if t not in back and mob.get(t + 1)]
                out['ticks'] += len(stands)
                out['teleports'] += sum(moved(mob[t], mob[t + 1]) for t in stands)
            elif kind == 'lit':
                name = rest.rsplit('-', 1)[0]
                out = rows.setdefault(f'lit|{name}', {'kind': 'lit', 'case': name, 'ticks': 0, 'teleports': 0})
                out['ticks'] += len(mob) - 1
                out['teleports'] += sum(moved(mob.get(t), mob.get(t + 1)) for t in mob if t not in back)
    write_fixture('bds-1.26.51-enderman-more.json', ENDERMAN_METHOD, sweeps, [rows[key] for key in sorted(rows)])


# ------------------------------------------------------------- enchanting

ENCHANT_METHOD = (
    'sweep.py enchanting --client-capture (tools/bds-sweep/enchanting.py): the player puts a diamond sword and '
    '`lapis` lapis in an enchanting table (with 22 bookshelves round it, or none) and asks for one offer in one '
    'request: craft, consume the sword, consume `pays` lapis (0: the request names none), place the result. '
    '`offer` 0 to 2 and its `cost` as shown in `offers`; `result` is the name of the response status; '
    '`levels_left` and `lapis_left` are read on the server after what was left in the table was taken back and the '
    'window closed. `runs`: requests that came out exactly so. Statuses: 18 Expecteditemslotnotfullyconsumed, 24 '
    'Failedtomatchexpectedslotconsumeditem, 39 Insufficientplayerleveltoenchant, 40 Missingmaterialitem.'
)


CLOSED_METHOD = (
    'one session whose client closed every window without taking out what was left, `windows` in their order: '
    '`answers` to its requests (fill the table, then the offer), and what it has in its inventory after the close. Every '
    'window starts with `/clear` and a new sword, and BDS confirmed every close.'
)


def closed_windows(sweep: Path) -> list[dict]:
    """What the windows after a refused request met, of a sweep without
    `enchant-take`; equal neighbours in one row."""
    answers: dict[str, list] = defaultdict(list)
    closes, here = 0, None
    for line in dumped(sweep / 'client-capture' / 'packets.jsonl', 'ItemStackResponse,ContainerClose,Text'):
        mark = re.search(r'bds-sweep:mark (\S+) (\d+)', line)
        if mark:
            here = mark[1]
        elif here and 'ContainerClosePacket' in line:
            closes += 1
        elif here and 'ItemStackResponsePacket' in line:
            answers[here] += re.findall(r'result: (\w+)', line)
    out: list[dict] = []
    rows = summarize.results(sweep)
    if closes != len(rows):
        raise SystemExit(f'{sweep.name}: {closes} windows closed for {len(rows)} items')
    for row in rows:
        refuse_spoiled(sweep, row, r'clear "BDSSweep"')
        swords = sum(stack[2] for stack in row['report']['inventory'] if 'sword' in stack[1])
        same = {'answers': answers[row['key']], 'swords_in_inventory': swords}
        if out and {key: out[-1][key] for key in same} == same:
            out[-1]['windows'] += 1
        else:
            out.append({'windows': 1, **same})
    return out


def enchanting(sweeps: list[Path]) -> None:
    found: dict[str, list] = {}
    closed: list[dict] = []
    for sweep in sweeps:
        items = jobs(sweep)
        if not any('enchant-take' in command for item in items.values() for action in item['actions']
                   for command in action['commands']):
            closed += closed_windows(sweep)
            continue
        # What the client asked for, in order (it may take another offer than
        # the script's when that costs too much).
        log = (sweep / 'client.log').read_text(encoding='utf-8', errors='replace')
        asked = [tuple(map(int, m)) for m in re.findall(
            r'asking for an enchantment position=(\d+) cost=(\d+) lapis=(\d+)', log)]
        offers: dict[str, list] = {}
        answers: dict[str, list] = defaultdict(list)
        here = None
        for line in dumped(sweep / 'client-capture' / 'packets.jsonl', 'ItemStackResponse,PlayerEnchantOptions,Text'):
            mark = re.search(r'bds-sweep:mark (\S+) (\d+)', line)
            if mark:
                here = mark[1]
            elif here and 'PlayerEnchantOptionsPacket' in line:
                costs = [int(cost) for cost in re.findall(r'\{ cost: (\d+)', line)]
                if costs:
                    offers[here] = costs
            elif here and 'ItemStackResponsePacket' in line:
                answers[here] += re.findall(r'result: (\w+)', line)
        rows = summarize.results(sweep)
        if len(asked) != len(rows):
            raise SystemExit(f'{sweep}: {len(asked)} requests for {len(rows)} items')
        for row, (position, cost, pays) in zip(rows, asked):
            # The inventory is often empty already.
            refuse_spoiled(sweep, row, r'clear "BDSSweep"')
            start = items[row['key']]['actions'][0]['commands']
            levels = next((int(m[1]) for m in (re.match(r'xp (\d+)L', c) for c in start) if m), 0)
            lapis = next((int(m[1]) for m in (re.search(r'lapis_lazuli (\d+)', c) for c in start) if m), 0)
            if offers[row['key']][position] != cost or answers[row['key']][0] != 'Success':
                raise SystemExit(f'{row["key"]}: the table was not filled as asked')
            stacks = row['report']['inventory']
            result = answers[row['key']][1]
            enchanted = any('sword' in stack[1] and stack[3] for stack in stacks)
            if enchanted != (result == 'Success'):
                raise SystemExit(f'{row["key"]}: {result}, but the sword says otherwise')
            out = {'mode': start[0].split()[1], 'levels': levels, 'lapis': lapis, 'offer': position, 'cost': cost,
                   'pays': pays, 'result': result, 'levels_left': row['report']['level'],
                   'lapis_left': sum(stack[2] for stack in stacks if 'lapis' in stack[1])}
            entry = found.setdefault(json.dumps(out, sort_keys=True), [out, 0, []])
            entry[1] += 1
            entry[2].append(offers[row['key']])
    rows = [{**out, 'offers': sorted({tuple(o) for o in shown}), 'runs': runs} for out, runs, shown in found.values()]
    rows.sort(key=lambda r: (r['mode'], r['levels'], r['lapis'], r['offer'], r['pays'], r['cost']))
    head = {'method': f'{ENCHANT_METHOD} `closed`: {CLOSED_METHOD}', 'bds_version': summarize.BDS_VERSION,
            'harness': summarize.harness_revision(), 'sweeps': [sweep.name for sweep in sweeps]}
    path = (summarize.REPO / 'crates' / 'unastar' / 'src' / 'server' / 'game' / 'inventory' / 'stations' / 'testdata'
            / 'bds-enchanting-requests.json')
    text = json.dumps(head)[:-1]
    for name, table in (('rows', rows), ('closed', closed)):
        lines = ',\n'.join(json.dumps(row, separators=(',', ':')) for row in table)
        text += f', "{name}": [\n{lines}\n]'
    path.write_bytes((text + '}\n').encode('utf-8'))
    print(path.name, len(rows), 'rows', path.stat().st_size, 'bytes')


# ------------------------------------------------- sounds of armour put on

EQUIP_METHOD = (
    'sweep.py equip-sounds --client-capture (tools/bds-sweep/armor.py). `sounds`: the level sound when `/replaceitem '
    'entity` puts the item on, the same on the player, a cow and a zombie (null: none). `places`: where it sounds, '
    '`above` the actor\'s feet and `ahead` of it. `modes`: for `/gamemode` `to` right after `/gamemode` `from`, in a '
    'world whose default mode is creative, the game type BDS sends everyone in UpdatePlayerGameType (null: no '
    'packet), the same in all `runs`.'
)


def equip(sweeps: list[Path]) -> None:
    sounds: dict[str, set] = defaultdict(set)
    places: dict[tuple, set] = defaultdict(set)
    modes: dict[tuple, list] = defaultdict(list)
    for sweep in sweeps:
        for row in summarize.results(sweep):
            refuse_spoiled(sweep, row)
        heard: dict[tuple, tuple] = {}
        here = None
        for line in dumped(sweep / 'client-capture' / 'packets.jsonl', 'LevelSoundEvent,UpdatePlayerGameType,Text'):
            mark = re.search(r'bds-sweep:mark (\S+) (\d+)', line)
            if mark:
                here = (mark[1], int(mark[2]))
            elif here and 'UpdatePlayerGameTypePacket' in line:
                heard[here] = (re.search(r'player_game_type: (\w+)', line)[1],)
            elif here and '"armor.equip' in line:
                spot = re.search(r'position: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+)', line)
                heard[here] = (re.search(r'sound_event: "([^"]+)"', line)[1], [float(v) for v in spot.groups()])
        for key, item in jobs(sweep).items():
            who, before = key.split('|')[1], 'creative'
            for action in item['actions']:
                got = heard.get((key, action['t']))
                words = action['commands'][0].split()
                if who == 'gamemode':
                    modes[before, words[1]].append(got and got[0])
                    before = words[1]
                    continue
                slot, name = words[-3].removeprefix('slot.'), words[-1]
                sounds[name].add(got and got[0])
                if got:
                    x, y, z, _ = item['at'] or item['player']
                    if who == 'player':
                        x, y, z = item['player'][:3]
                    places[short(who), slot].add((round(got[1][1] - y, 3),
                                                  round(((got[1][0] - x) ** 2 + (got[1][2] - z) ** 2) ** 0.5, 3)))
    for table in (sounds, places, {k: set(v) for k, v in modes.items()}):
        for key, seen in table.items():
            if len(seen) != 1:
                raise SystemExit(f'{key}: {sorted(map(str, seen))}')
    head = {'method': EQUIP_METHOD, 'bds_version': summarize.BDS_VERSION, 'harness': summarize.harness_revision(),
            'sweeps': [sweep.name for sweep in sweeps]}
    tables = {
        'sounds': [[name, *seen] for name, seen in sounds.items()],
        'places': [{'who': who, 'slot': slot, 'above': spot[0], 'ahead': spot[1]}
                   for (who, slot), [spot] in places.items()],
        'modes': [{'from': before, 'to': to, 'sent': sent[0], 'runs': len(sent)}
                  for (before, to), sent in sorted(modes.items())]}
    path = summarize.REPO / 'crates' / 'unastar' / 'src' / 'command' / 'exec' / 'testdata' / 'bds-equip-sounds.json'
    text = json.dumps(head)[:-1]
    for name, rows in tables.items():
        lines = ',\n'.join(json.dumps(row, separators=(',', ':')) for row in rows)
        text += f', "{name}": [\n{lines}\n]'
    path.write_bytes((text + '}\n').encode('utf-8'))
    print(path.name, {name: len(rows) for name, rows in tables.items()}, path.stat().st_size, 'bytes')


TABLES = {'infested': infested, 'powder': powder, 'sight': sight, 'doors': doors, 'light': light,
          'tile-drops': tile_drops, 'causes': causes, 'recipes': recipes, 'ambient': ambient,
          'enderman': enderman, 'enchanting': enchanting, 'equip': equip}


def main() -> int:
    if len(sys.argv) < 3 or sys.argv[1] not in TABLES:
        print(__doc__)
        return 2
    TABLES[sys.argv[1]]([Path(arg).resolve() for arg in sys.argv[2:]])
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
