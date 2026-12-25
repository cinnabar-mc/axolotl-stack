"""The `drops_many` group (backlog B3): the drops whose chances 400 samples could not settle. `SAMPLES=100` for a try."""

import os

LEAVES = ('oak spruce birch jungle acacia dark_oak mangrove cherry pale_oak azalea azalea_flowered red_poplar orange_poplar yellow_poplar').split()


def extras() -> dict:
    cases = []
    add = lambda name, block, tool=None, **more: cases.append({'name': name, 'block': block, 'tool': tool, **more})
    for kind in LEAVES:
        block = {'azalea': 'azalea_leaves', 'azalea_flowered': 'azalea_leaves_flowered'}.get(kind, f'{kind}_leaves')
        add(f'{block} by hand', block)
        for fortune in (1, 2, 3):
            add(f'{block}, Fortune {fortune}', block, 'diamond_hoe', fortune=fortune)
    for block, tool in (('gilded_blackstone', 'diamond_pickaxe'), ('gravel', 'diamond_shovel'), ('potatoes ["growth"=7]', 'diamond_hoe'), ('twisting_vines', 'diamond_axe'),
                        ('weeping_vines', 'diamond_axe'), ('wheat ["growth"=7]', 'diamond_hoe'), ('carrots ["growth"=7]', 'diamond_hoe'), ('beetroot ["growth"=7]', 'diamond_hoe'),
                        ('nether_wart ["age"=3]', 'diamond_hoe'), ('short_grass', 'diamond_hoe'), ('fern', 'diamond_hoe'), ('sweet_berry_bush ["growth"=7]', 'diamond_hoe'),
                        ('melon_block', 'diamond_axe'), ('glowstone', 'diamond_pickaxe'), ('sea_lantern', 'diamond_pickaxe'), ('lapis_ore', 'diamond_pickaxe'),
                        ('redstone_ore', 'diamond_pickaxe'), ('coal_ore', 'diamond_pickaxe'), ('diamond_ore', 'diamond_pickaxe'), ('copper_ore', 'diamond_pickaxe'),
                        ('iron_ore', 'diamond_pickaxe'), ('nether_gold_ore', 'diamond_pickaxe'), ('quartz_ore', 'diamond_pickaxe'), ('amethyst_cluster', 'diamond_pickaxe'),
                        ('torchflower_crop ["growth"=1]', 'diamond_hoe'), ('pitcher_crop ["growth"=4]', 'diamond_hoe')):
        name = block.split(' ')[0]
        floor = {'nether_wart': 'soul_sand', 'twisting_vines': 'netherrack', 'weeping_vines': 'netherrack', 'short_grass': 'grass_block', 'fern': 'grass_block', 'sweet_berry_bush': 'grass_block',
                 }.get(name, 'farmland' if tool.endswith('hoe') else 'stone')
        more = [[[0, 1, 0], 'netherrack']] if name == 'weeping_vines' else []
        for fortune in (0, 1, 2, 3):
            add(f'{block}, Fortune {fortune}', block, tool, fortune=fortune, floor=floor, more=more)
    for plant in ('large_fern', 'tall_grass'):
        for tool in (None, 'shears', 'diamond_hoe'):
            for half, block in (('lower', f'{plant} ["upper_block_bit"=false]'), ('upper', f'{plant} ["upper_block_bit"=true]')):
                add(f'{plant}, {half} half, {tool or "hand"}', block, tool, floor='grass_block')
    for tool in (None, 'diamond_pickaxe', 'diamond_axe', 'diamond_shovel', 'diamond_hoe', 'diamond_sword', 'shears'):
        add(f'decorated_pot, {tool or "hand"}', 'decorated_pot', tool)
        for half in ('false', 'true'):
            add(f'small_dripleaf_block, {"upper" if half == "true" else "lower"} half, {tool or "hand"}', f'small_dripleaf_block ["upper_block_bit"={half}]', tool, floor='clay')
    return {'players': ['BDSSweep'], 'shared': {'cases': cases, 'samples': int(os.environ.get('SAMPLES', '10000'))}}


if __name__ == '__main__':
    every = extras()['shared']
    print(len(every['cases']), 'cases', len({c['name'] for c in every['cases']}))
