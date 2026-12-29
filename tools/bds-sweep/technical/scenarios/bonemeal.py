"""The `bonemeal` group (backlog B5): `TRIES` clicks a plant (160), `ONLY=TEXT` the plants with TEXT in the name."""

import os

SAPLINGS = 'oak spruce birch jungle acacia dark_oak cherry pale_oak poplar'.split()


def plants() -> list[dict]:
    out = []

    def add(name: str, block: str | None = None, floor: str = 'grass_block', **more) -> None:
        out.append({'name': name, 'floor': floor, 'blocks': more.pop('blocks', [[[0, 0, 0], block or name]]), **more})

    farmland = 'farmland ["moisturized_amount"=7]'
    for crop in ('wheat', 'carrots', 'potatoes', 'beetroot', 'melon_stem', 'pumpkin_stem', 'torchflower_crop', 'pitcher_crop'):
        add(crop, floor=farmland)
    for kind in SAPLINGS:
        add(f'{kind}_sapling, young', f'{kind}_sapling ["age_bit"=false]', big=True)
        add(f'{kind}_sapling, ready', f'{kind}_sapling ["age_bit"=true]', big=True)
    square = lambda block: [[[x, 0, z], block] for x in (0, 1) for z in (0, 1)]
    for kind in ('spruce', 'jungle', 'dark_oak', 'pale_oak'):
        add(f'four {kind}_sapling, ready', blocks=square(f'{kind}_sapling ["age_bit"=true]'), big=True)
    for bush in ('azalea', 'flowering_azalea', 'mangrove_propagule'):
        add(bush, big=True)
    add('mangrove_leaves', blocks=[[[0, 1, 0], 'mangrove_leaves ["persistent_bit"=true]']], click=[0, 1, 0], face=2)
    for mushroom in ('brown_mushroom', 'red_mushroom'):
        add(mushroom, floor='mycelium', big=True)
    for fungus, floor in (('crimson_fungus', 'crimson_nylium'), ('warped_fungus', 'warped_nylium')):
        add(fungus, floor=floor, big=True)
        add(f'{fungus} on the other nylium', fungus, 'warped_nylium' if floor[0] == 'c' else 'crimson_nylium', big=True)
    for floor in ('crimson_nylium', 'warped_nylium', 'netherrack', 'grass_block', 'moss_block', 'pale_moss_block'):
        add(floor, floor=floor, blocks=[], click=[0, -1, 0], big=True)
    add('netherrack beside nylium', floor='netherrack', blocks=[[[1, -1, 0], 'crimson_nylium']], click=[0, -1, 0])
    add('nether_wart', floor='soul_sand')
    add('sweet_berry_bush')
    add('cocoa', floor='stone', blocks=[[[0, 0, 1], 'jungle_log'], [[0, 0, 0], 'cocoa ["direction"=0,"age"=0]']], face=2)
    add('bamboo', 'bamboo')
    add('bamboo_sapling')
    add('sugar_cane', floor='grass_block', blocks=[[[1, -1, 0], 'water'], [[0, 0, 0], 'reeds']])
    add('cactus', floor='sand')
    add('twisting_vines', floor='netherrack')
    hang = lambda *blocks: [[[0, 6, 0], 'stone'], *([[0, 5 - n, 0], block] for n, block in enumerate(blocks))]
    add('weeping_vines', floor='stone', blocks=hang('weeping_vines'), click=[0, 5, 0], face=2)
    add('cave_vines', floor='stone', blocks=hang('cave_vines'), click=[0, 5, 0], face=2)
    add('pale_hanging_moss', floor='stone', blocks=hang('pale_hanging_moss'), click=[0, 5, 0], face=2)
    add('glow_lichen', floor='stone', blocks=[[[0, 0, 0], 'glow_lichen ["multi_face_direction_bits"=1]']])
    add('small_dripleaf_block', floor='clay', blocks=[[[0, 0, 0], 'small_dripleaf_block ["upper_block_bit"=false]'], [[0, 1, 0], 'small_dripleaf_block ["upper_block_bit"=true]']])
    add('big_dripleaf', floor='clay')
    # Walls, so that the water stays.
    pool = [[[x, y, z], 'glass' if x in (-3, 3) or z in (-2, 4) else 'water'] for y in range(4) for x in range(-3, 4) for z in range(-2, 5)]
    add('kelp', floor='dirt', blocks=[*pool, [[0, 0, 0], 'kelp']])
    add('seagrass', floor='dirt', blocks=[*pool, [[0, 0, 0], 'seagrass']])
    add('sea_pickle', floor='tube_coral_block', blocks=[*pool, [[0, 0, 0], 'sea_pickle ["dead_bit"=false]']])
    for plant in ('short_grass', 'fern', 'short_dry_grass', 'pink_petals', 'wildflowers', 'rose_bush', 'sunflower', 'firefly_bush', 'bush', 'dandelion', 'closed_eyeblossom', 'leaf_litter'):
        add(plant)
    return out


def extras() -> dict:
    only = os.environ.get('ONLY', '')
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'plants': [plant for plant in plants() if only in plant['name']], 'tries': int(os.environ.get('TRIES', '160'))}}


if __name__ == '__main__':
    print(len(plants()), 'plants')
