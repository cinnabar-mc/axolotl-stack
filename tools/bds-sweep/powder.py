"""Concrete powder and water, for the `scenarios` job on the liquid layout
(`liquids.LAYOUT`: cells 18 blocks apart, chat markers on every tick, so
`summarize.py liquids` keeps the packets of each tick with the trace).

Every question is asked of a still source (BDS leaves a liquid set by a
command or by Endstone still until a neighbour changes), so the powder's own
arrival is the only thing that happens; `dry` and lava cells are the control.

- `liquids_powder_place`: powder set with a block update, or by `/setblock`,
  with water on one of its six sides, above a waterlogged block, beside a
  waterlogged fence or slab, beside flowing water, and in the water's own
  cell (a source in a one-block hole, a flowing cell).
- `liquids_powder_click`: the same by the scripted player's click.
- `liquids_powder_land`: powder let fall four blocks: onto dry ground, beside
  water, into water one to three deep, past water, onto a waterlogged slab.
- `liquids_powder_flow`: water that comes to powder already there: from the
  side, from above, by bucket, into a fence beside it.
- `liquids_powder_sealed`: a waterlogged fence or slab beside, above or below
  the powder with stone round it, so its water cannot flow out and reach the
  powder another way (which it does, 11 ticks later, in the open cells).
- `liquids_powder_sink`: powder falling through water one to five deep, in a
  shaft one block wide and in a pool, from one to eight blocks up: the cell
  it stops in and as what.
"""

from __future__ import annotations

from liquids import AIR, HERE, LAVA, STONE, at, build, click, item, set_, source, start, timeline

POWDER = 'minecraft:red_concrete_powder'
FENCE = ('minecraft:oak_fence', {})
TOP_SLAB = ('minecraft:oak_slab', {'minecraft:vertical_half': 'top'})
LOW_SLAB = ('minecraft:oak_slab', {'minecraft:vertical_half': 'bottom'})
SIDES = {'west': at(-1), 'east': at(1), 'north': at(0, 0, -1), 'south': at(0, 0, 1)}
T = 4
REPEATS = 3


def around(top: int = 2, low: int = -1) -> list[list[int]]:
    """The cell's column and the ring around it, from `low` to `top`."""
    return [at(x, y, z) for y in range(low, top + 1) for x, z in ((0, 0), (-1, 0), (1, 0), (0, -1), (0, 1))]


def walls(*open_sides: str) -> list:
    """Stone on every side of the origin but `open_sides`."""
    return [(offset, STONE, {}) for name, offset in SIDES.items() if name not in open_sides]


def logged(offset, block: tuple) -> list:
    """Water in `block`'s own cell: `/setblock` into a still source keeps it."""
    return [build([(offset, *source())]), ['setblock', offset, block[0], block[1], 'replace']]


# name: the steps that lay the cell out; the powder comes to the origin.
def scenes() -> dict[str, list]:
    out = {'dry': [], 'lava_east': [build([(at(1), *source(LAVA))])], 'above': [build([(at(0, 1), *source())])],
           'below': [build([(at(0, -1), *source())])]}
    out |= {name: [build([(offset, *source())])] for name, offset in SIDES.items()}
    out |= {'corner': [build([(at(1, 0, 1), *source())])], 'above_corner': [build([(at(1, 1), *source())])],
            'fence_east': logged(at(1), FENCE), 'slab_east': logged(at(1), LOW_SLAB),
            'dry_fence_east': [build([(at(1), *FENCE)])], 'slab_below': logged(at(0, -1), TOP_SLAB),
            'slab_above': logged(at(0, 1), LOW_SLAB),
            'flowing_east': [build([(at(1), *source(depth=3))])],
            'in_source': [build([*walls(), (HERE, *source())])],
            'in_flowing': [build([*walls(), (HERE, *source(depth=3))])],
            'in_source_open': [build([(HERE, *source())])]}
    return out


def liquids_powder_place() -> list[dict]:
    fam = 'liquids_powder_place'
    items = []
    for n in range(REPEATS):
        for name, scene in scenes().items():
            events = {'set': set_(HERE, POWDER), 'setblock': ['setblock', HERE, POWDER, {}, 'replace']}
            for way, event in events.items():
                items.append(item(fam, (name, way, n), scene + [['wait', 4], timeline(24, [[T, event]], around())]))
    return items


def liquids_powder_click() -> list[dict]:
    """The player stands three blocks south and clicks the top of the floor
    (the bottom of the pit for `in_source`): the powder comes to the origin,
    replacing the liquid there."""
    fam = 'liquids_powder_click'
    items = []
    for n in range(REPEATS):
        for name in ('dry', 'east', 'above', 'in_source_open', 'fence_east', 'corner'):
            prefix, event = click(at(0, -1), 1, POWDER, at(0, 0, 3))
            items.append(item(fam, (name, n), scenes()[name] + prefix + [timeline(30, [[T, event[1]]], around())]))
    return items


def liquids_powder_land() -> list[dict]:
    """The powder is set four blocks up over air with a block update, falls
    and lands in the column's lowest free cell."""
    fam = 'liquids_powder_land'
    pit = [(at(0, -1), AIR, {}), (at(0, -2), AIR, {})]
    deep = [build(pit + [(HERE, *source()), (at(0, -1), *source()), (at(0, -2), *source()), *walls()])]
    grounds = {name: scenes()[name] for name in ('dry', 'east', 'corner', 'lava_east', 'fence_east', 'slab_below',
                                                 'in_source', 'in_flowing')}
    grounds |= {'deep_3': deep, 'past_side': [build([(at(1, 2), *source()), (at(1, 1), STONE, {})])]}
    items = []
    for n in range(REPEATS):
        for name, scene in grounds.items():
            items.append(item(fam, (name, n), scene + [
                ['wait', 4], timeline(50, [[T, set_(at(0, 4), POWDER)]], around(4, -2))]))
    return items


def liquids_powder_flow() -> list[dict]:
    fam = 'liquids_powder_flow'
    items = []
    powder = build([(HERE, POWDER, {})])
    for n in range(REPEATS):
        # A source two blocks off, woken: its water reaches the side.
        items.append(item(fam, ('from_side', n), [powder, timeline(40, [[T, start(at(2))]], around() + [at(2)])]))
        items.append(item(fam, ('lava_from_side', n), [powder, timeline(80, [[T, start(at(2), LAVA)]],
                                                                        around() + [at(2)])]))
        # A source two blocks up, over the powder: the fall ends on it.
        items.append(item(fam, ('from_above', n), [powder, timeline(40, [[T, start(at(0, 3))]], around(3))]))
        # A still source set beside it, with and without a block update.
        items.append(item(fam, ('source_set', n), [powder, timeline(24, [[T, set_(at(1), *source())]], around())]))
        items.append(item(fam, ('source_set_quiet', n), [
            powder, timeline(24, [[T, set_(at(1), *source(), physics=False)]], around())]))
        items.append(item(fam, ('source_setblock', n), [
            powder, timeline(24, [[T, ['setblock', at(1), 'minecraft:water', {}, 'replace']]], around())]))
        # Any other block update beside powder that already touches water.
        items.append(item(fam, ('quiet_then_update', n), [
            build([(HERE, POWDER, {}), (at(1), *source())]),
            timeline(24, [[T, set_(at(-1), STONE)]], around())]))
        # A bucket emptied into a fence beside the powder.
        prefix, event = click(at(1), 1, 'minecraft:water_bucket', at(1, 0, 3))
        items.append(item(fam, ('bucket_in_fence', n), [build([(HERE, POWDER, {}), (at(1), *FENCE)])] + prefix
                          + [timeline(40, [[T, event[1]]], around())]))
    return items


def shell(*cells) -> list:
    """Stone round every cell of `cells` (but those cells and the origin)."""
    kept = [tuple(c) for c in cells] + [(0, 0, 0)]
    out = []
    for x, y, z in cells:
        for dx, dy, dz in ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)):
            spot = (x + dx, y + dy, z + dz)
            if spot not in kept and list(spot) not in [o[0] for o in out]:
                out.append((list(spot), STONE, {}))
    return out


def liquids_powder_sealed() -> list[dict]:
    fam = 'liquids_powder_sealed'
    cells = {'fence_east': (at(1), FENCE), 'slab_east': (at(1), LOW_SLAB), 'slab_above': (at(0, 1), LOW_SLAB),
             'top_slab_above': (at(0, 1), TOP_SLAB), 'fence_above': (at(0, 1), FENCE), 'slab_below': (at(0, -1), TOP_SLAB)}
    items = []
    for n in range(REPEATS):
        for name, (spot, block) in cells.items():
            watch = around()
            items.append(item(fam, (name, 'powder_last', n), [build(shell(spot))] + logged(spot, block) + [
                ['wait', 4], timeline(60, [[T, set_(HERE, POWDER)]], watch)]))
            items.append(item(fam, (name, 'then_update', n), [build(shell(spot))] + logged(spot, block) + [
                ['set', HERE, POWDER, {}, True], ['wait', 20], timeline(60, [[T, set_(at(-1), STONE)]], watch)]))
        # The control: the same shell round a plain source.
        items.append(item(fam, ('source_east', 'powder_last', n), [build(shell(at(1)) + [(at(1), *source())]),
                                                                    ['wait', 4], ['wait', 4],
                                                                    timeline(60, [[T, set_(HERE, POWDER)]], around())]))
    return items


def liquids_powder_sink() -> list[dict]:
    """The floor stays at y=-1; the water stands `depth` deep on it, in a
    stone shaft (`shaft`) or in the middle of a 5 x 5 pool; the powder starts
    `height` blocks over the surface."""
    fam = 'liquids_powder_sink'
    items = []
    for n in range(REPEATS):
        for shape in ('shaft', 'pool'):
            for depth, height in ((1, 1), (1, 3), (2, 1), (2, 3), (3, 1), (3, 2), (3, 3), (5, 1), (5, 3), (1, 8), (3, 8)):
                r = 0 if shape == 'shaft' else 2
                low, high = at(-r - 1, 0, -r - 1), at(r + 1, depth - 1, r + 1)
                scene = [['fill', low, high, STONE],
                         ['fill', at(-r, 0, -r), at(r, depth - 1, r), 'minecraft:water'], ['wait', 6]]
                watch = [at(0, y) for y in range(0, depth + height + 1)]
                events = [[T, set_(at(0, depth + height - 1), POWDER)]]
                items.append(item(fam, (shape, depth, height, n), scene + [timeline(60, events, watch)]))
    return items


FAMILIES = {'liquids_powder_sealed': liquids_powder_sealed, 'liquids_powder_sink': liquids_powder_sink,
            'liquids_powder_place': liquids_powder_place, 'liquids_powder_click': liquids_powder_click,
            'liquids_powder_land': liquids_powder_land, 'liquids_powder_flow': liquids_powder_flow}
