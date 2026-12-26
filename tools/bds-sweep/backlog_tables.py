"""Compact tables out of the runs that answer docs/research/verification-backlog.md, with what our own data says.

    python tools/bds-sweep/backlog_tables.py stack-sizes | clicks | picks | living | meeting | surroundings | mobs | pushed | handled | swimmers | natural | structures | village-records | village-children | village-reach | village-newcomers | village-pool | piston-heads | few-commands | tempt-sounds
    python tools/bds-sweep/backlog_tables.py lead-pull FILE FILE

Each command takes the last two runs of its group (`technical.py run GROUP --repeat 2`), stops when they differ
where nothing is random, writes a file under `crates/unastar-data/data/measured/` with its manifest entry and prints
the rows that differ from ours.
"""

from __future__ import annotations

import hashlib
import json
import math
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


def all_rows(path: Path) -> dict:
    """The rows of every scenario of a run: the groups that share their trials out over several players."""
    out = {}
    for name, case in json.loads(path.read_text(encoding='utf-8')).items():
        if case.get('errors'):
            raise SystemExit(f'{path.name}: {name}: {case["errors"][:3]}')
        out |= {what: value for _, what, value in case['rows']}
    return out


def both(name: str) -> tuple[dict, dict, list[Path]]:
    """What two runs agree on, and what they say otherwise."""
    sources = runs(name)
    first, second = map(all_rows, sources)
    if first.keys() != second.keys():
        raise SystemExit(f'{name}: the runs hold different trials: {sorted(first.keys() ^ second.keys())[:5]}')
    return ({key: value for key, value in first.items() if second[key] == value},
            {key: [value, second[key]] for key, value in first.items() if second[key] != value}, sources)


def clicks() -> None:
    placing, differ, sources = both('placing')
    if differ:
        print('placing differs between the runs:', json.dumps(differ)[:3000])
    # Most items place alike: one class for all whose clicks give the same, their own name written {}.
    classes: list[str] = []
    of_item = {}
    for item, found in sorted(placing.items()):
        name = item.removeprefix('minecraft:')
        text = re.sub(rf'(?<=")(?:{re.escape(name)})(?=["\[ ])', '{}', json.dumps(found, sort_keys=True))
        if text not in classes:
            classes.append(text)
        of_item[item] = classes.index(text)
    parts = [lines('placing', of_item), ' "placing_classes": [\n  ' + ',\n  '.join(classes) + '\n ]']
    entries = len(of_item)
    for part in ('scenes', 'holders', 'hangers', 'dark'):
        same, other, more = both(part)
        sources += more
        if other:
            print(f'{part}: {len(other)} differ between the runs:', json.dumps(other)[:3000])
        if part in ('holders', 'hangers', 'dark'):
            # By item and answer: the supports that gave it.
            table: dict[str, dict] = {}
            for name, found in same.items():
                item, where = re.match(r'(\S+) (.*)', name).groups()
                table.setdefault(item, {}).setdefault(json.dumps(found, sort_keys=True), []).append(where)
            same = {item: [{'gives': json.loads(answer), 'on': where} for answer, where in answers.items()] for item, answers in table.items()}
        parts.append(lines(part, same))
        entries += len(same)
    text = '{\n' + ',\n'.join(parts) + '\n}\n'
    commit('block_clicks', 'block_clicks.json', text, entries, sources,
           'what a survival player places: every block item clicked seventeen ways on stone (placing), and block items on, under, in and beside '
           'other blocks (scenes, holders, hangers, dark). Cells are offsets from the clicked cell (placing) or from the player, who looks along +z.')
    print(f'{entries} entries, {len(classes)} classes of {len(of_item)} items, {len(text) // 1024} KB')


def picks() -> None:
    sources = runs('picks')
    # BDS gives cave vines a random age as they are placed.
    first, second = ({block: json.loads(re.sub(r'growing_plant_age=\d+', 'growing_plant_age=any', json.dumps(found))) for block, found in all_rows(path).items()}
                     for path in sources)
    same = {}
    for block, found in first.items():
        other = second[block]
        # A repeater goes out by itself a few ticks after it was placed lit: the run counts in which it still was.
        there = [one for one in (found, other) if one['block'].split('[')[0] == block] or [found]
        if any((one['plain'], one['with data']) != (there[0]['plain'], there[0]['with data']) for one in there):
            raise SystemExit(f'{block}: the runs differ: {found} {other}')
        same[block] = there[0]
    # The answer to one pick: what lands in the first slot of an empty inventory. Anything else is worth stopping for.
    def answer(block: str, found: list) -> dict | None:
        if not found:
            return None
        if len(found) != 1 or found[0][0] != 0:
            raise SystemExit(f'{block}: more than one stack, or not in the first slot: {found}')
        _, item, amount, *text = found[0]
        return {'item': f'minecraft:{item}', **({'amount': amount} if amount != 1 else {}), **({'text': text[0]} if text else {})}
    blocks, no_item, not_placed = {}, [], {}
    for block, found in sorted(same.items()):
        name = f'minecraft:{block}'
        if found['block'].split('[')[0] != block:
            not_placed[name] = found['by'] if found['by'].startswith('refused') else f"becomes {found['block'].split('[')[0]}"
            continue
        plain, data = answer(block, found['plain']), answer(block, found['with data'])
        if plain is None and data is None:
            no_item.append(name)
        else:
            blocks[name] = {'placed': found['block'], **({'by': 'script'} if found['by'] == 'script' else {}), **(plain or {'item': None}), **({'with_data': data} if data != plain else {})}
    nothing = ' "no_item": [\n  ' + ',\n  '.join(map(json.dumps, no_item)) + '\n ]'
    text = '{\n' + ',\n'.join([lines('blocks', blocks), nothing, lines('not_placed', not_placed)]) + '\n}\n'
    commit('block_picks', 'block_picks.json', text, len(same), sources,
           'every block whose own name /give refuses (and a few it knows), set by /setblock (or by the script API where it does not know the name) with its default states two blocks from a creative '
           'player with an empty inventory, and picked (BlockPickRequest) without and then with data: what is in the inventory four ticks later. '
           'no_item: nothing came of either pick. not_placed: the name is refused, or the block is another one a tick later, so it could not be picked.')
    refused = set(json.loads((summarize.MEASURED / 'item_blocks.json').read_text(encoding='utf-8'))['not_given'])
    given = {entry.get('item') for entry in blocks.values()} | {(entry.get('with_data') or {}).get('item') for entry in blocks.values()}
    print(f'{len(same)} blocks: {len(blocks)} give an item, {len(no_item)} nothing, {len(not_placed)} did not stand')
    print({why: sum(1 for one in not_placed.values() if one == why) for why in set(not_placed.values())}, [name for name, why in not_placed.items() if not why.startswith('refused')])
    print(f'refused items a pick gives after all: {sorted(refused & given)}')
    print('data makes a difference for', [name for name, entry in blocks.items() if 'with_data' in entry][:40])


def walks(rows: list) -> dict | str:
    """What a minute alone says of a mob: how fast it goes, how often, how long and how far it walks, where it looks."""
    place, steps, segments, turns = None, [], [], 0
    seen: dict[int, dict] = {}
    for tick, what, value in rows:
        seen.setdefault(tick, {})[what] = value
    if not seen or any(value.get('at') == 'gone' for value in seen.values()):
        return 'gone'
    still, start = 99, None
    for tick in range(min(seen), max(seen) + 1):
        now = seen.get(tick, {})
        at = now.get('at', place)
        far = 0.0 if place is None else ((at[0] - place[0]) ** 2 + (at[2] - place[2]) ** 2) ** 0.5
        if far > 0.004:
            steps.append((round(far, 3), at[1] == place[1]))
            if still > 5 or start is None:
                start = [tick, tick]
                segments.append(start)
            start[1] = tick
            still = 0
        else:
            still += 1
        if 'head' in now and far <= 0.004:
            turns += 1
        place = at
    level = sorted(step for step, flat in steps if flat)
    long = [end - begin + 1 for begin, end in segments if end - begin > 4]
    return {
        # The speed most steps on the level have: the plain walk.
        'speed': max(set(level), key=level.count) if level else 0,
        'fastest': max((step for step, _ in steps), default=0),
        'walks': len(long),
        'ticks a walk': round(sum(long) / len(long), 1) if long else 0,
        'ticks moving': len(steps),
        'ticks turning the head while still': turns,
    }


def living() -> None:
    sources = runs('living')
    table: dict[str, list] = {}
    for path in sources:
        for kind, case in json.loads(path.read_text(encoding='utf-8')).items():
            table.setdefault(kind, []).append(walks(case['rows']))
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_walks', 'mobs/walks.json', text, len(table), sources,
           'every mob alone in a pen for 1,200 ticks, once a run: the horizontal step most ticks on the level have, the longest, walks of more than five '
           'ticks and their length, ticks in which it moved, and ticks in which only its head did')
    print(len(table), 'mobs')


def swum(rows: list) -> dict | str:
    """What a minute in the pool says of a swimmer: how fast, how much, how deep, how steep, and where it leaves the water."""
    paths: dict[str, dict] = {}
    targets = []
    for tick, what, value in rows:
        if what == 'target':
            targets.append(value)
        elif what.startswith('at '):
            paths.setdefault(what[3:], {})[tick] = value
    if not paths or any('gone' in path.values() for path in paths.values()):
        return 'gone'
    # Those of a group are seen every fourth tick.
    apart = 4 if len(paths) > 1 else 1
    ticks = range(min(min(path) for path in paths.values()), max(max(path) for path in paths.values()) + 1, apart)
    steps, heights, pitches, near = [], [], [], []
    for path in paths.values():
        place, whole = None, []
        for tick in ticks:
            now = path.get(tick, place)
            if place is not None:
                steps.append(sum((a - b) ** 2 for a, b in zip(now[:3], place[:3])) ** 0.5 / apart)
            place = now
            whole.append(now)
            heights.append(now[1])
            pitches.append(now[3])
        path['whole'] = whole
    if len(paths) > 1:
        whole = [path['whole'] for path in paths.values()]
        for at in zip(*whole):
            near += [min(sum((a - b) ** 2 for a, b in zip(one[:3], other[:3])) ** 0.5 for other in at if other is not one) for one in at]
    share = lambda values, part: round(sorted(values)[int(part * (len(values) - 1))], 3)  # noqa: E731
    moving = [step for step in steps if step > 0.004]
    return {
        'step': [share(moving, part) for part in (0.5, 0.95, 1)] if moving else [0, 0, 0],
        'moving': round(len(moving) / len(steps), 2),
        'height': [share(heights, part) for part in (0, 0.05, 0.5, 0.95, 1)],
        'pitch': [min(pitches), max(pitches)],
        **({'to the nearest': share(near, 0.5)} if near else {}),
        **({'targets': sorted(set(targets) - {'none'})} if targets else {}),
    }


def swimmers() -> None:
    """M7: every water mob alone, ten of a kind, and one beside a player."""
    sources = runs('pool') + runs('pool_player')
    table: dict[str, list] = {}
    for path in sources:
        for kind, case in json.loads(path.read_text(encoding='utf-8')).items():
            table.setdefault(kind, []).append(swum(case['rows']))
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_swims', 'mobs/swims.json', text, len(table), sources,
           'every water mob in a pool of 16 x 16, 8 deep, with a shore to the south; once a run for 1,200 ticks, 500 beside a player: '
           'step in blocks a tick (middle, 95th of 100, longest) of the ticks it moved, the share of ticks it did, its height over the floor (least, 5th, middle, 95th, most; the water ends at 8), '
           'its pitch, for ten of a kind how far the nearest other is, and what it went for')
    print(len(table), 'scenes')


def natural() -> None:
    """M5: what BDS spawned by itself around a still player: how much, how near, in which groups."""
    labels = ['grass_block_midnight', 'grass_block_noon', 'sand_midnight', 'mycelium_midnight', 'stone_midnight', 'roof', 'kept']
    sources, table = [], {}
    for label in labels:
        path, = runs(f'spawning_{label}', 1)
        sources.append(path)
        (_, case), = json.loads(path.read_text(encoding='utf-8')).items()
        kinds: dict[str, list] = {}
        counts = []
        for tick, what, value in case['rows']:
            if what == 'there are':
                counts.append([tick, value])
            else:
                kinds.setdefault(what, []).append((tick, *value))
        entry = {}
        for kind, all_of in sorted(kinds.items()):
            away = [round(((x - 0.5) ** 2 + (y - 1) ** 2 + (z - 0.5) ** 2) ** 0.5, 1) for _, _, x, y, z, *_ in all_of]
            ticks = [one[0] for one in all_of]
            entry[kind] = {
                'spawned': len(all_of), 'groups': sorted((ticks.count(tick) for tick in set(ticks)), reverse=True),
                'away': [min(away), max(away)], 'on': sorted({one[5] for one in all_of}),
                **({'babies': babies} if (babies := sum('baby' in one for one in all_of)) else {}),
            }
        table[label] = {'mobs': entry, **({'there are': counts} if counts else {})}
    text = '{\n' + lines('platforms', table) + '\n}\n'
    commit('mob_spawning', 'mobs/spawning.json', text, len(table), sources,
           'a still creative player in the middle of a platform of 113 x 113 blocks, 15 over the glass that covers the flat world, 6,000 ticks each: every mob that came by itself, how many in one tick, '
           'how far from the player and on which block; taken away at once, but for `kept`, which counts them every 200 ticks')
    for label, entry in table.items():
        print(label, {kind: one['spawned'] for kind, one in entry['mobs'].items()})


def structures() -> None:
    """Whether a fortress's mobs come by the record BDS saved with the chunk (tag 119)."""
    sources, table = [], {}
    for edit in ('none', 'swap', 'floor', 'fortress', 'seed', 'seed-fortress', 'seed-empty', 'quarters', 'kinds'):
        path = runs(f'record_{edit}', 1)[-1]
        sources.append(path)
        run = json.loads(path.read_text(encoding='utf-8'))
        came: dict[str, dict] = {'floor': {}, 'fortress': {}}
        for _, what, value in run['mobs@2']['rows']:
            if ': ' not in what:
                continue
            place, kind = what.split(': ')
            _, _, on, *at = value
            if kind in ('wither_skeleton', 'blaze'):
                counts = came[place].setdefault(kind, {})
                if edit == 'quarters' and place == 'floor':
                    on = f"{on}, {'a piece' if at[0] < 0 else 'only the box'}"
                counts[on] = counts.get(on, 0) + 1
            else:
                came[place]['others'] = came[place].get('others', 0) + 1
        world = {(f'{what}, third session' if name == 'world@3' else what): value for name in ('world@1', 'world@2', 'world@3') for _, what, value in run.get(name, {}).get('rows', [])
                 if what not in ('edit', 'saved with other bytes', 'of those taken away') or what == 'of those taken away' and value['deleted']}
        table['seed-kinds' if edit == 'kinds' else edit] = {'ticks': max(tick for tick, *_ in run['mobs@2']['rows']) - 199, **came, **world}
        print(edit, {place: {kind: sum(on.values()) if isinstance(on, dict) else on for kind, on in mobs.items()} for place, mobs in came.items()})
    text = '{\n' + lines('edits', table) + '\n}\n'
    commit('mob_structure_record', 'mobs/structure_record.json', text, len(table), sources,
           'a plain floor of nether brick far from any fortress and a real fortress of seed 12345, a creative player at each; the records of tag 119 changed while the server was down '
           '(tools/bds-sweep/technical/scenarios/structure_record.py says how); then everything that came by itself within the ticks, by the block under it, taken away as it came. '
           'records: [chunks near the player that have one, those that name a fortress]')


def sessions(label: str) -> list[Path]:
    """The last one or two runs called `label`, the older first."""
    return runs(label, 1) if len(list((bds_runtime.RUNTIME / 'captures' / 'technical').glob(f'{label}-2*Z.json'))) < 2 else runs(label)


def village_records() -> None:
    """What BDS saved of the villages of `village_life`: standings and bounds, one value a session."""
    sources, table = [], {}
    # player: [whom, blows, whether the last one kills]
    acts = {'Hits1': ['grown', 1, False], 'Hits2': ['grown', 2, False], 'Hits5': ['grown', 5, False], 'Hits10': ['grown', 10, False], 'Hits14': ['grown', 14, False],
            'Hits15': ['grown', 15, False], 'Hits20': ['grown', 20, False], 'Kills': ['grown', 1, True], 'Kills3': ['grown', 3, True], 'Child1': ['child', 1, False],
            'Child4': ['child', 4, False], 'KillsChild': ['child', 1, True], 'Golem3': ['summoned golem', 3, False], 'KillsGolem': ['summoned golem', 1, True], 'Watches': [None, 0, False]}
    for part in (0, 1, 2):
        for n, path in enumerate(sessions(f'village_players_{part}')):
            sources.append(path)
            run = json.loads(path.read_text(encoding='utf-8'))
            scene = next(rows['rows'] for name, rows in run.items() if name.startswith('players'))
            who = {int(id_): name for name, id_ in next(value for _, what, value in scene if what == 'who is who').items()}
            children = next(value for _, what, value in scene if what == 'villagers, children')[1]
            stand = {who[one['ID']]: one['S'] for _, what, record in run['world']['rows'] if what.endswith('PLAYERS') for one in record['Players']}
            for name in who.values():
                whom, blows, kills = acts[name]
                # A villager summoned as a grown one is now and then a child: then 14 blows went to one.
                if part != 1 and children and stand.get(name, 0) < -blows:
                    whom = 'child'
                key = f'{blows} at a {whom}{", the last one deadly" if kills else ""}' if whom else 'nothing'
                row = table.setdefault(key, {}).setdefault('280 seconds later' if part == 2 else '40 seconds later', [])
                row.append(stand.get(name))
    text = '{\n "sessions": ' + json.dumps({f'part {part}': len(sessions(f'village_players_{part}')) for part in (0, 1, 2)}) + ',\n' + lines('standings', table) + '\n}\n'
    commit('technical_village_standings', 'technical/village_standings.json', text, len(table), sources,
           'a player each does one thing to a villager, child or golem of its own; its standing (S of the PLAYERS record) in the village as BDS saved it, one value a session, that long after the first blow, null where the village has no entry for it')
    print(text)
    sources, table = [], {}
    for part in range(8):
        for path in sessions(f'village_bounds_{part}') if list((bds_runtime.RUNTIME / 'captures' / 'technical').glob(f'village_bounds_{part}-2*Z.json')) else []:
            sources.append(path)
            run = json.loads(path.read_text(encoding='utf-8'))
            villages: dict[str, dict] = {}
            for _, what, record in run['world']['rows']:
                if match := re.match(r'village (\d+) (INFO|POI)', what):
                    villages.setdefault(match[1], {})[match[2]] = record
            for index, name in enumerate(name for name in run if ' from the ' in name):
                far = int(name.split()[0])
                # A bed is saved by its head, a block east of its foot.
                x, z = 9 - far // 2, 8 + (62 if index else -62)
                found = []
                for village in villages.values():
                    info = village['INFO']
                    if abs((info['Z0'] + info['Z1']) / 2 - z) > 40:
                        continue
                    beds = sorted(one['X'] - x for owner in village.get('POI', {}).get('POI', []) for one in owner['instances'] if one.get('Name') == 'villager')
                    found.append({'west to east': [info['X0'] - x, info['X1'] - x], 'down to up': [info['Y0'] + 60, info['Y1'] + 60], 'north to south': [info['Z0'] - z, info['Z1'] - z], 'claimed beds at': beds,
                                  'by villager, in the order of the record': [[[one['Name'], one['X'] - x, one['Z'] - z] for one in owner['instances'] if one.get('Name')] for owner in village.get('POI', {}).get('POI', [])]})
                table.setdefault(name, []).append(sorted(found, key=lambda one: one['west to east']))
    text = '{\n' + lines('last bed', table) + '\n}\n'
    commit('technical_village_bounds', 'technical/village_bounds.json', text, len(table), sources,
           'a village of one or two beds, and 1,000 ticks later one more bed with a villager of its own so many blocks east of the first: the villages BDS saved, their bounds, claimed beds and each villager\'s places (`villager` is its bed) as blocks from the head of the first bed; '
           'one list a session')
    print(text)


def village_reach() -> None:
    """How far a villager that stands still takes work, a bed and a bell, one answer a session (`villages`)."""
    folder = bds_runtime.RUNTIME / 'captures' / 'technical'
    cells = [(48, -60, 68), (-102, -60, 68), (48, -60, -52), (-102, -60, -52)]
    sources, table = [], {'work': {}, 'bed': {}, 'bell': {}}
    for what, parts in {'job': 5, 'claim': 4, 'bell': 8}.items():
        for part in range(parts):
            for path in [file for file in sorted(folder.glob(f'villages_{what}{part}-2*Z.json'))][-2:]:
                sources.append(path)
                run = json.loads(path.read_text(encoding='utf-8'))
                world = {name.split(' taken')[0]: value for _, name, value in run.get('world', {'rows': []})['rows'] if ' taken' in name}
                for (name, scene), (x, _, z) in zip([one for one in run.items() if one[0] != 'world'], cells):
                    if what == 'job':
                        # The tick at which it had its work; a nitwit (14) never takes any.
                        answer = next((tick for tick, row, value in scene['rows'] if row.startswith('profession') and value not in (0, 14)), None)
                    else:
                        near = [at for _, at in world['beds' if what == 'claim' else 'bells'] if abs(at[0] - x) < 40 and abs(at[2] - z) < 40]
                        answer = bool(near)
                    table[{'job': 'work', 'claim': 'bed'}.get(what, what)].setdefault(re.sub(r'^(job|claim|bell) ', '', name), []).append(answer)
    text = '{\n' + ',\n'.join(lines(name, rows) for name, rows in table.items() if rows) + '\n}\n'
    commit('technical_village_reach', 'technical/village_reach.json', text, sum(map(len, table.values())), sources,
           'a villager held still from its first tick, and a fletching table, a bed (its head) or a bell so many blocks from it (`... away`: to the east) or higher or lower, one answer a session: `work`: the tick at which it had its profession, null within 700 ticks; '
           '`bed` and `bell`: whether it had taken it after 700 ticks, by the saved village record. With the table there is a bed two blocks beside it, but for `a job, no bed`; with the bell as well')
    print(text)


def village_newcomers() -> None:
    """When and where golems and cats come to a village (`village_life MODE=golems TAKE=1`, `MODE=cats`)."""
    sources, table = [], {}
    for label in ('village_golems', 'village_golem_rules', 'village_cats'):
        for path in sessions(label):
            sources.append(path)
            for name, scene in json.loads(path.read_text(encoding='utf-8')).items():
                if name == 'world':
                    continue
                rows = scene['rows']
                came = {f'{kind}s': [[tick, *value[1:]] for tick, what, value in rows if what == kind] for kind in ('iron_golem', 'cat')}
                # With TAKE=1 there is never one left to count.
                there = {} if 'golem' in label else {'cats there, every 400 ticks': [[tick, value] for tick, what, value in rows if what == 'cats']}
                name = name.replace('one without a bed', 'one walled in after it had its bed')
                table.setdefault(name + (', each taken away at once' if 'golem' in label else ''), []).append({**came, **there})
    text = '{\n' + lines('villages', table) + '\n}\n'
    commit('technical_village_newcomers', 'technical/village_newcomers.json', text, len(table), sources,
           'four villages about 100 blocks from the player for 8,000 ticks, their villagers with a bed each and some with work: the tick each iron golem and cat came and its place from the village\'s origin (the middle of its bounds is at -13, -9), one entry a session. '
           'A nitwit among them leaves one fewer at work. Cats that are left there despawn in between')
    print(len(text) // 1024, 'KB')


def village_pool() -> None:
    """Which places of a village a villager gets that stands far from all of them (`villages` with `VILLAGES=pool0` .. `pool2`)."""
    folder = bds_runtime.RUNTIME / 'captures' / 'technical'
    sources, table = [], {}
    for part in range(3):
        cells = [(48, 68), (-102, 68), (48, -52), (-102, -52)] if part == 0 else [(-102, 68), (-102, -52)]
        for path in sorted(folder.glob(f'villages_pool{part}-2*Z.json'))[-2:]:
            sources.append(path)
            run = json.loads(path.read_text(encoding='utf-8'))
            world = {name.split(' taken')[0]: value for _, name, value in run['world']['rows'] if ' taken' in name}
            for (name, scene), (x, z) in zip([one for one in run.items() if one[0] != 'world'], cells):
                far = int(name.split()[3])
                row = {}
                for who, at in (('founder', 0), ('other', far)):
                    # Both are held still: whose places these are is told by where it stands.
                    row[who] = {kind: next(([place[0] - x, place[2] - z] for person, place in places if person != 'gone' and abs(person[0] - x - at) < 3 and abs(person[2] - z) < 3), None) for kind, places in world.items()}
                    # The villagers in the order the script saw them: the founder is the one at 0.
                    index = next((what.split()[1] for _, what, at_ in scene['rows'] if what.startswith('at ') and abs(at_[0] - at) < 3), None)
                    jobs = [[tick, value] for tick, what, value in scene['rows'] if what == f'profession {index}' and value]
                    row[who]['profession from tick'] = jobs[0] if jobs else None
                table.setdefault(name, []).append(row)
    known: dict[str, list] = {}
    for path in sorted(folder.glob('village_known-2*Z.json'))[-2:]:
        sources.append(path)
        run = json.loads(path.read_text(encoding='utf-8'))
        world = {name.split(' taken')[0]: value for _, name, value in run['world']['rows']}
        for name, (x, z) in zip([one for one in run if one != 'world'], [(48, 68), (-102, 68), (48, -52), (-102, -52)]):
            here = lambda place: place != 'gone' and -20 < place[0] - x < 75 and abs(place[2] - z) < 30  # noqa: E731, B023
            rel = lambda place: [int(place[0] - x // 1), int(place[2] - z // 1)]  # noqa: E731, B023
            known.setdefault(name, []).append({'members at': [rel(place) for place in world['members at'] if here(place)], 'beds: villager at, head at': [[rel(who), rel(bed)] for who, bed in world['beds'] if here(bed)]})
    text = '{\n' + lines('villages', table) + ',\n' + lines('known', known) + '\n}\n'
    commit('technical_village_pool', 'technical/village_pool.json', text, len(table), sources,
           'a villager held still at 0, 0 beside three beds (heads at 1, 2 and 1, 4 and 1, 6), three tables (-3, 2 and -3, 4 and -3, 6) and a bell (-3, 0), and another one held still so many blocks to the east, 1,200 ticks by day: the places each had by the saved village record, '
           'as [x, z] from the founder, and the tick of its profession (14: a nitwit, which takes no work). `known` (`village_known.js`): a founder at 0, 0 beside a bed (head at 1, 2), a free bed at 45 or 27 and another villager held 20 blocks further east, out of its own reach of that bed; '
           'where one saw it, it stood at 24 beside two free beds (27, 0 and 27, 3), was killed or moved to the founder at tick 400, and the far one came at 600; members and beds by the record after 1,800 ticks. One entry a session')
    print(text)


def piston_heads() -> None:
    """What becomes of an extended piston that loses its head or its base (`piston_heads`, and by a player's hand)."""
    sources, table = [], {}
    for label in ('piston_heads', 'piston_heads_player'):
        for path in sessions(label):
            sources.append(path)
            for name, scene in json.loads(path.read_text(encoding='utf-8')).items():
                start = scene['rows'][0][0]
                row: dict[str, list] = {'base': [], 'head': [], 'front': [], 'drops': []}
                seen = set()
                for tick, what, value in scene['rows']:
                    if what in row and what != 'drops':
                        row[what].append([tick - start, value.split('[')[0]])
                    elif '#' in what and what not in seen and value:
                        seen.add(what)
                        # Seen first further off, it is a neighbour's, thrown or washed over.
                        if isinstance(value[-1], str) and value[0] < 4:
                            row['drops'].append([tick - start, value[-1]])
                    elif what == 'in the chest' and value != 'none':
                        row['the chest holds'] = value
                table.setdefault(name, []).append(row)
    differ = [name for name, rows in table.items() if any(row != rows[0] for row in rows)]
    # One row where both sessions are the same.
    table = {name: rows if name in differ else rows[0] for name, rows in table.items()}
    text = '{\n' + lines('pistons', table) + '\n}\n'
    commit('technical_piston_heads', 'technical/piston_heads.json', text, len(table), sources,
           'a piston facing east with a stone in front of it, power beside its back from tick 10 to 50 (30 in "after the power went"; 70 for a player) and again from 80 (110): each block as [tick, what it is from then on], what dropped as [tick, item]. Without another tick in its name the blow falls at 30; '
           'a player starts to dig then. "as it came out": the head is taken away in tick 14, in which it appears, and the thing is set at 24, otherwise at 34. A list of two where the sessions differ')
    print(len(table), 'cells,', len(text) // 1024, 'KB, sessions differ in', differ)


def village_children() -> None:
    """How many children two villagers have by beds and bread, when, and what each costs."""
    sources, table = sessions('village_children'), {}
    for path in sources:
        run = json.loads(path.read_text(encoding='utf-8'))
        for name, scene in run.items():
            if name == 'world':
                continue
            born, before = [], 0
            for tick, what, value in scene['rows']:
                if what == 'villagers, children' and value[1] > before:
                    born.append(tick)
                    before = value[1]
            carried = [sorted(value, reverse=True) for tick, what, value in scene['rows'] if what == 'carry' and tick][-1]
            table.setdefault(name, []).append({'children at': born, 'loaves left': carried})
    text = '{\n' + lines('scenes', table) + '\n}\n'
    commit('technical_village_children', 'technical/village_children.json', text, len(table), sources,
           'two villagers without a trade in a pen, 12 loaves each at 100, a village of their own; the ticks at which one more child was there and what every villager carried at 4,000, one entry a session '
           '(the first session looked every 200 ticks, the second every 10)')
    print(text)


def tempt_sounds() -> None:
    """The ticks of every `tempt` sound of the striders and cats of `tempting`, from the client's captures (`BDS_SWEEP_BIN`)."""
    import technical_wire
    sources, table = sessions('tempting'), {}
    for path in sources:
        start, heard = None, {}
        for line in technical_wire.dump(path, 'LevelSoundEvent,Text', 'Fungus'):
            tick = int(line.split(' ', 1)[0])
            if start is None and 'bds-sweep:mark' in line and ' walks' in line:
                start = tick
            if 'sound_event: "tempt"' in line:
                mob = re.search(r'actor_identifier: "minecraft:(\w+)"', line)[1], re.search(r'actor_unique_id: (-?\d+)', line)[1]
                heard.setdefault(mob, []).append(tick)
        for (kind, _), ticks in sorted(heard.items()):
            table.setdefault(kind, []).append([tick - start for tick in ticks])
    text = '{\n' + lines('tempt at', table) + '\n}\n'
    commit('technical_tempt_sounds', 'technical/tempt_sounds.json', text, sum(map(len, table.values())), sources,
           'two striders after a player with warped fungus and two cats after one with raw cod, each player walking for 1,000 ticks and then standing for 900: the ticks of every tempt sound, a row a mob and session, from the tick '
           'the players began to walk (they took the food in hand about 100 ticks before)')
    gaps = {kind: sorted(b - a for row in rows for a, b in zip(row, row[1:])) for kind, rows in table.items()}
    print(text, {kind: (len(all_), all_[0], all_[-1], sum(all_) / len(all_)) for kind, all_ in gaps.items()})


def few_commands() -> None:
    """2 to 9 repeating command blocks alone in a chunk: how the order of one tick follows from that of the tick before."""
    sources, table = sessions('order_commands_few'), {}
    for path in sources:
        for name, scene in json.loads(path.read_text(encoding='utf-8')).items():
            orders = [[int(n) for n in value.split()] for _, what, value in scene['rows'] if what == 'order']
            steps = {tuple(one.index(n) for n in two) for one, two in zip(orders, orders[1:])}
            table.setdefault(name, []).append({'first tick': orders[0], 'next': [list(step) for step in sorted(steps)], 'ticks': len(orders)})
    if any(one != rows[0] for rows in table.values() for one in rows) or any(len(rows[0]['next']) != 1 for rows in table.values()):
        raise SystemExit('the sessions differ, or a step does')
    table = {name: {**rows[0], 'next': rows[0]['next'][0], 'sessions': len(rows)} for name, rows in table.items()}
    text = '{\n' + lines('order', table) + '\n}\n'
    commit('technical_order_commands_few', 'technical/order_commands_few.json', text, len(table), sources,
           'repeating command blocks alone in a chunk, set in the order of their numbers: the order they ran in in the first tick, and `next`, which one of a tick (counted from 0 in the order they ran) runs '
           'first, second and so on in the next: the same step in every tick of every session')
    print(text)


# Width, height and `hard_distance` of the mobs in the scenes of `leads`.
LED = {'cow': (0.9, 1.3, 7), 'wolf': (0.6, 0.8, 7), 'camel': (1.7, 2.375, 7)}


def lead_pull() -> None:
    """The first pull of a lead on a mob that stands: BDS's velocity a tick after its holder was put so far away, and what the rule of the note gives.

    `lead-pull FILE FILE`: the two sessions of the `leads` group."""
    sources = [Path(name) for name in sys.argv[2:]]
    table: dict[str, list] = {}
    worst = 0.0
    for path in sources:
        for scene in json.loads(path.read_text(encoding='utf-8')).values():
            for _, title, *rest in scene['rows']:
                title, rows = (title, rest[0]) if 'holder' in title else (rest[0][0], rest[0][-1]) if isinstance(rest[0], list) and rest[0] else ('', [])
                found = re.match(r'(\w+), holder ([\d.]+) away(?: and ([\d.]+) up)?$', str(title))
                if not found or found[1] not in LED or not isinstance(rows, list):
                    continue
                at: dict[str, dict] = {}
                for tick, what, value in rows:
                    at.setdefault(what.replace(f'{found[1]} 0', 'mob'), {})[tick] = value
                last = lambda what, tick: at[what][max(t for t in at[what] if t <= tick)]  # noqa: E731, B023
                if last('mob is held by', 12) != 'player' or any(abs(v) > 0.001 for v in last('mob speed', 11)):
                    continue
                far, up = float(found[2]), float(found[3] or 0)
                # `/tp` takes a whole number for the middle of the block.
                far -= 0.5 * float(far + 0.5).is_integer()
                x, y, z, yaw = last('mob', 11)
                width, height, hard = LED[found[1]]
                turn = math.radians(yaw)
                way = [0.5 - (x - math.sin(turn) * width / 2), up + 0.9 - (y + height / 2), 3.5 - far - (z + math.cos(turn) * width / 2)]
                length = math.hypot(*way)
                if length <= hard:
                    continue
                share = 0.3 if way[1] < 0 else 1
                pull = [share * k * (length - hard) * part / length for k, part in zip((0.8, 0.2, 0.8), way)]
                told = last('mob speed', 12)
                # On the ground the speed is gravity's, of which the drag takes a part unless the holder falls as fast.
                worst = max(worst, abs(pull[0] - told[0]), abs(pull[2] - told[2]), min(abs(max(pull[1] - 0.0784 + drag, 0) - told[1]) for drag in (0, 0.0784 * 0.11)))
                table.setdefault(f'{found[1]}, {far:g} away, {up:g} up', []).append(told)
    text = '{\n' + lines('speed a tick later', table) + '\n}\n'
    commit('technical_lead_pull', 'technical/lead_pull.json', text, len(table), sources,
           'a mob that stands at yaw 0 (+z), its holder put so many blocks to -z of it, feet to feet, and so many up; the speed of the mob in the next tick, blocks a tick on x, y and z, one entry a session in which it still stood')
    print(text, f'the rule is off by {worst:.4f} at most, {sum(map(len, table.values()))} pulls')


def met(path: list, told: list) -> dict:
    """What one mob did beside a player: how far off it was, how fast, its blows."""
    at = lambda tick: next(place for place in reversed(path) if place[0] <= tick)  # noqa: E731
    steps = [round(((b[1] - a[1]) ** 2 + (b[3] - a[3]) ** 2) ** 0.5, 3) for a, b in zip(path, path[1:]) if b[0] == a[0] + 1 and a[2] == b[2]]
    steps = [step for step in steps if step > 0.004]
    said = {
        'far at 60, 120, 240': [round(at(tick)[5], 1) for tick in (60, 120, 240)],
        'nearest': min(place[5] for place in path),
        'speed': max(sorted(set(steps)), key=steps.count) if steps else 0,
    }
    if gone := next((tick for tick, what, _ in told if what == 'gone'), None):
        said['gone'] = gone
    blows: dict[str, list] = {}
    for tick, what, value in told:
        if what == 'hurts the player':
            damage, cause, by, thrown = value
            blows.setdefault(' '.join(filter(None, (cause, by, thrown))), []).append((tick, damage))
    for by, hits in blows.items():
        gaps = sorted(b[0] - a[0] for a, b in zip(hits, hits[1:]))
        said.setdefault('hurts', {})[by] = {'first': hits[0][0], 'times': len(hits), 'damage': sorted({damage for _, damage in hits}),
                                            **({'every': gaps[len(gaps) // 2]} if gaps else {})}
    return said


def meeting() -> None:
    table: dict[str, dict] = {}
    sources = runs('meeting')
    for path in sources:
        for case in json.loads(path.read_text(encoding='utf-8')).values():
            for _, name, value in case['rows']:
                if isinstance(value, dict) and value.get('path'):
                    kind, way = name.split(', ')
                    table.setdefault(way, {}).setdefault(kind, []).append({**({'holds': value['holds']} if 'holds' in value else {}), **met(value['path'], value['told'])})
    for mobs in table.values():
        for kind, minutes in mobs.items():
            if len(minutes) == 2 and minutes[0] == minutes[1]:
                mobs[kind] = minutes[:1]
    text = '{\n' + ',\n'.join(lines(way, dict(sorted(mobs.items()))) for way, mobs in sorted(table.items())) + '\n}\n'
    commit('mob_meetings', 'mobs/meetings.json', text, sum(map(len, table.values())), sources,
           'every mob six blocks in front of a survival player at night, for 300 to 400 ticks: one that stands there, one that hit it once, one that holds the '
           'first item of its tempt goal; how far off it was after 60, 120 and 240 ticks, the nearest it came, the step most ticks have, and what hurt the '
           'player, when first, how often and how much; two runs, one entry where they agree')
    print({way: len(mobs) for way, mobs in table.items()})


def surroundings() -> None:
    """Every mob in every surrounding: what hurts it, from when on, how often, and how it ends."""
    table: dict[str, dict] = {}
    sources = []
    for part in sorted({path.stem.rsplit('-', 1)[0] for path in (bds_runtime.RUNTIME / 'captures' / 'technical').glob('surroundings_*-*.json')}):
        both_runs = runs(part)
        sources += both_runs
        for n, path in enumerate(both_runs):
            for name, case in json.loads(path.read_text(encoding='utf-8')).items():
                kind, place = name.split(' ', 1)
                hurt: dict[str, list] = {}
                end, last = None, None
                for tick, what, value in case['rows']:
                    if what == 'hurt':
                        hurt.setdefault(value[1], []).append((tick, value[0]))
                    elif what in ('gone', 'end'):
                        end = [tick, value] if what == 'gone' else value
                    elif what == 'state':
                        last = value
                said = {'end': end, **({'state': last} if last else {})}
                for cause, blows in hurt.items():
                    gaps = sorted(b[0] - a[0] for a, b in zip(blows, blows[1:]))
                    said[cause] = {'first': blows[0][0] - 2, 'times': len(blows), 'damage': sorted({damage for _, damage in blows}), **({'every': gaps[len(gaps) // 2]} if gaps else {})}
                table.setdefault(place, {}).setdefault(kind, [None, None])[n] = said
    # Runs that agree say it once.
    for mobs in table.values():
        for kind, (one, two) in mobs.items():
            mobs[kind] = one if one == two else [one, two]
    text = '{\n' + ',\n'.join(lines(place, mobs) for place, mobs in sorted(table.items())) + '\n}\n'
    entries = sum(map(len, table.values()))
    commit('surroundings', 'surroundings.json', text, entries, sources,
           'every mob a minute in each surrounding, without a player: by cause the tick of the first hurt, how many, the usual gap and the damage; '
           'end is [height, health] or [tick, what is there instead]')
    print(entries, 'cells in', len(table), 'surroundings;', sum(isinstance(v, list) for mobs in table.values() for v in mobs.values()), 'differ between the runs')


# What the script API says of a component when the definition says nothing: left out of the table.
DULL = {
    'breathable': {'totalSupply': 15, 'suffocateTime': 0, 'inhaleTime': 0, 'breathesAir': True, 'breathesWater': False, 'breathesLava': True, 'breathesSolids': False, 'generatesBubbles': True},
    'rideable': {'crouchingSkipInteract': True, 'interactText': '', 'controllingSeat': 0, 'pullInEntities': False, 'riderCanInteract': False, 'passengerMaxWidth': 0},
}


def makeup(rows: list) -> dict:
    """What one mob is made of, without what every mob has and what is drawn by lot."""
    out: dict = {}
    for _, what, value in rows:
        if what in ('health', 'movement', 'underwater_movement', 'lava_movement'):
            if what in ('health', 'movement') or value['defaultValue'] != 0.02:
                out[what] = value['effectiveMax'] if what == 'health' else value['defaultValue']
        elif what == 'type_family':
            out['families'] = sorted(value['getTypeFamilies'])
        elif what in ('head', 'name', 'came'):
            out[what] = value
        elif what in ('fall', 'is_hidden_when_invisible', 'onfire', 'variant', 'mark_variant', 'skin_id', 'color', 'color2', 'strength'):
            continue
        elif what.startswith('navigation.'):
            # The switches that are on.
            out[what] = sorted(key for key, one in value.items() if one)
        else:
            said = {key: one for key, one in value.items() if DULL.get(what, {}).get(key, ()) != one and key not in ('isLeashed', 'isTamed', 'getSeats')}
            if said or what not in DULL:
                out[what] = said
    return out


def mobs() -> None:
    sources, table = [], {}
    pair = runs('census')
    sources += pair
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in pair)
    falls: dict[str, list] = {}
    for name in first:
        kind, how = name.split(', ')
        one, two = (makeup(run[name]['rows']) for run in (first, second))
        # Size, breed and the like are drawn at the spawn: what both runs agree on is the mob's.
        same = {key: value for key, value in one.items() if two.get(key) == value}
        table.setdefault(kind, {})[how] = same
        fall = [next((value for _, what, value in run[name]['rows'] if what == 'fall'), None) for run in (first, second)]
        if how == 'plain' and fall[0] == fall[1]:
            falls.setdefault(json.dumps(fall[0]), []).append(kind)
    for kinds in table.values():
        plain = kinds['plain']
        for how in ('born', 'named'):
            # Only what makes it another one than the plain mob.
            other = kinds[how]
            lacks = [key for key in plain if key not in other]
            kinds[how] = {key: value for key, value in other.items() if plain.get(key) != value} | ({'lacks': lacks} if lacks else {})
    drops: dict[str, dict] = {}
    pair = runs('falling')
    sources += pair
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in pair)
    for name in first:
        kind, height = name.split(' from ')
        found = [next((value for _, what, value in run[name]['rows'] if what == 'fell'), None) for run in (first, second)]
        if found[0] and found[1]:
            # The damage of the first landing: some hop on afterwards.
            lost = [value['damage'][0] if value['damage'] else 0 for value in found]
            drops.setdefault(kind, {})[height] = lost[0] if lost[0] == lost[1] else lost
    spoils: dict[str, dict] = {}
    pair = runs('spoils')
    sources += pair
    for path in pair:
        for case in json.loads(path.read_text(encoding='utf-8')).values():
            for _, what, value in case['rows']:
                kind, way = what.split(', ')
                items, experience, _, *others = value
                said = spoils.setdefault(kind, {}).setdefault(way, {'kills': 0, 'experience': [], 'items': {}})
                said['kills'] += 1
                said['experience'].append(experience)
                for stack in items:
                    name, amount = stack.split('*')
                    said['items'].setdefault(name.split(' ')[0], []).append(int(amount.split(' ')[0]))
                for other in {name for names in others for name in names}:
                    said.setdefault('leaves', {})[other] = said.setdefault('leaves', {}).get(other, 0) + 1
    for ways in spoils.values():
        for said in ways.values():
            said['experience'] = sorted(said['experience'])
            # How many of the kills gave the item, the least and the most.
            said['items'] = {name: [len(counts), min(counts), max(counts)] for name, counts in sorted(said['items'].items())}
    text = '{\n' + ',\n'.join([
        lines('mobs', table),
        ' "falls": [\n  ' + ',\n  '.join(json.dumps({'mobs': kinds, 'height': json.loads(path)}) for path, kinds in falls.items()) + '\n ]',
        lines('hurt_by_falls', drops), lines('spoils', spoils)]) + '\n}\n'
    commit('mob_census', 'mobs/census.json', text, len(table), sources,
           'every actor /summon makes, as it comes, by its birth event and named: what the script API says of its components (what every mob has is left out), its height '
           'above the floor for 40 ticks after it was let go 20 blocks up, the health it loses on stone from 4, 8, 23 and 24 blocks, and what it leaves and pays killed by '
           'a player, by a fall and by /kill: per item in how many kills, the least and the most.')
    print(len(table), 'kinds,', len(falls), 'ways to fall,', len(text) // 1024, 'KB')


def at_tick(rows: list, name: str, tick: int) -> object:
    """The last value `name` had up to a tick."""
    value = None
    for when, what, now in rows:
        if what == name and when <= tick:
            value = now
    return value


def pushed() -> None:
    """M3: who a piston moves and how far, who presses which plate, what a cow and a minecart do to each other's bodies."""
    sources, tables = [], []

    def grid(group: str, split: str, answer) -> None:
        pair = runs(group)
        sources.extend(pair)
        first, second = (json.loads(path.read_text(encoding='utf-8')) for path in pair)
        table: dict[str, dict] = {}
        for name in first:
            kind, how = name.split(split, 1)
            one, two = (answer(how, run[name]['rows']) for run in (first, second))
            table.setdefault(kind, {})[how] = one if one == two else {'runs': [one, two]}
        tables.append(lines(group, table))
        print(group, len(table), 'kinds,', sum(isinstance(v, dict) and 'runs' in v for t in table.values() for v in t.values()), 'cells differ between the runs')

    def way(start: object, end: object) -> object:
        if not isinstance(start, list) or not isinstance(end, list):
            return end if start is not None else 'was never there'
        return [round(b - a, 2) + 0.0 for a, b in zip(start, end)]

    def piston(_: str, rows: list) -> dict:
        # The head comes at 12 and goes at 32.
        start = at_tick(rows, 'at', 11)
        said = {'out': way(start, at_tick(rows, 'at', 31)), 'back': way(start, at_tick(rows, 'at', 44))}
        health = [value for _, what, value in rows if what == 'at health']
        if len(health) > 1:
            said['health'] = health
        if any(what == 'head' and value == 'air' and 14 < tick < 32 for tick, what, value in rows):
            said['the piston'] = 'stays in'
        return said

    def plate(_: str, rows: list) -> object:
        seen = [[tick, int(re.search(r'\d+', value)[0]) if 'signal' in value else value.split('[')[-1].rstrip(']')] for tick, what, value in rows if what in ('plate', 'button')]
        return seen[1:] or 'nothing'

    grid('pushing', ', ', piston)
    grid('plates', ' on ', plate)
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_pushes', 'mobs/pushed.json', text, sum(t.count('\n') for t in tables), sources,
           'pushing: how far each actor is from where it stood 20 ticks after a piston head came (out) and 12 after it went back (back), by the way it stood to it; '
           'plates: [tick, signal] of each plate from the coming of the actor at tick 4 to its going at 40')


def handled() -> None:
    """M4: reach, leads, hands, names that stay and mobs that go."""
    sources, tables, entries = [], [], 0

    def part(group: str, read) -> None:
        nonlocal entries
        pair = runs(group)
        sources.extend(pair)
        first, second = (read(json.loads(path.read_text(encoding='utf-8'))) for path in pair)
        table = {name: value if second.get(name) == value else {'runs': [value, second.get(name)]} for name, value in first.items()}
        tables.append(lines(group, table))
        entries += len(table)
        print(group, len(table), 'trials,', sum(isinstance(value, dict) and 'runs' in value for value in table.values()), 'differ between the runs')

    def notes(run: dict) -> dict:
        return {what: value for case in run.values() for _, what, value in case['rows']}

    def changes(run: dict) -> dict:
        return {name: case['rows'] for name, case in run.items()}

    def gone(run: dict) -> dict:
        table: dict[str, dict] = {}
        for name, case in run.items():
            who, far = name.rsplit(', ', 1)
            said = {what: value for _, what, value in case['rows']}
            table.setdefault(who, {})[f'{said["really"]:g}'] = said.get('gone', 'stays') if said.get('there') else 'never there'
        return {who: dict(sorted(far.items(), key=lambda one: float(one[0]))) for who, far in table.items()}

    part('reach', notes)
    part('conversions', changes)
    part('leads', notes)
    part('hands', notes)
    part('despawns', gone)
    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_hands', 'mobs/hands.json', text, entries, sources,
           'reach: whether a click or a blow counted, by the distance from the eye to the box; conversions: what stands in the cell of a mob that turns into another, '
           '[tick, what, value] on every change (kind | name | tags | worn); leads and hands: the same for what a player does with a lead, food, dye, a bucket; '
           'despawns: the tick each was gone, by its distance from the only player, within 2,400 ticks')


if __name__ == '__main__':
    {'stack-sizes': stack_sizes, 'clicks': clicks, 'picks': picks, 'living': living, 'meeting': meeting, 'surroundings': surroundings, 'mobs': mobs, 'pushed': pushed, 'handled': handled, 'swimmers': swimmers, 'natural': natural, 'structures': structures, 'village-records': village_records, 'village-children': village_children, 'village-reach': village_reach, 'village-newcomers': village_newcomers, 'village-pool': village_pool, 'piston-heads': piston_heads, 'lead-pull': lead_pull, 'few-commands': few_commands, 'tempt-sounds': tempt_sounds}[sys.argv[1]]()
