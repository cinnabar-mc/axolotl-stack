"""Compact tables out of the runs that answer docs/research/verification-backlog.md, with what our own data says.

    python tools/bds-sweep/backlog_tables.py stack-sizes | clicks | block-surroundings | picks | breaks | drops-many | holders | creative | living | surroundings | mobs | pushed | handled | meeting | swimmers | natural | structures | village-records | village-children | pick-names | growth | bone-meal | poplars | borders | settling | note-blocks

Each command takes the last two runs of its group (`technical.py run GROUP --repeat 2`), stops when they differ
where nothing is random, writes a file under `crates/unastar-data/data/measured/` with its manifest entry and prints
the rows that differ from ours.
"""

from __future__ import annotations

import ast
import functools
import hashlib
import json
import os
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bds_runtime  # noqa: E402
import native  # noqa: E402
import summarize  # noqa: E402

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
DUMP = REPO / 'target' / 'debug' / 'bds-sweep-dump.exe'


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


def ours_alone(value):
    """Block texts with the states of our palette, sorted: the script API also shows states of old names (`color`, `direction`),
    and `minecraft:facing_direction` beside `facing_direction`. An age BDS draws at random is `any`."""
    if isinstance(value, dict):
        return {key: ours_alone(one) for key, one in value.items()}
    match = re.fullmatch(r'(\w+)\[(.*)\](.*)', value) if isinstance(value, str) else None
    if not match:
        return value
    name, states, rest = match.groups()
    known = palette()[name]
    kept = []
    for state in states.split(','):
        key, text = state.split('=')
        if text in known.get(key, ()):
            kept.append(f'{key}=any' if key in ('growing_plant_age', 'twisting_vines_age', 'weeping_vines_age') else state)
    return name + (f'[{",".join(sorted(kept))}]' if kept else '') + rest


@functools.cache
def palette() -> dict[str, dict[str, set[str]]]:
    """Per block its states and the texts of their values, as the scripts write them."""
    out: dict[str, dict[str, set[str]]] = {}
    for entry in native.block_states(typed=True):
        name, states = entry['name'], entry['states']
        block = out.setdefault(name.removeprefix('minecraft:'), {})
        for key, value in states.items():
            block.setdefault(key.removeprefix('minecraft:'), set()).add(str(value).lower() if isinstance(value, bool) else str(value))
    return out


def settled(name: str, again: str) -> tuple[dict, list[Path]]:
    """What every run of `name` says; where its two runs differ, what most of them and of the runs of `again` say, which hold those
    trials only (a click of a crowded server comes a tick late now and then)."""
    sources = runs(name) + (runs(again, 3) if any((bds_runtime.RUNTIME / 'captures' / 'technical').glob(f'{again}-*.json')) else [])
    found = [ours_alone(all_rows(path)) for path in sources]
    if found[0].keys() != found[1].keys():
        raise SystemExit(f'{name}: the runs hold different trials')
    out, open_ = {}, {}
    for key, tries in found[0].items():
        # A trial of `placing` holds its 17 clicks, any other is one.
        split = name == 'placing'
        out[key] = {}
        for part in tries if split else [None]:
            said = [json.dumps(run[key][part] if split else run[key], sort_keys=True) for run in found if key in run]
            most = max(set(said), key=said.count)
            # A trial played again counts by those runs alone: it is played again because the first ones went wrong.
            if not split and len(said) == 5:
                most = max(set(said[2:]), key=said[2:].count)
                if said[2:].count(most) < 2:
                    open_[key] = said
            elif said[0] != said[1] and (len(said) < 5 or said.count(most) < 3):
                open_[f'{key} {part or ""}'] = said
            if split:
                out[key][part] = json.loads(most)
            else:
                out[key] = json.loads(most)
    if open_:
        raise SystemExit(f'{name}: no answer most runs give: {json.dumps(open_)[:3000]}')
    return out, sources


def clicks() -> None:
    placing, sources = settled('placing', 'again')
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
    text = '{\n' + ',\n'.join(parts) + '\n}\n'
    commit('block_clicks', 'block_clicks.json', text, len(of_item), sources,
           'what a survival player places: every block item clicked seventeen ways on stone, by cell from the one at the clicked face. Where two runs '
           'differ, what most of five say')
    print(f'{len(classes)} classes of {len(of_item)} items, {len(text) // 1024} KB')


def set_block(text: str) -> list:
    """`name ["state"=value]` of a `/setblock` as [name, {state: value}]."""
    name, _, states = text.partition(' ')
    return [name, {key: json.loads(value) for key, value in re.findall(r'"([^"]+)"=("?[\w]+"?)', states)}]


def block_surroundings() -> None:
    sys.path.insert(0, str(HERE / 'technical' / 'scenarios'))
    import situations
    supports = {name: set_block(situations.FLOORS.get(name, name)) for name in dict.fromkeys([*situations.FLOORS, *situations.WET, *situations.SIDES])}
    parts, entries, sources = [lines('supports', supports)], 0, []
    for part, trials in (('scenes', situations.scenes()), ('facing', situations.facing()), ('holders', None), ('hangers', None), ('dark', None)):
        same, more = settled(part, f'{part}_again')
        sources += more
        # The scripted client's clicks on scaffolding do nothing, not even with scaffolding, which players build with: no answer.
        same = {name: found for name, found in same.items() if not re.search(r'(clicked )?on (the \w+ of )?scaffolding\b', name)}
        entries += len(same)
        if trials is None:
            # By item and answer: the supports that gave it. `on NAME`, `in water on NAME`, `under NAME`, `beside NAME`, `on NAME, light N`.
            table: dict[str, dict] = {}
            for name, found in same.items():
                item, where = re.match(r'(\S+) (.*)', name).groups()
                table.setdefault(item, {}).setdefault(json.dumps(found, sort_keys=True), []).append(where)
            same = {item: [{'gives': json.loads(answer), 'where': where} for answer, where in answers.items()] for item, answers in table.items()}
        else:
            by_name = {trial['name']: trial for trial in trials}
            if part == 'facing':
                # By item, pitch and the way it faces: the cells.
                faces: dict[str, dict] = {}
                for name, found in same.items():
                    item, cell, pitch = re.fullmatch(r'(\S+) at (.*), pitch (.*)', name).groups()
                    way = re.search(r'facing_direction=(\w+)', found.get(cell, ''))
                    faces.setdefault(f'{item}, pitch {pitch}', {}).setdefault(way[1] if way else 'refused', []).append(cell)
                same = faces
            else:
                keep = ('item', 'on', 'face', 'yaw', 'pitch', 'point', 'sneak')
                same = {name: {**{key: by_name[name][key] for key in keep if by_name[name].get(key)}, 'set': [[*at, *set_block(block)] for *at, block in by_name[name]['set']],
                               'gives': found} for name, found in same.items()}
        parts.append(lines(part, same))
    text = '{\n' + ',\n'.join(parts) + '\n}\n'
    commit('block_surroundings', 'block_surroundings.json', text, entries, sources,
           'what a survival player places on, under, in and beside other blocks (scenes, holders, hangers, dark, facing). Cells are offsets from the player, who '
           'stands at 0 0 0 on stone and looks along +z. Clicks on scaffolding are left out: the scripted client gets no answer to them')
    print(f'{entries} entries, {len(text) // 1024} KB')


def holders() -> None:
    """Puts right what `block_updates/surfaces.json` has from one slipped stretch of its sweep: blocks that hold what is clicked
    onto them in both runs of `odd`, and derives `support_holders.json` from it again."""
    sources = runs('odd')
    one, two = map(all_rows, sources)
    path = summarize.MEASURED / 'block_updates' / 'surfaces.json'
    table = json.loads(path.read_text(encoding='utf-8'))
    side = {'torch': ('torch', 'east'), 'dead_brain_coral_fan': ('dead_brain_coral_wall_fan', 'east'), 'spore_blossom': ('spore_blossom', 'up')}
    mended = []
    for name, found in one.items():
        item, holder = re.match(r'(\S+) (?:beside|under) (\S+)', name).groups()
        block, where = side[item]
        if two[name] != found or not str(found.get('0 1 3', '')).startswith(block):
            continue
        for row in table['rows']:
            if row[0] == f'minecraft:{block}' and row[2] == where:
                for case in row[3]:
                    if case[0] == f'minecraft:{holder}' and not case[2]:
                        case[2] = True
                        mended.append(name)
    note = '; slips of the sweep put right by clicks (`technical.py run situations`, SITUATIONS=odd): '
    table['method'] = table['method'].split(note)[0] + note + ', '.join(sorted(set(mended) | set(filter(None, table['method'].partition(note)[2].split(', ')))))
    files = [summarize.write_rows('block_updates/surfaces.json', {key: table[key] for key in ('family', 'method', 'row')}, table['rows']),
             summarize.write('block_updates/support_holders.json', summarize.support_holders(table['rows']))]
    manifest = summarize.MEASURED / 'manifest.json'
    listed = json.loads(manifest.read_text(encoding='utf-8'))
    for family in listed['families'].values():
        family['files'] = [next(({**old, **new} for new in files if new['path'] == old['path']), old) for old in family.get('files', [])]
    manifest.write_text(json.dumps(listed, indent=1, sort_keys=True) + '\n', encoding='utf-8', newline='\n')
    print(f'{len(mended)} put right: {mended}')


def drops_many() -> None:
    """The counted drops of both runs together, in the words of `block_drops/`: `item@data x count`, `;` between stacks."""
    sys.path.insert(0, str(HERE / 'technical' / 'scenarios'))
    import drops_many as plan
    os.environ.setdefault('SAMPLES', '10000')
    cases = {case['name']: case for case in plan.extras()['shared']['cases']}
    sources = runs('drops_many')
    one, two = map(all_rows, sources)
    names = {}
    for state in native.block_states():
        text = {key.removeprefix('minecraft:'): key for key in state['states']}
        names.setdefault(state['name'].removeprefix('minecraft:'), text)
    typed = {state['name'].removeprefix('minecraft:'): state['states'] for state in native.block_states()}
    cells = []
    for name, case in cases.items():
        if ours_alone(one[name]['block']) != ours_alone(two[name]['block']):
            raise SystemExit(f'{name}: another block in the second run')
        text = ours_alone(one[name]['block'])
        block, states = re.fullmatch(r'(\w+)(?:\[(.*)\])?', text).groups()
        if block != case['block'].split(' ')[0]:
            raise SystemExit(f'{name}: {text} stood there')
        values = {}
        for part in filter(None, (states or '').split(',')):
            key, value = part.replace('=any', '=0').split('=')
            values[names[block][key]] = value if isinstance(typed[block][names[block][key]], str) else {'true': 1, 'false': 0}.get(value) if value in ('true', 'false') else int(value)
        counts = Counter()
        for run in (one, two):
            for outcome, times in run[name]['counts'].items():
                counts[';'.join(f'minecraft:{item}@0x{amount}' for item, amount in (stack.split('@') for stack in outcome.split('+') if stack))] += times
        tool = case.get('tool') or 'hand'
        if case.get('fortune'):
            tool += f"+fortune{case['fortune']}"
        cells.append({'block': f'minecraft:{block}', 'states': values, 'tool': tool, 'outcomes': dict(sorted(counts.items()))})
    text = '{\n "cells": [\n  ' + ',\n  '.join(json.dumps(cell, separators=(', ', ': ')) for cell in cells) + '\n ]\n}\n'
    commit('block_drops_many', 'block_drops_many.json', text, len(cells), sources,
           '/loot insert ... mine of a block with a tool, 10,000 times a run, both runs together: how often each outcome came')
    print(f'{len(cells)} cells, {len(text) // 1024} KB')


def breaks() -> None:
    """Break ticks and wear: what both runs say, a tick apart at most (the first is kept), and which breaks no run finished."""
    def rows_of(path: Path) -> dict:
        """`errors` are blocks /setblock did not know in the first runs: `does not stand` says so."""
        return {what: value for case in json.loads(path.read_text(encoding='utf-8')).values() for _, what, value in case['rows']}

    sources = runs('breaking')
    one, two = map(rows_of, sources)
    # Played three times more once the script could set and follow them: of these the two that are closest.
    again = runs('breaking_again', 3)
    found = [rows_of(path) for path in again]
    for key in found[0]:
        said = [run[key] for run in found]
        ticks = sorted((value for value in said if not isinstance(value, str)), key=lambda value: value[0])
        if len(ticks) == 3:
            ticks = ticks[:2] if ticks[1][0] - ticks[0][0] <= ticks[2][0] - ticks[1][0] else ticks[1:]
        one[key], two[key] = ticks[:2] if len(ticks) >= 2 else said[:2]
    sources += again
    if one.keys() != two.keys():
        raise SystemExit(f'the runs hold different breaks: {sorted(one.keys() ^ two.keys())[:5]}')
    table: dict[str, dict] = {}
    stands, other, open_ = set(), {}, {}
    for key, first in one.items():
        second = two[key]
        block, held, *haste = key.split(' ')
        level = int(haste[0].removeprefix('haste')) if haste else 0
        if isinstance(first, str) or isinstance(second, str):
            if str(first).startswith('stands') and str(second).startswith('stands'):
                stands.add(block)
            elif first == second:
                other[f'{block} {held}'] = first
            else:
                open_[key] = [first, second]
        elif first[0] is None or second[0] is None or abs(first[0] - second[0]) > 2 or first[1:] != second[1:]:
            open_[key] = [first, second]
        else:
            table.setdefault(block, {})[held] = [first[0], first[1], level] if level else first[:2]
            if len(first) > 2:
                other[f'{block} {held}'] = f'broken as {first[2]}'
    if both_ := stands & table.keys():
        print('stands with one tool and breaks with another:', sorted(both_))
    text = '{\n' + ',\n'.join([lines('breaks', table), ' "stands": ' + json.dumps(sorted(stands)), lines('other', other)]) + '\n}\n'
    commit('block_breaks', 'block_breaks.json', text, sum(map(len, table.values())), sources,
           'how long a survival player takes to break every block by hand and with the diamond tool of its kind (soft ones also with shears and a sword): '
           '[ticks from the hit to the break, wear, Haste level if any]; stands: not broken in the time its hardness gives; other: what did not stand or went another way')
    print(f'{sum(map(len, table.values()))} breaks of {len(table)} blocks, {len(stands)} stand, {len(other)} other, {len(open_)} open: {json.dumps(open_)[:1500]}, {len(text) // 1024} KB')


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


def creative() -> None:
    """The creative inventory BDS sends at login, out of the captures of the last two `picks` runs, and what ours has otherwise."""
    sources = runs('picks')
    found = []
    for path in sources:
        out = subprocess.run([str(DUMP), str(path.with_suffix('') / 'BDSSweep' / 'packets.jsonl'), '--name', 'CreativeContent', '--to', '60000'],
                             capture_output=True, encoding='utf-8', check=True).stdout
        found.append(out[out.index('CreativeContentPacket {'):])
    if found[0] != found[1]:
        raise SystemExit('the two logins differ')
    names = {row['network_id']: row['identifier'] for row in json.loads((REPO / 'crates/unastar-data/src/items.json').read_text(encoding='utf-8'))}
    stack = r'\w+ \{ id: (-?\d+), stacksize: (\d+), auxvalue: (\d+), block_runtime_id: (-?\d+), user_data_buffer: b"((?:[^"\\]|\\.)*)" \}'
    head, entries = found[0].split('], entries: [')
    # The network hash names the state of the block, as an unsigned number.
    states = {}
    block = None
    for line in (REPO / 'crates/unastar-data/output/blocks.kdl').read_text(encoding='utf-8').splitlines():
        if named := re.match(r'block "?(\S+?)"? ', line):
            block = named[1]
        elif state := re.match(r'\s+state \d+ network_hash=(\d+) properties_json="((?:[^"\\]|\\.)*)"', line):
            values = json.loads(json.loads(f'"{state[2]}"'))
            states[int(state[1])] = [block, {key: bool(value['byte']) if 'byte' in value else next(iter(value.values())) for key, value in values.items()}]

    def item(match: tuple) -> dict:
        number, size, aux, hashed, data = match
        text = ast.literal_eval(f'b"{data}"').hex()
        placed = states[int(hashed) % 2**32] if hashed != '0' else None
        if size not in '01':
            raise SystemExit(f'a stack of {size}: {match}')
        return {'item': names[int(number)] if number != '0' else None, **({'aux': int(aux)} if aux != '0' else {}), **({'block': placed} if placed else {}),
                **({'user_data': text} if text.strip('0') else {})}

    def icon(rest: tuple) -> dict:
        shown = item(rest)
        return {'icon': shown['item'], **({'icon_data': shown['user_data']} if 'user_data' in shown else {})}

    groups = [{'category': category, 'name': name, **icon(rest)} for category, name, *rest in re.findall(r'creative_category: (\w+), name: "([^"]*)", group_icon_item: ' + stack, head)]
    items = [{'group': int(group), **item(rest)} for *rest, group in re.findall(r'item_instance: ' + stack + r', group_index: (\d+)', entries)]
    if (len(groups), len(items)) != (head.count('creative_category'), entries.count('item_instance')):
        raise SystemExit('not every group and item was read')
    body = lambda rows: ',\n  '.join(json.dumps(row, separators=(', ', ': ')) for row in rows)
    text = f'{{\n "groups": [\n  {body(groups)}\n ],\n "items": [\n  {body(items)}\n ]\n}}\n'
    commit('creative_inventory', 'creative_inventory.json', text, len(items), sources,
           'the CreativeContent packet BDS sends a joining player: its groups and its items in order, with the data value, the block state and the user data (hex) where there are any; `icon_data` is the user data of an icon')
    ours = Counter(re.findall(r'^\s+item (\S+)', (REPO / 'crates/unastar-data/output/creative.kdl').read_text(encoding='utf-8'), re.M))
    theirs = Counter(row['item'] for row in items)
    print(f'{len(items)} items in {len(groups)} groups, {len(text) // 1024} KB; ours lacks {sum((theirs - ours).values())} and has {sum((ours - theirs).values())} more')


def picked_names(path: Path) -> dict[int, set[str]]:
    """The `GuiDataPickItem` name of every item a client picked, by the item's network id."""
    def number(data: bytes, at: int) -> tuple[int, int]:
        value = shift = 0
        while True:
            value |= (data[at] & 127) << shift
            at, shift = at + 1, shift + 7
            if data[at - 1] < 128:
                return value, at

    def stacks(data: bytes, at: int) -> list[int]:
        count, at = number(data, at)
        found = []
        for _ in range(count):
            found.append(int.from_bytes(data[at:at + 2], 'little', signed=True))
            _, at = number(data, at + 4)
            at += 1
            if data[at - 1]:
                _, at = number(data, at)
            _, at = number(data, at)
            size, at = number(data, at)
            at += size
        return found

    names: dict[int, set[str]] = {}
    name, inventory = None, []
    with path.open(encoding='utf-8') as packets:
        for line in packets:
            kind = re.search(r'"name":"(GuiDataPickItem|InventoryContent|PlayerHotbar)Packet"', line[-120:])
            if not kind or '"s2c"' not in line[:20]:
                continue
            data = bytes.fromhex(re.search(r'"hex":"([0-9a-f]*)"', line)[1])
            _, at = number(data, 0)
            # The name comes first, then the inventory, then the slot.
            if kind[1] == 'GuiDataPickItem':
                size, at = number(data, at)
                name, inventory = data[at:at + size].decode(), []
            elif name and kind[1] == 'InventoryContent':
                window, at = number(data, at)
                inventory = stacks(data, at) if window == 0 else inventory
            elif name:
                slot, at = number(data, at)
                names.setdefault(inventory[slot], set()).add(name)
                name = None
    return names


def pick_names() -> None:
    sources = runs('picks')
    items = {row['network_id']: row['identifier'] for row in json.loads((REPO / 'crates/unastar-data/src/items.json').read_text(encoding='utf-8'))}
    names: dict[str, set[str]] = {}
    for source in sources:
        for path in sorted(source.with_suffix('').glob('*/packets.jsonl')):
            for item, found in picked_names(path).items():
                names.setdefault(items[item], set()).update(found)
    if several := {item: found for item, found in names.items() if len(found) != 1}:
        raise SystemExit(f'more than one name: {several}')
    table = {item: found.pop() for item, found in names.items()}
    commit('pick_names', 'pick_names.json', '{\n' + lines('names', table) + '\n}\n', len(table), sources,
           'the GuiDataPickItem a creative player gets for a pick of the block_picks session, by the item that is in its hand after it: every item had one name')
    print(f'{len(table)} items')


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
    for part in (0, 1, 2, 3, 4, 5):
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
                    found.append({'west to east': [info['X0'] - x, info['X1'] - x], 'down to up': [info['Y0'] + 60, info['Y1'] + 60], 'north to south': [info['Z0'] - z, info['Z1'] - z], 'claimed beds at': beds})
                table.setdefault(name, []).append(sorted(found, key=lambda one: one['west to east']))
    text = '{\n' + lines('last bed', table) + '\n}\n'
    commit('technical_village_bounds', 'technical/village_bounds.json', text, len(table), sources,
           'a village of one or two beds, and 1,000 ticks later one more bed with a villager of its own so many blocks east of the first: the villages BDS saved, their bounds and claimed beds as blocks from the head of the first bed; '
           'one list a session')
    print(text)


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


def agree(name: str, first: tuple[float, float], second: tuple[float, float]) -> None:
    """Says so when two runs' rates (events, chances) are more than four deviations apart; the chances are counted at random too."""
    (a, m), (b, n) = first, second
    if not m or not n or not a + b:
        return
    p = (a + b) / (m + n)
    if abs(a / m - b / n) > 4 * max(1e-9, (p * (1 / m + 1 / n)) ** 0.5):
        print(f'the runs disagree: {name}: {a:g} of {m:.0f} and {b:g} of {n:.0f}')


def growth() -> None:
    """B5: what each plant's random ticks made of it, at noon and at midnight."""
    sources, table = [], {}
    for label in ('noon', 'midnight'):
        pair = runs(f'garden_{label}')
        sources += pair
        first, second = ({plant: case['rows'][-1][2] for plant, case in json.loads(path.read_text(encoding='utf-8')).items()} for path in pair)
        for plant in first:
            ticks: list[dict[str, float]] = []
            for run in (first, second):
                dark, watched = run[plant]['control']
                ticks.append({state: ticked * dark / watched for state, ticked in run[plant]['stood'].items()})
            said = table.setdefault(plant, {}).setdefault(label, {})
            moved = [run[plant]['moved'] for run in (first, second)]
            for before in {**ticks[0], **ticks[1]}:
                into = Counter()
                for run in moved:
                    into.update({what.split(' > ')[1]: n for what, n in run.items() if what.startswith(f'{before} > ')})
                one, two = (sum(n for what, n in run.items() if what.startswith(f'{before} > ')) for run in moved)
                chances = [run.get(before, 0) for run in ticks]
                if min(chances) > 100:
                    agree(f'{plant}, {label}, {before}', (one, chances[0]), (two, chances[1]))
                if sum(chances) >= 1:
                    said[before] = [round(sum(chances)), dict(into.most_common())]
            if tall := Counter(moved[0]) + Counter(moved[1]):
                heights = {int(what.split()[1]): n for what, n in tall.items() if what.startswith('height ')}
                if heights:
                    said['heights'] = {str(high): heights[high] for high in sorted(heights)}
    text = '{\n' + ',\n'.join(f' {json.dumps(plant)}: {{\n' + ',\n'.join(
        f'  {json.dumps(label)}: {{\n' + ',\n'.join(f'   {json.dumps(state)}: {json.dumps(row, separators=(",", ":"))}' for state, row in said.items()) + '\n  }'
        for label, said in times.items()) + '\n }' for plant, times in table.items()) + '\n}\n'
    commit('plant_growth', 'plants/growth.json', text, sum(len(said) for times in table.values() for said in times.values()), sources,
           'per plant and time of day: by its state (climbers: the head, then the cell it grows into) the random ticks it had, told by lit redstone ore under the same chunk, and what it was '
           'after those that changed it; a change by two stages is two ticks in one; `heights`: how tall the trees were. A plot that grew up is planted again at once. Cacti and canes of age 0 also count those that cannot grow: with a flower or a block on them, or full')
    print(len(table), 'plants,', len(text) // 1024, 'KB')


def bone_meal() -> None:
    """B5: what a click with bone meal does to each plant."""
    sources = runs('bonemeal')
    first, second = ({what: value for case in json.loads(path.read_text(encoding='utf-8')).values() for _, what, value in case['rows']} for path in sources)
    table = {}
    for plant, a in first.items():
        b = second[plant]
        for key in ('used', 'changed'):
            agree(f'{plant}, {key}', (a[key], a['tries']), (b[key], b['tries']))
        around: dict[str, list[int]] = {}
        for run in (a, b):
            for block, (times, blocks) in run['around'].items():
                kept = around.setdefault(block, [0, 0])
                kept[0] += times
                kept[1] += blocks
        table[plant] = {**{key: a[key] + b[key] for key in ('tries', 'used', 'changed')}, 'plant': dict((Counter(a['plant']) + Counter(b['plant'])).most_common()),
                        'around': dict(sorted(around.items(), key=lambda row: -row[1][1])),
                        'cells': {n: k for n, k in sorted((Counter(a['cells']) + Counter(b['cells'])).items(), key=lambda row: int(row[0]))}}
    text = '{\n' + ',\n'.join(f' {json.dumps(plant)}: {json.dumps(row, separators=(",", ":"))}' for plant, row in table.items()) + '\n}\n'
    commit('bone_meal', 'plants/bone_meal.json', text, len(table), sources,
           'survival players click a fresh plant with one bone meal: `tries`, how often the meal was `used` and anything `changed`, what the `plant` became, what came `around` it '
           '(block, or offset and block: [tries it came in, blocks]) and how many `cells` changed. Plants that otherwise always grow also miss about one try in fifty, with the meal kept: taken for clicks that did not arrive')
    print(len(table), 'plants,', len(text) // 1024, 'KB')


def poplars() -> None:
    """B5: the trees of 96 poplar saplings."""
    sources = runs('grown_trees')
    trees = []
    for path in sources:
        for case in json.loads(path.read_text(encoding='utf-8')).values():
            for _, name, value in case['rows']:
                if not name.startswith('poplar_sapling'):
                    continue
                cells = {kind: [tuple(map(int, at.split())) for at in places] for kind, places in value['blocks'].items()}
                (leaves,) = (kind for kind in cells if kind.endswith('_leaves'))
                logs = sorted(at for kind, places in cells.items() if kind.startswith('poplar_log') for at in places)
                trunk = max(y for x, y, z in logs if x == z == 0) + 1
                layers = Counter(y for _, y, _ in cells[leaves])
                trees.append({'leaves': leaves, 'trunk': trunk, 'branches': [list(at) for at in logs if at[0] or at[2]],
                              'layers': {str(y): layers[y] for y in sorted(layers)}, 'reach': max(max(abs(x), abs(z)) for x, _, z in cells[leaves]),
                              'shelves': [[*at, kind.split('[')[1][:-1]] for kind, places in cells.items() if kind.startswith('shelf_mushroom') for at in places]})
    text = '[\n' + ',\n'.join(f' {json.dumps(tree, separators=(",", ":"))}' for tree in trees) + '\n]\n'
    commit('poplars', 'plants/poplars.json', text, len(trees), sources,
           'poplars bone-mealed from a ready sapling on open grass: the leaves, the height of the trunk, logs off it, leaves by height over the sapling, how far they reach, shelf mushrooms')
    print(len(trees), 'trees,', len(text) // 1024, 'KB')


def borders() -> None:
    """B14: who and what a row of border blocks lets through, at its height and far from it, and what is pushed against it."""
    sources, parts, entries = [], [], 0
    power = 18  # `PUSH` of border_pushed.js, whose trials take 44 ticks
    for group in ('border_walls', 'border_rights', 'border_pushed'):
        pair = runs(group)
        sources += pair
        table: dict[str, Counter] = {}
        for path in pair:
            for scenario, case in json.loads(path.read_text(encoding='utf-8')).items():
                paths: dict[str, list] = {}
                for tick, what, value in case['rows']:
                    if isinstance(value, list) and len(value) == 3 and what not in ('is', 'ask'):
                        paths.setdefault(what, []).append([tick, value[0]])
                for trial, way in paths.items():
                    name = f'{scenario}: ' + (trial if scenario == 'things' or 'alone' in trial else re.sub(r' \d+$', '', trial))
                    if group == 'border_pushed':
                        said = [[tick % 44 - power, round(x, 2)] for tick, x in way]
                        said = [step for n, step in enumerate(said) if not n or step[1] != said[n - 1][1]]
                    else:
                        said = [round(max(x for _, x in way), 1), round(way[-1][1], 1)]
                    table.setdefault(name, Counter())[json.dumps(said, separators=(',', ':'))] += 1
        body = ',\n'.join(f'  {json.dumps(name)}: [' + ','.join(f'[{times},{said}]' for said, times in ways.most_common()) + ']' for name, ways in table.items())
        parts.append(f' {json.dumps(group)}: {{\n{body}\n }}')
        entries += len(table)
    text = '{\n' + ',\n'.join(parts) + '\n}\n'
    commit('borders', 'borders.json', text, entries, sources,
           'corridors along x across a row at x 6 to 7, its height 0, everything from x 3.5: [times, [furthest x, last x]] of its middle; border_pushed: from beside the row, '
           '[times, [[ticks after the power or the click that opens the box, x], ...]]. Education features are off (StartGame)')
    print(entries, 'rows,', len(text) // 1024, 'KB')


def settling() -> None:
    """What the liquids of new terrain do in the first 200 ticks of each chunk."""
    sources = runs('settling')
    worlds = [{what: value for case in json.loads(path.read_text(encoding='utf-8')).values() for _, what, value in case['rows'] if isinstance(value, dict)} for path in sources]
    first, second = worlds
    chunks, quiet, stay = [], [], []
    for name in first.keys() & second.keys():
        place, chunk = name.split(' | ')
        x, z = map(int, chunk.split())
        pair = (first[name], second[name])
        stay += [at for at in pair[0]['stay'] if at in pair[1]['stay']]
        if not pair[0]['changes'] and not pair[1]['changes']:
            quiet.append([x, z])
            continue
        # A cell is told by what it was at first and what it is in the end; the ticks are the first world's, from the chunk's first change.
        ends = [{}, {}]
        for end, world in zip(ends, pair):
            for tick, at, before, after in world['changes']:
                was = end.get(at)
                end[at] = [was[0] if was else tick - world['changes'][0][0], was[1] if was else before, after]
        same = [[*map(int, at.split()), *row] for at, row in ends[0].items() if at in ends[1] and ends[1][at][1:] == row[1:]]
        around = [world.get(f'{place} | {x + a} {z + b}') for world in worlds for a in (-1, 0, 1) for b in (-1, 0, 1)]
        waited = [world[name]['changes'][0][0] + world[name]['since'] - max(world[f'{place} | {x + a} {z + b}']['since'] for a in (-1, 0, 1) for b in (-1, 0, 1))
                  for world in worlds] if all(around) and all(world['changes'] for world in pair) else None
        chunks.append({'chunk': [x, z], 'starts': waited, 'cells': sorted(same, key=lambda row: row[3]), 'other': [len(end) - len(same) for end in ends]})
    chunks.sort(key=lambda one: one['chunk'])
    text = ('{\n "chunks": [\n' + ',\n'.join(f'  {json.dumps(one, separators=(",", ":"))}' for one in chunks) + '\n ],\n'
            f' "quiet": {json.dumps(sorted(quiet), separators=(",", ":"))},\n "open": {json.dumps(sorted(stay))}\n}}\n')
    commit('liquids_settling', 'liquids_settling.json', text, len(chunks), sources,
           'seed 12345, eight places nobody has seen, heights -60 to 50, each chunk for 200 ticks from the first it is there. `chunks`: those that changed; `starts`: ticks from the last neighbour '
           'to the first change in either world, where all eight were watched; `cells`: [x, y, z, tick from the first change, before, after] (name and liquid_depth, - for anything else) '
           'where both worlds agree, `other` how many more changed in each. `quiet`: chunks where nothing did. `open`: sources with air beside or under them that stayed')
    print(len(chunks), 'chunks,', len(quiet), 'quiet,', sum(len(one['cells']) for one in chunks), 'cells,', sum(sum(one['other']) for one in chunks), 'others,', len(text) // 1024, 'KB')


def note_blocks() -> None:
    """What a note block plays on each block and under each head, as the client is told."""
    # On redstone a note block has power from the start: those are struck by hand, `HAND=redstone_block,redstone_torch`, label `note_blocks_hand`.
    sources = [*runs('note_blocks'), *runs('note_blocks_hand')]
    event = re.compile(r'BlockEventPacket \{ block_position: BlockPos \{ x: (-?\d+), y: (-?\d+), z: (-?\d+) \}, event_type: (-?\d+), event_value: (-?\d+)')
    sound = re.compile(r'sound_event: "note", position: Vec3 \{ x: (\S+), y: (\S+), z: (\S+) \}, data: (-?\d+)')
    worlds = []
    for path in sources:
        run = json.loads(path.read_text(encoding='utf-8'))
        strikes = {f'powered {what}': value for _, what, value in run['powered']['rows'] if what.startswith('strike')}
        (lost,) = (value for _, what, value in run['powered']['rows'] if what == 'lost')
        struck = [(what.rsplit(' ', 1)[0], value) for _, what, value in run['struck']['rows'] if isinstance(value, list)]
        under: dict[str, set] = {}
        tops: dict[str, dict[str, set]] = {}
        for player in ('BDSSweep', 'Placer1'):
            dump = subprocess.run([str(DUMP), str(path.with_suffix('') / player / 'packets.jsonl'), '--dir', 's2c', '--name', 'BlockEvent,LevelSoundEvent,Text'],
                                  capture_output=True, text=True, encoding='utf-8', check=True).stdout
            here, hand = {}, None
            for line in dump.splitlines():
                if mark := re.search(r'bds-sweep:mark (.*?) ;', line):
                    if mark[1] in strikes:
                        here = strikes[mark[1]]
                    elif mark[1].startswith('struck '):
                        what, name, top = re.fullmatch(r'struck (hit again|hit|tune|power) (\S+) (\S+)', mark[1]).groups()
                        hand = (what, name, top)
                elif found := event.search(line) or sound.search(line):
                    *at, last = found.groups() if found.re is sound else (*found.groups()[:3], [int(n) for n in found.groups()[3:]])
                    place = ' '.join(str(int(float(v))) for v in at)
                    said = ('event', *last) if isinstance(last, list) else ('sound', int(last))
                    if player == 'BDSSweep' and place in here:
                        under.setdefault(here[place], set()).add(said)
                    elif player == 'Placer1' and hand and place not in here:
                        tops.setdefault(f'{hand[1]} {hand[2]}', {}).setdefault(hand[0], set()).add(said)
        for _, (name, top, *_) in struck:
            tops.setdefault(f'{name} {top}', {})
        worlds.append(({name: sorted(said) for name, said in under.items()}, {name: {what: sorted(said) for what, said in by.items()} for name, by in tops.items()}, lost))
    (first, hands, lost), (second, again, _) = worlds[:2]
    for world, (_, more, _) in zip((first, second), worlds[2:]):
        world.update({name.removesuffix(' -'): by['hit'] for name, by in more.items() if by})
    if differing := [name for name in first.keys() | second.keys() if first.get(name) != second.get(name)]:
        raise SystemExit(f'the worlds disagree: {differing}')
    if differing := [name for name in hands if hands[name] != again.get(name)]:
        raise SystemExit(f'the hand strikes disagree: {[(name, hands[name], again.get(name)) for name in differing]}')
    table: dict[int, list[str]] = {}
    for name, said in first.items():
        (kind, note), (_, data) = [one[1:] for one in said if one[0] == 'event'][0], next(one for one in said if one[0] == 'sound')
        if len(said) != 2 or note or data != kind << 8:
            raise SystemExit(f'{name} plays {said}')
        table.setdefault(kind, []).append(name)
    heads = {}
    for name, by in hands.items():
        base, top = name.split(' ')
        if top == '-':
            continue
        said = {what: sorted({one[1] if one[0] == 'event' else one[1] >> 8 for one in row}) for what, row in by.items()}
        kinds = {kind for row in said.values() for kind in row}
        data = {one[1] & 255 for row in by.values() for one in row if one[0] == 'sound'}
        heads.setdefault(top, {})[base] = [kinds.pop(), sorted(data)] if kinds else None
    for top, by in heads.items():
        if len({json.dumps(value) for value in by.values()}) != 1:
            raise SystemExit(f'{top} hangs on the block below: {by}')
    text = ('{\n "under": {\n' + ',\n'.join(f'  "{kind}": {json.dumps([f"minecraft:{name}" for name in sorted(table[kind])])}' for kind in sorted(table)) + '\n },\n "above": {\n'
            + ',\n'.join(f'  {json.dumps("minecraft:" + top)}: {json.dumps(next(iter(by.values())) and {"instrument": next(iter(by.values()))[0], "sound": next(iter(by.values()))[1][0]})}'
                          for top, by in heads.items()) + '\n },\n'
            f' "not_measured": {json.dumps(sorted({f"minecraft:{name}" for name, _ in lost if name not in first}))}\n}}\n')
    commit('note_blocks', 'note_blocks.json', text, len(first) + len(heads), sources,
           'a note block on every block of the palette, struck by a block of redstone: `under`: the blocks by the instrument, which is the type of the BlockEvent and the data of the level sound '
           '`note` over 256; its value and the low byte are the note. `above`: what stands on the note block (over dirt, gold and copper alike), struck by hand, tuned and powered: null is silent, '
           '`sound` the low byte of the sound, whatever the note. No particle is sent')
    print(len(first), 'blocks,', {kind: len(names) for kind, names in sorted(table.items())}, heads, 'lost', sorted({name for name, _ in lost if name not in first}))


if __name__ == '__main__':
    {'stack-sizes': stack_sizes, 'creative': creative, 'clicks': clicks, 'block-surroundings': block_surroundings, 'picks': picks, 'breaks': breaks, 'drops-many': drops_many, 'holders': holders, 'living': living, 'meeting': meeting, 'surroundings': surroundings, 'mobs': mobs, 'pushed': pushed, 'handled': handled, 'swimmers': swimmers, 'natural': natural, 'structures': structures, 'village-records': village_records, 'village-children': village_children, 'pick-names': pick_names, 'growth': growth, 'bone-meal': bone_meal, 'poplars': poplars, 'borders': borders, 'settling': settling, 'note-blocks': note_blocks}[sys.argv[1]]()
