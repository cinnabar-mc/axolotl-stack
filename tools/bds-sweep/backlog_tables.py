"""Compact tables out of the runs that answer docs/research/verification-backlog.md, with what our own data says.

    python tools/bds-sweep/backlog_tables.py stack-sizes | clicks | block-surroundings | picks | pick-names | breaks | drops-many | holders | creative | living | strolls | looks | pairs | surroundings | mobs | pushed | breath | smother | climbs | handled | meeting | swimmers | swim-acts | wilds | natural | structures | village-records | village-children

Each command takes the last two runs of its group (`technical.py run GROUP --repeat 2`), stops when they differ
where nothing is random, writes a file under `crates/unastar-data/data/measured/` with its manifest entry and prints
the rows that differ from ours.
"""

from __future__ import annotations

import ast
import functools
import hashlib
import json
import math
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


def spread(values: list[float]) -> list[float]:
    """Mean, standard deviation and count."""
    count = len(values)
    mean = sum(values) / count if count else 0.0
    return [round(mean, 3), round((sum((v - mean) ** 2 for v in values) / max(count - 1, 1)) ** 0.5, 3), count]


def strolls() -> None:
    """M6: how often, how far and how fast each mob strolls when it is alone, and how it jumps."""
    sources = runs('strolls')
    pens: dict[str, list] = {}
    jumps: dict[str, list] = {}
    for path in sources:
        for name, case in json.loads(path.read_text(encoding='utf-8')).items():
            if case.get('errors'):
                raise SystemExit(f'{path.name}: {name}: {case["errors"][:2]}')
            rows = case['rows']
            if any(what == 'gone' for _, what, _ in rows):
                continue
            kind, pen = name.rsplit(' ', 1)
            if pen.startswith('hills'):
                jumps.setdefault(kind, []).extend(tuple(value) for _, what, value in rows if what == 'jump' and value[0] != 0.4)  # 0.4 is the lift of a blow
            else:
                pens.setdefault(kind, []).append([value for _, what, value in rows if what == 'walk'])
    table = {}
    for kind, all_pens in pens.items():
        # A step or two is a push of a wall or a turn of a wide body, not a walk.
        walks = [[walk for walk in pen if walk[1] > 4] for pen in all_pens]
        flat = [walk for pen in walks for walk in pen]
        steps = Counter(walk[4] for walk in flat)
        table[kind] = {
            'walks': spread([len(pen) for pen in walks]),
            'ticks walking': spread([sum(walk[1] for walk in pen) for pen in walks]),
            'ticks a walk': spread([walk[1] for walk in flat]),
            'blocks a walk': spread([walk[2] for walk in flat]),
            'speed': max(sorted(steps), key=steps.get) if steps else 0,
        }
        # The jump it makes most: rise in the first and second tick and in all.
        if jumps.get(kind):
            jump, times = Counter(jumps[kind]).most_common(1)[0]
            table[kind]['jump'] = [*jump, times, len(jumps[kind])]
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_strolls', 'mobs/strolls.json', text, len(table), sources,
           'eight of each mob a run, each alone for 1,200 ticks in a pen of 14 by 14 at night; mean, standard deviation and count: walks a pen (more than four ticks long, three ticks of rest end one), '
           'ticks walked a pen, ticks and straight blocks of a walk, the step most ticks of most walks have; `jump` from two more pens with stones a block high: rise in the first tick, in the second and in all of its commonest jump, how often, and all jumps')
    print(len(table), 'mobs of', sum(map(len, pens.values())), 'pens')


MOVED = re.compile(r'actor_runtime_id: (\d+) \}, new_position_x: (\S+), new_position_y: \S+, new_position_z: (\S+), rotation_x: \S+, rotation_y: (\S+), rotation_y_head: (\S+), is_on')
RING = [(-4, -4), (0, -4), (4, -4), (-4, 0), (4, 0), (-4, 4), (0, 4), (4, 4)]


def heads(run: Path, client: int, player: str, mobs: dict) -> dict:
    """Per phase and kind the diary of each mob's head around one player: `[ticks, ticks at the player, times it turned to it, looks aside]`.
    `mobs`: kind by (round, pen)."""
    done = subprocess.run([str(DUMP), str(run.with_suffix('') / player / 'packets.jsonl'), '--input-tick', '--name', 'MoveActorDelta,AddActor,RemoveActor,Text'], capture_output=True, check=True)
    middle = (8 + (client % 4) * 32 + 0.5, 8 + client // 4 * 32 + 0.5)
    where: dict[str, list] = {}
    unique: dict[str, str] = {}
    out: dict[str, dict[str, list]] = {'seen': {}, 'alone': {}}
    phase, round_ = None, 0
    diary: dict[str, list] = {}
    number = lambda text: None if text == 'None' else float(text[5:-1])  # noqa: E731

    def settle(own: str, tick: int) -> None:
        """What the head did since it was last told: nothing, but point where it points."""
        since, at = where[own][4], where[own][5]
        if own in diary:
            told = diary[own]
            told[0] += tick - since
            told[1] += (tick - since) * at
        where[own][4] = tick

    def point(own: str, tick: int, moved: bool) -> None:
        x, z, _, head, _, was, last = where[own][:7]
        there = math.degrees(math.atan2(-(middle[0] - x), middle[1] - z))
        off = abs((head - there + 540) % 360 - 180)
        # A byte is 1.4 degrees; the player stands in the middle of its cell.
        at = off < 5
        if own in diary:
            if at and not was:
                diary[own][2] += 1
            # A turn that begins after half a second of rest, on the spot, to somewhere else.
            if not at and not moved and tick - last > 10:
                diary[own][3] += 1
        where[own][5], where[own][6] = at, tick

    for line in done.stdout.decode('utf-8', 'replace').splitlines():
        tick = int(line.split(' ', 1)[0])
        if 'TextPacket' in line:
            mark = re.search(r'bds-sweep:mark looks (\d) (\w+) (\d+)', line)
            if not mark or int(mark[1]) != client:
                continue
            for own in where:
                settle(own, tick)
            if mark[2] == 'end':
                for own, told in diary.items():
                    out[phase].setdefault(where[own][8], []).append(told)
                round_ += phase == 'alone'
                diary, phase = {}, None
            else:
                phase = mark[2]
                diary = {own: [0, 0, 0, 0] for own in where if where[own][9] == int(mark[3])}
        elif 'AddActorPacket' in line:
            own = re.search(r'target_runtime_id: ActorRuntimeId \{ actor_runtime_id: (\d+)', line)[1]
            x, z = (float(n) for n in re.search(r'position: Vec3 \{ x: (\S+), y: \S+, z: (\S+) \}', line).groups())
            pen = next((n for n, (dx, dz) in enumerate(RING) if abs(x - middle[0] - dx) < 1.6 and abs(z - middle[1] - dz) < 1.6), None)
            if pen is None:
                continue
            kind = re.search(r'actor_type: "minecraft:([^"]+)"', line)[1]
            if mobs.get((round_, pen)) != kind:
                continue
            # A size or a child that was drawn again has gone by the mark.
            where[own] = [x, z, 0.0, float(re.search(r'y_head_rotation: (\S+),', line)[1]), tick, False, tick, 'rest', kind, round_, pen]
            unique[re.search(r'actor_unique_id: (-?\d+)', line)[1]] = own
        elif 'RemoveActorPacket' in line:
            own = unique.pop(re.search(r'actor_unique_id: (-?\d+)', line)[1], None)
            if own in where:
                if own in diary:
                    diary.pop(own)
                where.pop(own)
        elif (told := MOVED.search(line)) and told[1] in where:
            own = told[1]
            x, z, body, head = (number(told[n]) for n in (2, 3, 4, 5))
            settle(own, tick)
            one = where[own]
            moved = x is not None or z is not None or body is not None
            one[0], one[1] = one[0] if x is None else x, one[1] if z is None else z
            if body is not None:
                one[2] = body * 360 / 256
            if head is not None:
                one[3] = head * 360 / 256
            if head is not None or moved:
                point(own, tick, moved)
    return out


def looks() -> None:
    """M6: how much of its time each mob looks at a player four blocks off, how often it turns to it and how often elsewhere."""
    sources = runs('looks', 4)
    told: dict[str, dict[str, list]] = {'seen': {}, 'alone': {}}
    for path in sources:
        for name, case in json.loads(path.read_text(encoding='utf-8')).items():
            client = int(name.split(' ')[1])
            mobs = {(value[1], value[2]): value[0] for _, what, value in case['rows'] if what == 'mob'}
            player = 'BDSSweep' if client == 0 else f'Placer{client}'
            for phase, by_kind in heads(path, client, player, mobs).items():
                for kind, diaries in by_kind.items():
                    told[phase].setdefault(kind, []).extend(diaries)
    table: dict[str, dict] = {}
    for phase, by_kind in told.items():
        for kind, diaries in by_kind.items():
            whole = [one for one in diaries if one[0] > 400]
            table.setdefault(kind, {})[phase] = {
                'share at it': spread([one[1] / one[0] for one in whole]),
                'turns to it': spread([one[2] * 600 / one[0] for one in whole]),
                'looks aside': spread([one[3] * 600 / one[0] for one in whole]),
            }
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_looks', 'mobs/looks.json', text, len(table), sources,
           'four of each mob a run, four runs, in pens of three by three around a player, read from what its client is told of their heads: 600 ticks with the player in creative mode (`seen`), 600 with it a spectator (`alone`); mean, standard deviation and count of the share of '
           'the time the head points at the player (within 5 degrees), of the times it turned to it and of its turns elsewhere on the spot after ten ticks of rest, both in 600 ticks')
    print(len(table), 'mobs of', sum(map(len, told['seen'].values())), 'pens')


def pairs() -> None:
    """M6: which mob hits which, and who keeps away from whom."""
    sources = runs('pairs')
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in sources)
    table: dict[str, dict] = {}
    for name in first:
        kind, other = name.split(' and ')
        if any(run[name].get('errors') for run in (first, second)):
            raise SystemExit(f'{name}: {first[name].get("errors") or second[name].get("errors")}')
        told = [{what: value for _, what, value in run[name]['rows']} for run in (first, second)]
        said: dict[str, object] = {}
        for what in ('hits', 'hits back'):
            if all(what in one for one in told):
                a, b = (one[what] for one in told)
                said[what] = {'first': [a[0], b[0]], 'times': [a[1], b[1]], 'damage': sorted({*a[2], *b[2]}), 'cause': a[3]}
            elif any(what in one for one in told):
                said[what] = 'in one run'
        for what in ('near', 'far'):
            said[what] = [one.get(what) for one in told]
        table.setdefault(kind, {})[other] = said
    text = '{\n' + ',\n'.join(lines(kind, others) for kind, others in table.items()) + '\n}\n'
    commit('mob_pairs', 'mobs/pairs.json', text, sum(map(len, table.values())), sources,
           'two mobs six blocks apart in a pen of nine by nine at night for 300 ticks, one of every kind with one of each of 20: `hits` by the first on the second and `hits back`, with the first tick, how many and the damage in each run; '
           '`near` the least distance and `far` the mean one of ticks 100 to 300, a run each')
    fights = {kind: [other for other, said in others.items() if isinstance(said.get('hits'), dict)] for kind, others in table.items()}
    print(sum(map(len, fights.values())), 'pairs fight;', {kind: others for kind, others in fights.items() if others})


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
    """M7: every water mob alone and ten of a kind."""
    sources = runs('pool')
    table: dict[str, list] = {}
    for path in sources:
        for scene, case in json.loads(path.read_text(encoding='utf-8')).items():
            table.setdefault(re.sub(r' alone \d$', ' alone', scene), []).append(swum(case['rows']))
    text = '{\n' + lines('mobs', table) + '\n}\n'
    commit('mob_swims', 'mobs/swims.json', text, len(table), sources,
           'every water mob in a pool of 16 x 16, 8 deep, with a shore to the south; four of each alone and one school of each fish and of squids a run, for 1,200 ticks: '
           'step in blocks a tick (middle, 95th of 100, longest) of the ticks it moved, the share of ticks it did, its height over the floor (least, 5th, middle, 95th, most; the water ends at 8), '
           'its pitch, for ten of a kind how far the nearest other is, and what it went for')
    print(len(table), 'scenes')


def wilds() -> None:
    """M9: goats, rabbits, foxes, pandas, sniffers, armadillos and cats without a player."""
    day, night, seats = (runs(name) for name in ('wilds', 'wilds_night', 'cats'))
    load = lambda paths: [json.loads(path.read_text(encoding='utf-8')) for path in paths]  # noqa: E731
    both = load(day)

    def told(what: str, scene: str, source: list[dict] | None = None) -> list[list]:
        return [[tick, value] for run in source or both for name in run if re.fullmatch(scene, name)
                for tick, kind, value in run[name]['rows'] if kind == what]

    def each(scene: str, what: str, source: list[dict] | None = None) -> list[list]:
        return [[[tick, value] for tick, kind, value in run[name]['rows'] if kind == what]
                for run in source or both for name in run if re.fullmatch(scene, name)]

    jumps = sorted({tuple(value) for _, value in told('jump', r'goat jumps \d')})
    walls = sorted({name.split(' into ')[1] for name in both[0] if ' into ' in name})
    horns = {wall: [len(told('item', f'goat rams into {wall}')), sum(value[3] > 4.4 for _, value in told('ram', f'goat rams into {wall}'))] for wall in walls}
    carrots: dict[str, list] = {}
    for run in both:
        for name, case in run.items():
            if match := re.fullmatch(r'rabbit and carrots (\d) \d', name):
                bites = [[tick, what, int(re.search(r'growth=(\d)', value)[1])] for tick, what, value in case['rows'] if tick > 3 and 'growth=' in str(value)]
                carrots.setdefault(match[1], []).append(bites)
    armadillos: dict[str, list] = {}
    for run in both:
        for name, case in run.items():
            if match := re.fullmatch(r'armadillo and (.*) \d', name):
                states = [[tick, value] for tick, what, value in case['rows'] if what == 'state' and tick > 3 and 'peeking' not in value]
                # One that peeked shuts again: only its first time counts.
                first: dict[str, int] = {}
                for tick, value in states:
                    first.setdefault(value, tick)
                armadillos.setdefault(match[1], []).append(first)
    for name, seen in armadillos.items():
        if any(one != seen[0] for one in seen):
            raise SystemExit(f'{name}: {seen}')
    rolls = Counter()
    for ups in each(r'panda cub, .*', 'cub'):
        hops = [tick for tick, (_, up) in ups if up == 0.27]
        start = None
        for tick in hops:
            if start is None or tick - start > 40:
                start = tick
                rolls[()] += 1
            rolls[tick - start] += 1
    hop = lambda scene: Counter(tuple(value[1:4]) for _, value in told('hop', scene))  # noqa: E731
    table = {
        'jumps': [list(jump) for jump in jumps],
        'horns': horns,
        'rams past a pig': Counter(value[0] for _, value in told('hurt', r'goat rams past a pig \d') if value[2] == 'ramAttack'),
        'hops': {name: [[*way, count] for way, count in hop(scene).most_common()] for name, scene in (('alone', r'rabbit alone \d'), ('from a wolf', r'rabbit and wolf \d'))},
        'carrots': carrots,
        'armadillos': {name: seen[0] for name, seen in armadillos.items()},
        'fox asleep': {roof: [[tick for tick, asleep in run if asleep] for run in each(f'fox by day under {roof} \\d', 'asleep')] for roof in ('a roof', 'half a roof', 'no roof')},
        'rolls': {'rolls': rolls.pop(()), 'hops after': {str(after): count for after, count in sorted(rolls.items())}},
        'snacks': {food: [[tick for tick, _ in run[1:]] for run in each(f'panda and {food} \\d', 'left')] for food in ('bamboo', 'cake', 'wheat')},
        'digs': [[tick, *value[:1]] for tick, value in told('item', r'sniffer digs \d')],
        'chickens': [[value[0] for _, value in run] for run in each(r'fox and chicken, .*', 'hurt', load(night))],
        'berries': {str(growth): [[value[0] for _, value in run] for run in each(f'fox and berries {growth} \\d', 'item', load(night))] for growth in (1, 2, 3)},
        'seats': {seat: seen for seat, seen in cat_seats(load(seats)).items()},
    }
    text = '{\n' + ',\n'.join(f' {json.dumps(key)}: {json.dumps(value)}' for key, value in table.items()) + '\n}\n'
    commit('mobs_wilds', 'mobs/wilds.json', text, sum(len(value) for value in table.values()), [*day, *night, *seats],
           'M9: walled pens of 14 by 14 without a player (technical.py run wilds, wilds_night, cats); goats rest a second between rams and jumps')
    print(text[-3000:])


def cat_seats(both: list[dict]) -> dict[str, list]:
    """Of each cat: when it got onto the block and when off it again."""
    out: dict[str, list] = {}
    for run in both:
        for name, case in run.items():
            seat = re.fullmatch(r'cat and (.*) \d', name)[1]
            stays, since = [], None
            for tick, what, value in case['rows']:
                if what == 'on' and value and value[0] == 4 and since is None:
                    since = [tick, value[1]]
                elif what == 'on' and not value and since:
                    stays.append([since[0], tick - since[0], since[1]])
                    since = None
            if since:
                stays.append([since[0], None, since[1]])
            out.setdefault(seat, []).append(stays)
    return out


def swim_acts() -> None:
    """M7: what water mobs do when they are hurt, crowded, dried out or beside their prey."""
    sources = runs('swim_acts')
    both_runs = [json.loads(path.read_text(encoding='utf-8')) for path in sources]
    rows_of = lambda name: [run[name]['rows'] for run in both_runs]  # noqa: E731
    puffs: dict[str, dict] = {}
    dead: dict[str, list] = {}
    dry, guards, frogs, eggs, fights, usual = {}, {}, {}, {}, {}, {}
    for name in both_runs[0]:
        if any(run[name].get('errors') for run in both_runs):
            raise SystemExit(f'{name}: refused')
        told = rows_of(name)
        hurts = [[(tick, *value) for tick, what, value in rows if what == 'hurt'] for rows in told]
        if match := re.fullmatch(r'pufferfish (\S+) from (\w+)', name):
            seen = [[[tick, value] for tick, what, value in rows if what == 'puffed'] for rows in told]
            puffs.setdefault(match[2], {})[match[1]] = seen[0] if seen[0] == seen[1] else {'runs': seen}
        elif match := re.fullmatch(r'axolotls hit (.*) \d', name):
            tally = dead.setdefault(match[1], [0, 0])
            for rows in told:
                tally[0] += max((value for _, what, value in rows if what == 'playing dead'), default=0)
                tally[1] += 40
        elif match := re.fullmatch(r'(\w+) (on land|in a wet slab|on land, .*)', name):
            dry.setdefault(match[1], {})[match[2]] = [[tick for tick, *_ in run] for run in hurts]
        elif match := re.fullmatch(r'(\w+) (\S+) from a squid', name):
            guards.setdefault(match[1], {})[match[2]] = [[[tick, damage, cause] for tick, who, damage, cause, _ in run if who == 'squid'] for run in hurts]
        elif match := re.fullmatch(r'frog and small (\w+) \d', name):
            for rows in told:
                frogs.setdefault(match[1], []).append(next([tick, value] for tick, what, value in rows if what == 'items' and value))
        elif match := re.fullmatch(r'(\w+) and turtle eggs \d', name):
            for rows in told:
                eggs.setdefault(match[1], []).append(next((tick for tick, what, value in rows if what == 'eggs' and value == 'air'), None))
        elif match := re.fullmatch(r'(\w+) and (\w+) \d', name):
            for run in hurts:
                fights.setdefault(f'{match[1]} and {match[2]}', []).append([sum(who == 'prey' for _, who, *_ in run), sum(who == 'hunter' for _, who, *_ in run)])
        elif match := re.fullmatch(r'(\w+) hit \d', name):
            for rows in told:
                path = track(rows, 'at', range(60, 162))
                steps = [round(math.dist(a, b), 3) for a, b in zip(path, path[1:]) if isinstance(a, list) and isinstance(b, list)]
                usual.setdefault(match[1], []).extend(step for step in steps if step > 0.004)
    steps = {kind: [round(sorted(all_steps)[int(part * (len(all_steps) - 1))], 3) for part in (0.1, 0.5, 0.9)] for kind, all_steps in usual.items()}
    tables = {'puffs': puffs, 'plays dead': dead, 'dries': dry, 'beams': guards, 'frogs': frogs, 'eggs': eggs, 'fights': fights, 'after a hit': steps}
    text = '{\n' + ',\n'.join(lines(name, table) for name, table in tables.items()) + '\n}\n'
    commit('mob_swim_acts', 'mobs/swim_acts.json', text, sum(map(len, tables.values())), sources,
           'puffs: [tick, stage] of a pufferfish so far from another that comes at tick 20 and goes at 160. plays dead: how many of so many axolotls hit once for so much, or down to such a health. dries: the ticks axolotls and dolphins '
           'were hurt in, set on land at tick 2, with a timer of ten seconds instead of their own. beams: [tick, damage, cause] on a held squid at each distance. frogs: [tick, items] of a small slime or magma cube eaten. '
           'eggs: the tick three turtle eggs were broken. fights: blows on the prey and on the hunter in 400 ticks. after a hit: the 10th, middle and 90th of 100 steps 20 ticks and more after a blow')
    print({name: len(table) for name, table in tables.items()}, steps)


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
                if part.endswith('_noon'):
                    place = 'under the sky at noon'
                hurt: dict[str, list] = {}
                end, last, top = None, None, 0
                for tick, what, value in case['rows']:
                    if what == 'hurt':
                        hurt.setdefault(value[1], []).append((tick, value[0]))
                    elif what in ('gone', 'end'):
                        end = [tick, value] if what == 'gone' else value
                    elif what == 'state':
                        last = value
                    elif what == 'top':
                        top = value
                said = {'end': end, **({'state': last} if last else {}), **({'top': top} if top > 1.3 else {})}
                for cause, blows in hurt.items():
                    gaps = sorted(b[0] - a[0] for a, b in zip(blows, blows[1:]))
                    said[cause] = {'first': blows[0][0] - 2, 'times': len(blows), 'damage': sorted({damage for _, damage in blows}), **({'every': gaps[len(gaps) // 2]} if gaps else {})}
                table.setdefault(place, {}).setdefault(kind, [None, None])[n] = said
    # Runs that agree say it once; a neighbour's boom, a fall and where it stood in the end are the run's own.
    others = ('fall', 'fallingBlock', 'sonicBoom', 'thorns', 'entityAttack', 'void', 'contact')

    def agreed(one: dict, two: dict) -> dict | list:
        out = {key: one[key] for key in ('end', 'state', 'top') if key in one and one[key] == two.get(key)}
        for cause in (one.keys() | two.keys()) - {'end', 'state', 'top'}:
            a, b = one.get(cause), two.get(cause)
            if a and b and a['damage'] == b['damage'] and abs(a['first'] - b['first']) <= 1 and a.get('every') == b.get('every'):
                out[cause] = {**a, 'times': min(a['times'], b['times'])}
            elif cause not in others:
                return [one, two]
        return out

    for mobs in table.values():
        for kind, (one, two) in mobs.items():
            mobs[kind] = agreed(one, two)
    text = '{\n' + ',\n'.join(lines(place, mobs) for place, mobs in sorted(table.items())) + '\n}\n'
    entries = sum(map(len, table.values()))
    commit('surroundings', 'mobs/surroundings.json', text, entries, sources,
           'every mob a minute in each surrounding, without a player: by cause the tick of the first hurt, how many, the usual gap and the damage; '
           'end is [height, health] or [tick, what is there instead], top the highest it got if that is over 1.3')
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


def track(rows: list, name: str, ticks: range) -> list:
    """Where `name` is on each tick: its last value up to then."""
    seen = {when: now for when, what, now in rows if what == name}
    out, value = [], None
    for tick in range(ticks.stop):
        value = seen.get(tick, value)
        if tick >= ticks.start:
            out.append(value)
    return out


def shared_way(one: list, two: list, axis: int, near: float = 2e-3) -> list:
    """One axis of two tracks as long as the runs agree: from then on the actor goes its own way."""
    out = []
    for a, b in zip(one, two):
        if a == b == 'gone':
            return [*out, 'gone']
        if not (isinstance(a, list) and isinstance(b, list)) or any(abs(p - q) > near for p, q in zip(a, b)):
            break
        out.append(round(a[axis], 3))
    return out


def pushed() -> None:
    """M3: what a piston, a cow, a minecart and a crowd do to every actor, what rests on what, and who presses which plate."""
    pairs = {group: runs(group) for group in ('pushing', 'bumping', 'resting', 'crowds', 'plates')}
    data = {group: [json.loads(path.read_text(encoding='utf-8')) for path in pair] for group, pair in pairs.items()}
    tables = []

    def played(group: str, name: str) -> tuple[list, list] | None:
        cases = [run[name] for run in data[group]]
        return None if any(case.get('errors') for case in cases) else tuple(case['rows'] for case in cases)

    pistons: dict[str, dict] = {}
    # The head is half out at tick 16 and out at 17.
    for way, axis, ticks in (('straight on', 0, range(15, 18)), ('at its edge', 0, range(15, 18)), ('from below', 1, range(15, 18)), ('by slime', 0, range(16, 22))):
        for kind in sorted({name.split(', ')[0] for name in data['pushing'][0] if ', stuck' not in name}):
            if both_runs := played('pushing', f'{kind}, {way}'):
                tracks = [track(rows, 'at', ticks) for rows in both_runs]
                pistons.setdefault(kind, {})[way] = shared_way(*tracks, axis)
                if way == 'at its edge' and (aside := shared_way(*tracks, 2)) and isinstance(aside[-1], float) and abs(aside[-1] - aside[0]) > 0.01:
                    pistons[kind]['aside'] = aside
    for kind in ('arrow', 'thrown_trident'):
        for name in (f'{kind}, stuck in the block beside the head', f'{kind}, stuck in the wall opposite'):
            one, two = played('pushing', name)
            pistons[kind][name.split(', ')[1]] = [row for row in one if row in two and row[1] == 'at']
    tables.append(lines('pistons', pistons))

    shoves: dict[str, dict] = {}
    for kind in [name.removeprefix('a cow in ') for name in data['bumping'][0] if name.startswith('a cow in ')]:
        if not (met := played('bumping', f'a cow in {kind}')):
            continue
        ticks = range(7, 27)
        shoves[kind] = {'it': shared_way(*(track(rows, 'at', ticks) for rows in met), 0), 'cow': shared_way(*(track(rows, 'cow', ticks) for rows in met), 0)}
        if f'chest_minecart into {kind}' in data['bumping'][0] and (met := played('bumping', f'chest_minecart into {kind}')):
            ticks = range(20, 59)
            shoves[kind] |= {'run into': shared_way(*(track(rows, 'at', ticks) for rows in met), 0)[::3], 'the cart': shared_way(*(track(rows, 'cart', ticks) for rows in met), 0)[::3]}
    tables.append(lines('shoves', shoves))

    seats: dict[str, dict] = {'minecart': {}, 'boat': {}}
    for vehicle, mark in (('minecart', 'minecart into '), ('boat', 'a boat beside ')):
        for name in data['bumping'][0]:
            if name.startswith(mark) and (met := played('bumping', name)):
                rode = [any(what == 'rides' and value for _, what, value in rows) for rows in met]
                if rode[0] == rode[1]:
                    seats[vehicle][name.removeprefix(mark)] = rode[0]
    tables.append(lines('seats', {vehicle: {('takes' if taken else 'leaves'): sorted(kind for kind, was in table.items() if was == taken) for taken in (True, False)}
                                  for vehicle, table in seats.items()}))

    rests: dict[str, dict] = {}
    for name in data['resting'][0]:
        one, two = (track(rows, 'above', range(78, 79)) for rows in played('resting', name))
        # A shulker in the air goes where chance takes it.
        if one == two and ' on ' in name:
            above, below = name.split(' on ')
            rests.setdefault(below, {})[above] = one[0] if one[0] == 'gone' else round(one[0][1], 3)
        elif ' against ' in name:
            above, below = name.split(' against ')
            rests.setdefault(below, {})['a cow against its side'] = shared_way(*(track(rows, 'above', range(16, 50)) for rows in played('resting', name)), 0)[::3]
    tables.append(lines('rests', rests))

    crowds: dict[str, dict] = {}
    for name in data['crowds'][0]:
        count, kind = name.split(' of ')
        both_runs = played('crowds', name)
        crowds.setdefault(kind, {})[count] = {'left': min(row[2] for rows in both_runs for row in rows if row[1] == 'left'),
                                              'hurt': max([row[2] for rows in both_runs for row in rows if row[1] == 'hurt'], default=0)}
    tables.append(lines('crowds', crowds))

    plates: dict[str, dict] = {}
    for name in data['plates'][0]:
        kind, plate = name.replace('an arrow into ', 'arrow shot into on ').split(' on ')
        if not (both_runs := played('plates', name)):
            continue
        said = []
        for rows in both_runs:
            # A string only shows that it is powered with a hook beside it.
            seen = [[tick, int(re.search(r'\d+', value)[0]) if 'signal' in value else int(value.split('=')[-1].rstrip(']') == 'true')]
                    for tick, what, value in rows if what in ('plate', 'button') and '=' in value]
            said.append(seen[1:])
        plates.setdefault(plate, {})[kind] = said[0] if said[0] == said[1] else None
    tables.append(lines('plates', {plate: {json.dumps(told, separators=(',', ':')) if told is not None else 'chance': sorted(k for k, v in table.items() if v == told)
                                           for told in table.values()} for plate, table in plates.items()}))

    text = '{\n' + ',\n'.join(tables) + '\n}\n'
    commit('mob_pushes', 'mobs/pushed.json', text, sum(t.count('\n') for t in tables), [path for pair in pairs.values() for path in pair],
           'pistons: x (y from below) on the ticks 15 to 17 of each actor beside a head that is half out at 16 and out at 17, 16 to 21 with slime on the head; `aside` is z. '
           'shoves: x on each tick of the actor at 0.5 and of the cow at 0 from their first on, and of a chest minecart that runs at it, every third tick. '
           'A track ends where the two runs part: from there the actor goes its own way. seats: whom an empty vehicle takes in. rests: how high a thing dropped on another comes to lie. '
           'crowds: how many of a kind were left of so many in one block after a minute, and hurt at most. plates: [tick, power] from the coming at tick 4 to the going at 40, and who does so')
    print({group: len(run[0]) for group, run in data.items()}, len(text) // 1024, 'KB')


def smother() -> None:
    """M1: the ticks in which mobs inside blocks and under water are hurt."""
    sources = runs('smother')
    both = [json.loads(path.read_text(encoding='utf-8')) for path in sources]
    table = {}
    for name in both[0]:
        if re.search(r'moved|hit|water, away', name):
            continue
        seen = [[tick for tick, what, value in run[name]['rows'] if what == 'hurt' and value[0] in ('suffocation', 'drowning')][:12 if 'away' in name else 6] for run in both]
        if seen[0] == seen[1]:
            table[name] = seen[0]
    text = '{\n' + ',\n'.join(f' {json.dumps(name)}: {json.dumps(ticks)}' for name, ticks in sorted(table.items())) + '\n}\n'
    commit('mobs_smother', 'mobs/smother.json', text, len(table), sources, 'M1: the first six (twelve where the stone goes and comes back) hurts of cows, pigs and zombies made or buried in twelve ticks in a row; what one run showed otherwise is left out')
    print(len(table), 'of', len(both[0]))


def breath() -> None:
    """M1: at what height each mob breathes, and in which blocks it does not."""
    sources = runs('breath')
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in sources)
    table: dict[str, dict] = {}
    for kind in first:
        said = []
        for run in (first, second):
            if run[kind].get('errors'):
                raise SystemExit(f'{kind}: {run[kind]["errors"][:2]}')
            seen = {what: value for _, what, value in run[kind]['rows']}
            width, height, head = seen['box']
            one = {'box': [width, height], 'head': head}
            # A hurt is told two steps, of a 200th of the height each, after the point went under.
            step = min(height, 2.8) / 200
            for what, top in (('in water at', -1 / 9), ('in stone at', 0.0)):
                # A fish in stone lacks its water anyway, water itself hurts some (by 1), and an endermite breathes at its feet, which are wet from the start.
                fish = 'in water at' in seen and seen['in water at'][2] == 'suffocation'
                if what in seen and not (what == 'in stone at' and fish) and seen[what][1] == 2 and seen[what][2] in ('drowning', 'suffocation') and (kind, what) != ('endermite', 'in water at'):
                    depth = -seen[what][0] + (0 if what == 'in water at' and seen[what][2] == 'drowning' else top + (1 / 9 if top else 0))
                    depth += 2 * step if seen[what][2] == 'suffocation' and what == 'in water at' else -2 * step
                    one[what.removesuffix(' at')] = round(depth, 3)
            one['hurt in'] = {}
            for what, value in seen.items():
                if what.startswith('in ') and not what.endswith(' at') and value[1] in ('drowning', 'suffocation'):
                    one['hurt in'].setdefault(value[1], []).append(what.removeprefix('in '))
            said.append(one)
        one, two = said
        # What only one run saw is left out: a snow golem or an enderman is hurt by water itself, a shulker peeks, a witch drinks.
        table[kind] = {key: value for key, value in one.items() if two.get(key) == value}
    # Many mobs are hurt in the same blocks: name each list once.
    sets: dict[str, list[str]] = {}
    for kind, one in table.items():
        if 'hurt in' in one:
            sets.setdefault(json.dumps(one.pop('hurt in'), sort_keys=True), []).append(kind)
    blocks = [{'mobs': sorted(kinds), **json.loads(told)} for told, kinds in sets.items() if told != '{}']
    text = '{\n' + lines('mobs', table) + ',\n "blocks": [\n' + ',\n'.join('  ' + json.dumps(row) for row in blocks) + '\n ]\n}\n'
    commit('mob_breath', 'mobs/breath.json', text, len(table), sources,
           'every mob with a copy of its definition that has no air to lose, so that a hurt tells the tick it cannot breathe: `in water` and `in stone` are how far above its feet the point is that must not be under '
           'the top of the block (to a 200th of its height); `blocks` which blocks around its head hurt it, by cause (`fence`, `wet fence`: dry and waterlogged; the block of air is what a fish lacks its water in). '
           'A piglin and a hoglin turn before the stone')
    print(len(table), 'mobs,', len(blocks), 'sets of blocks')


def climbs() -> None:
    """M1: how every mob goes up and down ladders, vines, scaffolding, cobweb and powder snow."""
    sources = runs('climbs')
    first, second = (json.loads(path.read_text(encoding='utf-8')) for path in sources)
    ways: dict[str, dict[str, list]] = {}
    for name in first:
        kind, way = name.split(': ', 1)
        heights = []
        for run in (first, second):
            if run[name].get('errors'):
                raise SystemExit(f'{name}: {run[name]["errors"][:2]}')
            heights.append(track(run[name]['rows'], 'y', range(5 if 'high' not in way else 2, 88)))
        # As long as the runs agree: a flyer or a fish goes its own way.
        same = []
        for one, two in zip(*heights):
            if one is None or (one != two and (isinstance(one, str) or isinstance(two, str) or abs(one - two) > 2e-3)):
                break
            same.append(one)
        if len(same) > 5:
            ways.setdefault(way, {}).setdefault(json.dumps(same), []).append(kind)
    text = '{\n' + ',\n'.join(f' {json.dumps(way)}: [\n' + ',\n'.join(f'  {{"mobs": {json.dumps(sorted(kinds))}, "y": {heights}}}' for heights, kinds in groups.items()) + '\n ]' for way, groups in ways.items()) + '\n}\n'
    commit('mob_climbs', 'mobs/climbs.json', text, sum(map(len, ways.values())), sources,
           'every mob under Slowness 255, its feet above the floor each tick, by the mobs that move alike; ladders, vines and a bare wall: pushed 0.1 a tick against the wall behind them from tick 6 to 45 (the first height is that of tick 5), then let go; '
           'the others: let go 8, 7, 5, 2.2 and 7 blocks up (the first height is that of tick 2, as it comes). A track ends where the two runs part')
    print({way: len(groups) for way, groups in ways.items()}, len(text) // 1024, 'KB')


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
    {'stack-sizes': stack_sizes, 'creative': creative, 'clicks': clicks, 'block-surroundings': block_surroundings, 'picks': picks, 'pick-names': pick_names, 'breaks': breaks, 'drops-many': drops_many, 'holders': holders, 'living': living, 'strolls': strolls, 'looks': looks, 'pairs': pairs, 'meeting': meeting, 'surroundings': surroundings, 'mobs': mobs, 'pushed': pushed, 'breath': breath, 'smother': smother, 'climbs': climbs, 'handled': handled, 'swimmers': swimmers, 'swim-acts': swim_acts, 'wilds': wilds, 'natural': natural, 'structures': structures, 'village-records': village_records, 'village-children': village_children}[sys.argv[1]]()
