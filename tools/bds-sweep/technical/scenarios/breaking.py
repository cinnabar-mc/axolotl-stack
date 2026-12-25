"""The `breaking` group (backlog B3): every block by hand and with the diamond tool of its kind, and the soft ones with
shears and a sword. `ONLY=stone,dirt` plays those, `TOOLS=all` every diamond tool on every block, under Haste V."""

import os
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / 'tools/bds-sweep'))
import native  # noqa: E402

PLAYERS = 8
# No player breaks these, or they are no blocks to stand in a cell.
SKIPPED = re.compile(r'air|(flowing_)?(water|lava)|.*portal|.*_?fire|light_block.*|moving_block|piston_arm_collision|sticky_piston_arm_collision|'
                     r'bubble_column|structure_void|unknown|client_request_placeholder_block|camera|element_.*|hard_.*|.*chemistry.*|compound_creator|'
                     r'lab_table|material_reducer|underwater_t(orch|nt)|colored_torch.*|reserved6|info_update2?|netherreactor|glowingobsidian|stonecutter')
SOFT = re.compile(r'.*(leaves|wool|carpet|vine|web|plant|roots|lichen|melon_block|pumpkin|cocoa|moss|bamboo|sapling|litter|petals|dripleaf|chorus).*')


def hardness() -> dict[str, float]:
    text = (REPO / 'crates/unastar-data/output/blocks.kdl').read_text(encoding='utf-8')
    return {name: float(value) for name, value in re.findall(r'^block "?minecraft:([^\s"]+)"? .*?hardness=(-?[\d.]+)', text, re.M)}


def jobs() -> list[tuple]:
    out = []
    kinds = {name.removeprefix('minecraft:'): facts for name, facts in native.mining().items()}
    only = os.environ.get('ONLY')
    for name, hard in hardness().items():
        if SKIPPED.fullmatch(name) or (only and name not in only.split(',')):
            continue
        # What the wiki's formula expects: only how long to wait, and which breaks to shorten.
        ticks = max(hard, 0) * (100 if kinds.get(name, {}).get('harvest') else 30)
        tools = [kind for kind in kinds.get(name, {}).get('effective', []) if kind not in ('shears',)]
        if os.environ.get('TOOLS') == 'all':
            for kind in ('pickaxe', 'axe', 'shovel', 'hoe', 'sword', 'shears'):
                out.append((name, kind if kind == 'shears' else f'diamond_{kind}', 5, int(ticks / 4.9) + 20))
            continue
        haste = 5 if ticks > 600 else 0
        out.append((name, None, haste, int(ticks / (4.9 if haste else 1)) + 20 if hard >= 0 else 100))
        out += [(name, f'diamond_{kind}', 0, int(ticks) + 20 if hard >= 0 else 100) for kind in tools if kind in ('pickaxe', 'axe', 'shovel', 'hoe')]
        if SOFT.fullmatch(name) or 'sword' in tools:
            out += [(name, tool, 0, int(ticks) + 20) for tool in ('shears', 'diamond_sword')]
    return out


def extras() -> dict:
    lists: list[list] = [[] for _ in range(PLAYERS)]
    load = [0.0] * PLAYERS
    for job in sorted(jobs(), key=lambda job: (-(job[3] if not job[1] else job[3] / 8), job[0])):
        least = load.index(min(load))
        lists[least].append(job)
        load[least] += 12 + (job[3] - 20 if not job[1] else (job[3] - 20) / 8)
    # Blocks of one tool in a row: a tool change costs nothing then.
    lists = [sorted(jobs_, key=lambda job: (job[2], job[1] or '', job[0])) for jobs_ in lists]
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, PLAYERS))], 'shared': {'jobs': lists, 'ticks': int(max(load) * 1.6) + 400}}


if __name__ == '__main__':
    every = extras()['shared']
    print(sum(map(len, every['jobs'])), 'breaks', every['ticks'], 'ticks at most')
