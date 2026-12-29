"""The `garden` group (backlog B5): `GARDEN=noon`, `midnight` (no light but the sky's) or `lamps` (midnight, a light of 9 or 8
on each plot). `ONLY=TEXT` plays the plants with TEXT in the name, `TICKS` how long (2,000)."""

import os

DENSE = [[x, z] for x in range(0, 16, 2) for z in range(0, 16, 2)]
APART = [[x, z] for x in (2, 6, 10, 14) for z in (2, 6, 10, 14)]
WIDE = [[x, z] for x in (3, 12) for z in (3, 12)]
WATER = [[x, -1, z] for x in (3, 11) for z in (3, 11)]
SAPLINGS = ('oak spruce birch jungle acacia cherry').split()


def plants() -> list[dict]:
    out = []

    def add(name: str, block: str, floor: str, plots=DENSE, room=0, **more) -> None:
        plots = [plot for plot in plots if [plot[0], -1, plot[1]] not in more.get('water', [])]
        out.append({'name': name, 'plant': block.split(' ')[0], 'floor': floor, 'plots': plots, 'room': room, 'blocks': more.pop('blocks', [[[0, 0, 0], block]]), **more})

    for crop in ('wheat', 'carrots', 'potatoes', 'beetroot', 'torchflower_crop', 'melon_stem', 'pumpkin_stem'):
        add(crop, crop, 'farmland ["moisturized_amount"=7]', water=WATER, ends=['growth=7'])
    add('pitcher_crop', 'pitcher_crop', 'farmland ["moisturized_amount"=7]', water=WATER, room=0, ends=['growth=4'])
    # One tree must not take the next one's plot along when it is cleared away: apart by more than its room.
    for kind in SAPLINGS:
        add(f'{kind}_sapling', f'{kind}_sapling', 'grass_block', APART if kind in ('oak', 'birch') else WIDE, room=3 if kind in ('oak', 'birch') else 4)
    add('mangrove_propagule', 'mangrove_propagule', 'grass_block', [[7, 7]], room=7)
    add('nether_wart', 'nether_wart', 'soul_sand', ends=['age=3'])
    add('sweet_berry_bush', 'sweet_berry_bush', 'grass_block', ends=['growth=3'])
    add('cactus', 'cactus', 'sand', room=0, ends=['age=15'])
    add('cocoa', 'cocoa ["direction"=1,"age"=0]', 'stone', blocks=[[[-1, 0, 0], 'jungle_log'], [[0, 0, 0], 'cocoa ["direction"=1,"age"=0]']],
        plots=[[x, z] for x in range(1, 16, 2) for z in range(0, 16, 2)], ends=['age=2'])
    # The tip is what grows: the cell above or below it is read.
    add('twisting_vines', 'twisting_vines ["twisting_vines_age"=0]', 'netherrack', at=1, base=0, blocks=[[[0, 0, 0], 'twisting_vines ["twisting_vines_age"=0]'], [[0, 1, 0], 'air']])
    add('kelp', 'kelp ["kelp_age"=0]', 'dirt', at=1, base=0, tank=True, plots=[[x, z] for x in range(2, 14, 2) for z in range(2, 14, 2)], blocks=[[[0, 0, 0], 'kelp ["kelp_age"=0]'], [[0, 1, 0], 'water']])
    for vine, age in (('weeping_vines', 'weeping_vines_age'), ('cave_vines', 'growing_plant_age')):
        add(vine, f'{vine} ["{age}"=0]', 'stone', at=2, base=3, blocks=[[[0, 4, 0], 'stone'], [[0, 3, 0], f'{vine} ["{age}"=0]'], [[0, 2, 0], 'air']])
    add('bamboo_sapling', 'bamboo_sapling', 'grass_block', room=0)
    add('sugar_cane', 'reeds ["age"=0]', 'grass_block', plots=[[x, z] for x in range(0, 16, 2) for z in range(16)], water=[[x, -1, z] for x in range(1, 16, 2) for z in range(16)], ends=['age=15'])
    add('lit_redstone_ore', 'lit_redstone_ore', 'stone', plots=[[x, z] for x in range(16) for z in range(16)])
    add('crimson_nylium', 'crimson_nylium', 'stone', plots=[[x, z] for x in range(16) for z in range(16)], blocks=[[[0, 0, 0], 'crimson_nylium'], [[0, 1, 0], 'stone']])
    # Four sides, a top and a bottom to grow on.
    for n, bud in enumerate(('budding_amethyst', 'small_amethyst_bud', 'medium_amethyst_bud', 'large_amethyst_bud')):
        add(f'amethyst {n}', 'air' if n == 0 else bud, 'stone', plots=[[x, z] for x in range(1, 16, 3) for z in range(1, 16, 3)], at=2,
            blocks=[[[0, 1, 0], 'budding_amethyst'], [[0, 2, 0], 'air' if n == 0 else f'{bud} ["minecraft:block_face"="up"]']])
    return out


def extras() -> dict:
    only = os.environ.get('ONLY', '').split(',')
    chunks = [plant for plant in plants() if any(text in plant['name'] for text in only)]
    time = os.environ.get('GARDEN', 'noon')
    return {'shared': {'chunks': chunks, 'columns': 6, 'ticks': int(os.environ.get('TICKS', '2000')), 'speed': 100, 'time': 'midnight' if time == 'midnight' else 'noon'}}


if __name__ == '__main__':
    every = plants()
    print(len(every), 'plants', sum(len(plant['plots']) for plant in every), 'plots')
