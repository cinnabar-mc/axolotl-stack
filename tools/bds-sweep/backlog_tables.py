"""Compact tables out of the runs that answer docs/research/verification-backlog.md, with what our own data says.

    python tools/bds-sweep/backlog_tables.py stack-sizes | clicks | block-surroundings | picks | breaks | drops-many | holders | creative | living | surroundings | mobs | pushed | handled | growth | bone-meal | poplars | borders | settling | note-blocks
        | structure-spawns | loaded-chunks | contraptions | stasis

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
        found = [next((value for _, what, value in run[name]['rows'] if what == 'health'), None) for run in (first, second)]
        if found[0] and found[1]:
            lost = [value[0] - value[1] if value[2] != 'dead' else 'dead' for value in found]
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


def cases(path: Path) -> dict:
    return json.loads(path.read_text(encoding='utf-8'))


def shut(value: object) -> str:
    return json.dumps(value, separators=(',', ':'))


def structure_spawns() -> None:
    """What a swamp hut, an ocean monument and a pillager outpost spawn, and the same beside them."""
    wanted = {'swamp hut': ('witch', 'cat'), 'ocean monument': ('guardian', 'elder_guardian'), 'pillager outpost': ('pillager',)}
    sources, out = [], []
    for label in ('midnight', 'noon', 'midnight_kept', 'noon_kept'):
        for path in runs(f'structures_{label}'):
            sources.append(path)
            (case,) = cases(path).values()
            said: dict = {'run': label.replace('_', ', ')}
            for place, kinds in wanted.items():
                here = [(tick, *value) for tick, what, value in case['rows'] if what == place and value[0] in kinds]
                spots: dict = {}
                for tick, kind, _, x, y, z, away, light, sky, below, at, _ in here:
                    spot = spots.setdefault(f'{kind} {x:.0f} {y:.0f} {z:.0f}', [0, away, Counter(), below, at])
                    spot[0] += 1
                    spot[2][light] += 1
                said[place] = {
                    'groups': {kind: {str(n): k for n, k in sorted(Counter(Counter(row[0] for row in here if row[1] == kind).values()).items())} for kind in kinds},
                    'outside': {kind: sum(what == f'{place}, outside' and value[0] == kind for _, what, value in case['rows']) for kind in kinds},
                    'spots': {spot: [n, away, {str(light): k for light, k in sorted(lights.items())}, below, at] for spot, (n, away, lights, below, at) in sorted(spots.items(), key=lambda row: -row[1][0])},
                }
                if 'kept' in label:
                    live = [value for _, what, value in case['rows'] if what == f'there are, {place}']
                    said[place]['most at once'] = {kind: max((one.get(kind, 0) for one in live), default=0) for kind in kinds}
                    said[place]['gone after'] = {kind: sorted(value[2] for _, what, value in case['rows'] if what == 'gone' and value[:2] == [place, kind]) for kind in kinds}
            said['at the start'] = Counter(f'{value[0]}: {value[1]}' for _, what, value in case['rows'] if what == 'at the start' and value[1] in sum(wanted.values(), ()))
            said['cats taken away'] = sum(what == 'taken away' for _, what, _ in case['rows'])
            out.append(said)
    text = '[\n' + ',\n'.join(f' {shut(said)}' for said in out) + '\n]\n'
    commit('structure_spawns', 'structure_spawns.json', text, len(out), sources,
           'seed 12345, ten minutes a run, a still player some 30 blocks from the middle of each structure and one out of its reach (`outside`). `groups`: how many came in one tick: how often; '
           '`spots`: "kind x y z": [times, blocks from the player, {light: times}, block under it, block at it]. New mobs are taken away at once; in the runs that say kept they stay: '
           '`most at once`, and the age in ticks at which each went. Where the cat was taken away after a minute, none came again')
    print(len(out), 'runs,', len(text) // 1024, 'KB')


# Where the players of `kept_box.js` walk: six ways out, and with RING once around at 7.
WALKED = [(0, 0), *((dx * n, dz * n) for dx, dz in ((1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1)) for n in range(1, 12))]
RING = [(x, z) for x in range(-7, 8) for z in range(-7, 8) if 7 in (abs(x), abs(z)) or x == z == 0]


def loaded_chunks() -> None:
    """T2, C15 and C16: what stays or gets loaded without ticking."""
    sources, times = [], {}
    for label, off in (('near', 4), ('far', 8), ('middle', 0)):
        for n, path in enumerate(runs(f'arrivals_{label}')):
            sources.append(path)
            for _, place, first in cases(path)['arrivals']['rows']:
                if isinstance(first, dict):
                    for at, tick in first.items():
                        times.setdefault(place, {}).setdefault(at, []).append(tick)
    lines_ = []
    for place, chunks in times.items():
        ready = sorted((tuple(map(int, at.split())) for at, ticks in chunks.items() if max(ticks) <= 5))
        slow = sorted(tick for ticks in chunks.values() for tick in ticks if tick > 5)
        mixed = sorted(at for at, ticks in chunks.items() if min(ticks) <= 5 < max(ticks))
        lines_.append(f'  {json.dumps(place)}: {{"ready": {shut(ready)}, "others": {shut([len(slow), slow[0], slow[len(slow) // 2], slow[-1]] if slow else [])}, "mixed": {shut(mixed)}}}')
    kept = []
    for label in ('kept_time', 'kept_time_frame', 'kept_time_without', 'kept_time_soon', 'kept_time_bed'):
        pair = runs(label)
        sources += pair
        said = [{what: value for _, what, value in case['rows']} for path in pair for case in cases(path).values()]
        if said[0] != said[1]:
            raise SystemExit(f'{label}: the worlds disagree: {said}')
        kept.append(f'  {json.dumps(label)}: {shut(said[0])}')
    pair = runs('point_moves')
    sources += pair
    moved = [[[what, value] for _, what, value in cases(path)['points']['rows'] if not isinstance(value, dict) and what != 'where they are'] for path in pair]
    if moved[0] != moved[1]:
        raise SystemExit(f'point_moves: the worlds disagree: {moved}')
    set_there = [sorted([*map(int, at.split())] for at, tick in value.items() if tick <= 5) for path in pair for _, _, value in cases(path)['points']['rows'] if isinstance(value, dict)]
    if any(one != set_there[0] for one in set_there):
        raise SystemExit(f'point_moves: other chunks: {set_there}')
    box: dict = {}
    for label, count in (('kept_box', 2), ('kept_box_12', 1), ('kept_box_ring', 2)):
        for path in runs(label, count):
            sources.append(path)
            left = {tuple(at) for _, what, value in cases(path)['box']['rows'] for at in value if what == 'the own spawn point: after 400 ticks'}
            others = [what for _, what, value in cases(path)['box']['rows'] if 'after 400' in what and 'spawn' not in what and value]
            if others:
                raise SystemExit(f'{path.stem}: {others} kept something')
            walked = set(RING if 'ring' in label else WALKED)
            for at in walked:
                box.setdefault(at, set()).add(at in left)
    if any(len(seen) > 1 for seen in box.values()):
        raise SystemExit(f'the box: the worlds disagree at {[at for at, seen in box.items() if len(seen) > 1]}')
    pair = runs('world_spawn')
    sources += pair
    stories = []
    for path in pair:
        step, story = '', {}
        for _, what, value in (row for name, case in cases(path).items() if name != 'last tick' for row in case['rows']):
            if what == 'step':
                step = value
            elif step and what in ('loaded', 'moved'):
                story.setdefault(step, {})[what] = value[0] if isinstance(value, list) else value
        stories.append(story)
    # The hopper starts a tick or two apart: both worlds' counts are kept.
    story = {name: {what: [one[name].get(what) for one in stories] for what in ('loaded', 'moved') if any(what in one[name] for one in stories)} for name in stories[0]}
    text = ('{\n "arrivals": {\n' + ',\n'.join(lines_) + '\n },\n "kept": {\n' + ',\n'.join(kept) + '\n },\n'
            f' "box": {{"stay": {shut(sorted(at for at, seen in box.items() if True in seen))}, "go": {shut(sorted(at for at, seen in box.items() if False in seen))}}},\n'
            f' "the point changes": {{"told": {shut(moved[0])}, "loaded around a new point": {shut(set_there[0])}}},\n "world spawn": {{\n'
            + ',\n'.join(f'  {json.dumps(name)}: {shut(said)}' for name, said in story.items()) + '\n }\n}\n')
    commit('loaded_chunks', 'loaded_chunks.json', text, len(lines_) + len(kept) + len(story), sources,
           'arrivals: a scout comes to a place of natural terrain; `ready`: the chunks [x, z] from the middle that ticked within 5 ticks in every world (loaded before), `others`: [times, least, middle, most] '
           'ticks the rest took. kept: ticks a chunk stays after its player left. box: chunks [x, z] from the chunk of the own spawn point that a player walked through, which of them stay 400 ticks after it left and which go, at view distance 6 and 12. the point changes: [what, [gone, tick]], the points change at tick 700, that of the player in the Nether at 1100. world spawn: a fresh flat world, step by step: chunks that ticked and are still loaded, and the items a hopper has moved')
    print(len(text) // 1024, 'KB')


def contraptions() -> None:
    """T2, B: order within a tick, frozen actors, hoppers at a chunk's border, stairs, TNT in blocks, composters."""
    sources, parts = [], []

    def add(name: str, table: dict) -> None:
        parts.append(f' {json.dumps(name)}: {{\n' + ',\n'.join(f'  {json.dumps(key)}: {shut(value)}' for key, value in table.items()) + '\n }')

    for label, name in (('leads_order', 'order, in a ticking area'), ('leads_order_near', 'order, beside a player')):
        pair = runs(label)
        sources += pair
        worlds: list[dict] = []
        for path in pair:
            table: dict = {}
            for _, kind, hits in cases(path)['order']['rows']:
                table.setdefault(kind, []).append(hits[0][1] if len(hits) == 1 else hits)
            worlds.append(table)
        add(name, {kind: rounds if rounds == worlds[1][kind] else {'worlds': [rounds, worlds[1][kind]]} for kind, rounds in worlds[0].items()})
    pair = runs('leads_reload')
    sources += pair
    first, second = ({what: value for _, what, value in cases(path)['reload@2']['rows']} for path in pair)
    assert first == second
    add('order, after a restart in the air', first)
    pair = runs('leads_frozen')
    sources += pair
    frozen: dict = {}
    for path in pair:
        for tick, what, value in cases(path)['frozen']['rows']:
            if what != 'teleport' and value[0] != 'before':
                frozen.setdefault(what, {}).setdefault(path, []).append([tick % 260 - 60, *value[:2]])
    table = {}
    for what, worlds_ in frozen.items():
        if 'minecart' in what:
            continue
        falls = [next((tick for tick, _, y in rows_ if 0 < tick and y < 1), None) for rows_ in worlds_.values()]
        pulled = [round(rows_[2][1], 1) if len(rows_) > 2 else None for rows_ in worlds_.values()]
        table[what] = {'pulled to': pulled, 'falls at': falls}
    add('pulled out of a chunk that does not tick', table)
    pair = runs('leads_cells')
    sources += pair
    first, second = map(cases, pair)
    hoppers, stairs, tnt, composters = {}, {}, {}, {}
    for name, case in first.items():
        both_ = [case['rows'], second[name]['rows']]
        if name.startswith('hopper in'):
            taken = [next((tick - 5 for tick, what, value in rows_ if what == 'in hopper' and value), None) for rows_ in both_]
            assert taken[0] == taken[1], name
            hoppers[name] = taken[0]
        elif 'over stairs' in name:
            ends = [[value[:3] for _, what, value in rows_ if what.startswith('item#') and value][-1] for rows_ in both_]
            assert ends[0] == ends[1], name
            stairs[name] = ends[0]
        elif name.startswith('TNT'):
            tnt[name] = [[round(v, 1) for v in [value for _, what, value in rows_ if what == 'tnt'][-1]] for rows_ in both_]
        elif 'composter' in name:
            seen = [[[tick, what, value] for tick, what, value in rows_ if what in ('composter', 'in hopper') and tick] for rows_ in both_]
            assert seen[0] == seen[1], name
            composters[name] = seen[0]
    pair = runs('leads_trident')
    sources += pair
    tridents = {}
    for way in cases(pair[0]):
        axis = 0 if way in ('east', 'west') else 2
        for path in pair:
            throws: dict = {}
            for _, what, value in cases(path)[way]['rows']:
                off, what = what.split(' ', 1)
                one = throws.setdefault(off, {'at': None, 'moves': [], 'falls': None})
                if what == 'stands':
                    one['at'] = value[axis]
                elif what == 'moves' and value[1] == 'gone':
                    one['moves'] = 'gone'
                elif what == 'moves' and value[0] < 35:
                    one['moves'].append([value[0], round(value[1][axis] - one['at'], 2)])
                elif what == 'moves' and one['falls'] is None:
                    one['falls'] = value[0]
            tridents.setdefault(way, []).extend([one['at'], one['moves'], one['falls']] for one in throws.values())
    add('a trident in a pushed block', {way: sorted(throws) for way, throws in tridents.items()})
    add('hopper: ticks until it has the item', hoppers)
    add('where a dropped item ends', stairs)
    add('TNT ends at', tnt)
    add('composter', composters)
    text = '{\n' + ',\n'.join(parts) + '\n}\n'
    commit('contraption_leads', 'contraptions.json', text, text.count('\n') - len(parts) * 2, sources,
           'order: eight things made one after the other (0 to 7) that hit the ground or blow up in one tick, by the order they did, round by round. pulled out: an actor that a piston takes from a loaded '
           'chunk that does not tick at tick 5, the ground under it gone at 20, what the name says at 90: the tick it falls. hopper: the item lies so many sixteenths of a block from the middle of the hopper along x; '
           'null is never in 55 ticks. where an item ends, TNT ends at: x, y, z from the cell of the stairs or the cube. composter: [tick, what, value], set at tick 5. '
           'a trident in a pushed block: by the way of the push [where it stood along the push, 0 to 1 on the block, [[tick after the power, how far it has gone]], the tick it falls]; the block it then stands on '
           'becomes glass at 20 and air at 35; null: it hangs on')
    print(len(text) // 1024, 'KB')


def stasis() -> None:
    """T2, C17: whom a pearl in a stasis chamber pulls, and what becomes of the pearl when it is left alone."""
    sources, worlds = [], [{}, {}]
    for label in ('pearl_alone', 'pearl_spawn'):
        pair = runs(label)
        sources += pair
        for world, path in zip(worlds, pair):
            for _, what, value in cases(path)['alone']['rows']:
                name, _, step = what.rpartition(': ')
                if step == 'after':
                    world.setdefault(name, {})['pulled'] = value[0] == 'PULLED'
                elif step == 'seen again':
                    # In memory all the time it is there at once; else it comes with its chunk.
                    world.setdefault(name, {})['back after'] = value[0]
    table = {}
    for name, first in worlds[0].items():
        second = worlds[1][name]
        if first['pulled'] != second['pulled']:
            raise SystemExit(f'{name}: the worlds disagree')
        table[name] = {'pulled': first['pulled'], 'stayed in memory': max(first['back after'], second['back after']) == 1}
    pair = runs('pearls')
    sources += pair
    for path in pair:
        for name, case in cases(path).items():
            for _, what, value in case['rows']:
                if what.endswith(': after') and isinstance(value[1], list):
                    where = value[1]
                    key = 'nobody near for a minute, thrower ' + what.removesuffix(': after') if '@1' in name else what.removesuffix(': after')
                    row = table.setdefault(key, {'pulled': False})
                    if where[0] == 'overworld' and abs(where[3] - 2000) < 50:
                        row['pulled'] = True
    pull = runs('pearl_pull', 1)
    sources += pull
    for _, what, value in cases(pull[0])['pull']['rows']:
        if what.endswith(': moves'):
            table.setdefault(f'its chunk ticks, {what.removesuffix(": moves")}', {'pulled': True})
    text = '{\n' + ',\n'.join(f' {json.dumps(name)}: {shut(row)}' for name, row in table.items()) + '\n}\n'
    commit('stasis', 'stasis.json', text, len(table), sources,
           'a pearl bobs over bubbles, its thrower goes away, a scout comes and the trapdoor over it shuts: whether the thrower is pulled; `stayed in memory`: whether the pearl was there in the tick the scout came. '
           'Away is 5,000 blocks where nothing is said; the rows with a spawn point were alone for 1,400 ticks and more. The rows of `its chunk ticks` were played once, all others in two worlds')
    print(len(table), 'rows', json.dumps(table, indent=1))


if __name__ == '__main__':
    {'stasis': stasis, 'structure-spawns': structure_spawns, 'loaded-chunks': loaded_chunks, 'contraptions': contraptions, 'note-blocks': note_blocks, 'settling': settling, 'borders': borders, 'growth': growth, 'bone-meal': bone_meal, 'poplars': poplars, 'stack-sizes': stack_sizes, 'creative': creative, 'clicks': clicks, 'block-surroundings': block_surroundings, 'picks': picks, 'breaks': breaks, 'drops-many': drops_many, 'holders': holders, 'living': living, 'meeting': meeting, 'surroundings': surroundings, 'mobs': mobs, 'pushed': pushed, 'handled': handled}[sys.argv[1]]()
