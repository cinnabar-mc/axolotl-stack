"""The `situations` group (backlog B2): block items on every kind of support, and beside, in and on other blocks.
`SITUATIONS=holders` clicks the tops, `hangers` the undersides and sides of the supports, `scenes` plays the single
scenes, `dark` the ones that care for light, in a closed hall, `facing` the blocks that may face up and down, from near and far."""

import os

# On top of what.
FLOORS = {
    **{name: name for name in (
        'stone grass_block dirt coarse_dirt podzol mycelium dirt_with_roots moss_block pale_moss_block mud muddy_mangrove_roots clay farmland '
        'grass_path sand red_sand gravel soul_sand soul_soil netherrack crimson_nylium warped_nylium end_stone magma snow ice packed_ice '
        'glass oak_leaves honey_block slime hopper oak_fence cobblestone_wall scaffolding oak_log bamboo_block sulfur potent_sulfur '
        'enchanting_table chest cauldron iron_bars glowstone piston redstone_block calcite').split()},
    'slab, lower': 'smooth_stone_slab ["minecraft:vertical_half"="bottom"]', 'slab, upper': 'smooth_stone_slab ["minecraft:vertical_half"="top"]',
    'stairs': 'stone_stairs ["upside_down_bit"=false]', 'stairs, upside down': 'stone_stairs ["upside_down_bit"=true]',
    'trapdoor, upper': 'trapdoor ["upside_down_bit"=true,"open_bit"=false]', 'carpet': 'white_carpet', 'snow layer': 'snow_layer',
    'piston, down': 'piston ["facing_direction"=0]',
}
# Under water, on top of what.
WET = ['stone', 'sand', 'dirt', 'gravel', 'clay', 'magma', 'soul_sand', 'glass', 'tube_coral_block', 'dead_tube_coral_block', 'oak_leaves', 'mud', 'farmland',
       'slab, lower', 'slab, upper', 'hopper']
# Under and beside what.
SIDES = ['stone', 'glass', 'oak_leaves', 'mud', 'soul_sand', 'honey_block', 'slime', 'hopper', 'oak_fence', 'cobblestone_wall', 'scaffolding', 'iron_bars',
         'chest', 'farmland', 'magma', 'ice', 'grass_block', 'moss_block', 'oak_log', 'jungle_log', 'jungle_wood', 'stripped_jungle_log', 'glowstone', 'piston',
         'slab, lower', 'slab, upper', 'stairs', 'stairs, upside down', 'trapdoor, upper', 'snow layer', 'iron_chain', 'cauldron', 'netherrack',
         'end_stone', 'sulfur', 'potent_sulfur', 'dirt_with_roots', 'clay', 'enchanting_table', 'end_rod']
GROWING = ('oak_sapling mangrove_propagule short_grass fern tall_grass large_fern short_dry_grass tall_dry_grass deadbush bush firefly_bush azalea dandelion '
           'wither_rose torchflower sunflower pink_petals wildflowers leaf_litter sweet_berries bamboo cactus cactus_flower sugar_cane wheat_seeds potato '
           'torchflower_seeds pitcher_pod nether_wart brown_mushroom crimson_fungus warped_fungus crimson_roots nether_sprouts twisting_vines chorus_plant '
           'chorus_flower big_dripleaf small_dripleaf_block moss_carpet pale_moss_carpet frog_spawn turtle_egg sniffer_egg').split()
SET_DOWN = ('pointed_dripstone sulfur_spike torch redstone_torch lever stone_button lantern bell rail golden_rail redstone repeater comparator '
            'stone_pressure_plate wooden_door oak_sign oak_hanging_sign banner white_carpet snow_layer candle cake flower_pot scaffolding tripwire_hook string '
            'ladder glow_lichen sculk_vein resin_clump vine hanging_roots spore_blossom end_rod skull bed dried_ghast').split()
AQUATIC = 'kelp seagrass sea_pickle tube_coral dead_tube_coral tube_coral_fan waterlily small_dripleaf_block big_dripleaf turtle_egg frog_spawn oak_fence torch redstone sugar_cane'.split()
HANGING = ('pointed_dripstone sulfur_spike torch lever stone_button lantern bell oak_hanging_sign oak_sign banner tripwire_hook ladder glow_lichen sculk_vein '
           'resin_clump vine hanging_roots spore_blossom weeping_vines glow_berries pale_hanging_moss cocoa_beans tube_coral_fan shelf_mushroom end_rod skull '
           'iron_chain amethyst_cluster scaffolding trapdoor').split()

HERE = [0, 0, 3]


def trial(name: str, item: str, blocks: list, on: list, face: int, **more) -> dict:
    return {'name': name, 'item': item, 'set': [[*at, block] for at, block in blocks], 'on': on, 'face': face, 'pitch': 30, **more}


def holders() -> list[dict]:
    out = [trial(f'{item} on {name}', item, [(HERE, block)], HERE, 1) for item in GROWING + SET_DOWN for name, block in FLOORS.items()]
    return out + [trial(f'{item} in water on {name}', item, [(HERE, FLOORS.get(name, name)), ([0, 1, 3], 'water')], HERE, 1) for item in AQUATIC for name in WET]


def hangers() -> list[dict]:
    under, wall = [0, 2, 3], [0, 1, 4]
    return [t for item in HANGING for name in SIDES for block in [FLOORS.get(name, name)] for t in (
        trial(f'{item} under {name}', item, [(under, block)], under, 0, pitch=-30),
        trial(f'{item} beside {name}', item, [(wall, block)], wall, 2, pitch=0))]


def dark() -> list[dict]:
    out = []
    for item in ('brown_mushroom', 'red_mushroom', 'oak_sapling', 'wheat_seeds', 'short_grass', 'dandelion', 'nether_wart', 'crimson_fungus'):
        for level in (0, 7, 8, 9, 12, 13, 14, 15):
            for floor in ('stone', 'grass_block', 'farmland', 'podzol', 'mycelium', 'soul_sand'):
                # The cell over the floor gets one less than the light over it.
                light = [([0, 2, 3], f'light_block_{level + 1}')] if 0 < level < 15 else [([0, 1, 4], 'glowstone'), ([0, 2, 3], 'light_block_15')] if level else []
                out.append(trial(f'{item} on {floor}, light {level}', item, [(HERE, floor), *light], HERE, 1))
    return out


def odd() -> list[dict]:
    """Full blocks that `support_holders.json` says never hold what every block like them holds: slips of its one sweep?"""
    under, wall = [0, 2, 3], [0, 1, 4]
    out = [trial(f'{item} beside {name}', item, [(wall, name)], wall, 2, pitch=0) for item in ('torch', 'dead_brain_coral_fan') for name in (
        'grass_block light_blue_terracotta light_gray_concrete_double_slab light_gray_wool light_gray_concrete granite lime_glazed_terracotta light_gray_terracotta '
        'jigsaw structure_block composter beacon stone').split()]
    out += [trial(f'spore_blossom under {name}', 'spore_blossom', [(under, name)], under, 0, pitch=-30) for name in (
        'brick_double_slab infested_cobblestone lapis_block lime_concrete_double_slab lime_wool lit_redstone_lamp magenta_concrete shroomlight tuff_double_slab '
        'light_gray_terracotta light_gray_concrete jigsaw structure_block stone').split()]
    return out


def facing() -> list[dict]:
    """Which way a block faces by where it stands from the player (feet at 0 0 0, eyes 1.62 up) and the pitch."""
    out = []
    for item in ('piston', 'dispenser', 'barrel', 'observer', 'jigsaw'):
        for x in (0, 1, 2):
            for y in (-1, 0, 1, 2, 3):
                for z in (1, 2, 3):
                    under = [([x, y, z], 'air'), ([x, y - 1, z], 'stone')]
                    out += [trial(f'{item} at {x} {y} {z}, pitch {pitch}', item, under, [x, y - 1, z], 1, pitch=pitch) for pitch in (-85, 0, 85)]
    return out


def scenes() -> list[dict]:
    out = []
    # The player stands at 0 0 0 and looks south, to +z.
    floor = [0, -1, 3]
    n, s, e, w = [0, 0, 2], [0, 0, 4], [1, 0, 3], [-1, 0, 3]
    up = lambda at: [at[0], at[1] + 1, at[2]]
    add = lambda name, item, blocks, on=floor, face=1, **more: out.append(trial(name, item, blocks, on, face, **more))
    # Rails: which neighbours turn a new one, and what it does to them.
    ns, ew = 'rail ["rail_direction"=0]', 'rail ["rail_direction"=1]'
    raised = lambda at, rail: [(at, 'stone'), (up(at), rail)]
    around = {'nothing': [], 'one north': [(n, ns)], 'one east': [(e, ew)], 'one west': [(w, ew)], 'one north that lies across': [(n, ew)], 'one east that lies across': [(e, ns)],
              'north and south': [(n, ns), (s, ns)], 'east and west': [(e, ew), (w, ew)], 'north and east': [(n, ns), (e, ew)], 'north and west': [(n, ns), (w, ew)],
              'south and east': [(s, ns), (e, ew)], 'south and west': [(s, ns), (w, ew)], 'north, south and east': [(n, ns), (s, ns), (e, ew)],
              'east, west and north': [(e, ew), (w, ew), (n, ns)], 'east, west and south': [(e, ew), (w, ew), (s, ns)], 'all four': [(n, ns), (s, ns), (e, ew), (w, ew)],
              'one a block up in the north': raised(n, ns), 'one a block up in the east': raised(e, ew), 'one a block up in the south': raised(s, ns),
              'one a block up in the west': raised(w, ew), 'up in the north and level in the south': [*raised(n, ns), (s, ns)], 'up in the east and west': [*raised(e, ew), *raised(w, ew)]}
    for item in ('rail', 'golden_rail', 'detector_rail', 'activator_rail'):
        for name, blocks in around.items():
            for yaw in ((0, 90) if name in ('nothing', 'all four') else (0,)):
                add(f'{item}, {name}, yaw {yaw}', item, blocks, yaw=yaw)
    add('rail, a redstone torch beside three', 'rail', [(n, ns), (s, ns), (e, ew), ([1, 0, 2], 'redstone_torch')])
    # Two in one block and one more in it.
    for item, state in (('candle', 'candles'), ('sea_pickle', 'cluster_count'), ('pink_petals', 'growth'), ('wildflowers', 'growth'), ('leaf_litter', 'growth'), ('turtle_egg', 'turtle_egg_count')):
        for value in (range(4) if state != 'turtle_egg_count' else ('one_egg', 'two_egg', 'three_egg', 'four_egg')):
            text = f'"{value}"' if isinstance(value, str) else value
            block = f'{item} ["{state}"={text}]' if item != 'sea_pickle' else f'{item} ["{state}"={value},"dead_bit"=true]'
            for sneak in (False, True):
                add(f'{item} on the same with {state} {value}{", sneaking" if sneak else ""}', item, [(HERE, block)], HERE, 1, sneak=sneak)
    for height in range(8):
        add(f'snow layer on one of height {height}', 'snow_layer', [(HERE, f'snow_layer ["height"={height}]')], HERE, 1)
        add(f'stone on a snow layer of height {height}', 'cobblestone', [(HERE, f'snow_layer ["height"={height}]')], HERE, 1)
    # Slabs that meet.
    for half in ('bottom', 'top'):
        slab = f'smooth_stone_slab ["minecraft:vertical_half"="{half}"]'
        for face, name, point in ((1, 'top', None), (0, 'underside', None), (2, 'side, low', [500, 250, 0]), (2, 'side, high', [500, 750, 0])):
            for item in ('smooth_stone_slab', 'cobblestone_slab'):
                add(f'{item} on the {name} of a {half} smooth stone slab', item, [([0, 1, 3], slab)], [0, 1, 3], face, **({'point': point} if point else {}))
        add(f'slab beside a {half} slab, clicking the floor', 'smooth_stone_slab', [(HERE, slab)], [0, -1, 2], 1)
    # What gives way.
    for name in ('water', 'lava', 'short_grass', 'fern', 'tall_grass', 'deadbush', 'vine', 'glow_lichen', 'fire', 'snow_layer', 'seagrass', 'dandelion', 'white_carpet', 'structure_void', 'light_block_15',
                 'crimson_roots', 'nether_sprouts', 'leaf_litter', 'short_dry_grass', 'bush', 'hanging_roots', 'resin_clump', 'sculk_vein', 'red_mushroom', 'torch', 'redstone_wire', 'bubble_column', 'powder_snow', 'web'):
        for item in ('cobblestone', 'oak_fence'):
            add(f'{item} clicked on {name}', item, [([0, -1, 3], 'grass_block'), (HERE, name)], HERE, 1)
    # In water.
    for item in ('cobblestone', 'oak_fence', 'smooth_stone_slab', 'stone_stairs', 'glass', 'oak_leaves', 'wooden_door', 'torch', 'rail', 'redstone', 'chest', 'ladder', 'oak_sign', 'lantern', 'campfire', 'sea_pickle', 'conduit', 'tube_coral', 'tube_coral_block',
                 'pointed_dripstone', 'scaffolding', 'white_carpet', 'candle', 'cobblestone_wall', 'trapdoor', 'iron_chain', 'lightning_rod', 'sculk_sensor', 'decorated_pot', 'hopper', 'white_concrete_powder', 'sponge', 'piston', 'bed', 'stone_button', 'lever'):
        add(f'{item} into water', item, [(HERE, 'water')])
        add(f'{item} into flowing water', item, [(HERE, 'flowing_water ["liquid_depth"=3]')])
    # Pairs.
    for yaw in (0, 90, 180, -90):
        for name, blocks in (('alone', []), ('a chest east', [(e, 'chest ["minecraft:cardinal_direction"="north"]')]), ('a chest west', [(w, 'chest ["minecraft:cardinal_direction"="north"]')]),
                             ('a chest south', [(s, 'chest ["minecraft:cardinal_direction"="west"]')]), ('chests on both sides', [(e, 'chest ["minecraft:cardinal_direction"="north"]'), (w, 'chest ["minecraft:cardinal_direction"="north"]')])):
            for sneak in (False, True):
                add(f'chest, {name}, yaw {yaw}{", sneaking" if sneak else ""}', 'chest', blocks, yaw=yaw, sneak=sneak)
    for sneak in (False, True):
        add(f'chest clicked on the side of a chest{", sneaking" if sneak else ""}', 'chest', [(e, 'chest ["minecraft:cardinal_direction"="north"]')], e, 4, yaw=0, sneak=sneak)
    door = lambda at, hinge: [(at, f'wooden_door ["minecraft:cardinal_direction"="north","door_hinge_bit"={hinge}]'), (up(at), f'wooden_door ["minecraft:cardinal_direction"="north","upper_block_bit"=true,"door_hinge_bit"={hinge}]')]
    for name, blocks in (('alone', []), ('a wall east', [(e, 'stone'), (up(e), 'stone')]), ('a wall west', [(w, 'stone'), (up(w), 'stone')]), ('walls on both sides', [(e, 'stone'), (w, 'stone')]),
                         ('a door east', door(e, 'false')), ('a door west', door(w, 'false')), ('a door west with its hinge right', door(w, 'true')), ('something above', [([0, 1, 3], 'stone')])):
        for yaw in (0, 180):
            add(f'door, {name}, yaw {yaw}', 'wooden_door', blocks, yaw=yaw)
        add(f'door, {name}, clicked to the left', 'wooden_door', blocks, yaw=0, point=[800, 1000, 500])
        add(f'door, {name}, clicked to the right', 'wooden_door', blocks, yaw=0, point=[200, 1000, 500])
    for name, blocks in (('its head cell taken', [(s, 'stone')]), ('no floor under the head', [([0, -1, 4], 'air')]), ('grass in the head cell', [([0, -1, 4], 'grass_block'), (s, 'short_grass')])):
        add(f'bed, {name}', 'bed', blocks)
    for yaw in range(0, 360, 15):
        for item in ('oak_sign', 'banner', 'skull', 'oak_hanging_sign'):
            if item == 'oak_hanging_sign':
                add(f'{item} under a block, sneaking, yaw {yaw}', item, [([0, 2, 3], 'stone')], [0, 2, 3], 0, yaw=yaw - 180, sneak=True)
            else:
                add(f'{item}, yaw {yaw}', item, [], yaw=yaw - 180)
    for tenth in (111, 112, 113, 114, 337, 338):
        add(f'oak_sign, yaw {tenth / 10}', 'oak_sign', [], yaw=tenth / 10)
    # Cactus, chorus, cane, dripleaf, bamboo, kelp and their neighbours.
    for name in ('stone', 'glass', 'torch', 'water', 'lava', 'cactus', 'oak_leaves', 'short_grass', 'white_carpet', 'oak_fence', 'smooth_stone_slab', 'web', 'rail'):
        add(f'cactus beside {name}', 'cactus', [(HERE, 'sand'), ([1, 0, 3], 'sand'), ([1, 1, 3], name)], HERE, 1)
    for name in ('water', 'flowing_water ["liquid_depth"=2]', 'frosted_ice', 'ice', 'lava', 'kelp', 'smooth_stone_slab ["minecraft:vertical_half"="top"]'):
        for ground in ('sand', 'grass_block', 'mud', 'gravel', 'clay'):
            add(f'sugar cane on {ground} beside {name}', 'sugar_cane', [(e, 'stone'), (n, 'stone'), (s, 'stone'), (w, name), (HERE, ground)], HERE, 1)
    for item, below in (('bamboo', 'bamboo'), ('sugar_cane', 'reeds'), ('cactus', 'cactus'), ('twisting_vines', 'twisting_vines'), ('kelp', 'kelp'), ('big_dripleaf', 'big_dripleaf'), ('chorus_flower', 'chorus_plant'), ('cactus_flower', 'cactus'), ('scaffolding', 'scaffolding')):
        ground = {'cactus': 'sand', 'reeds': 'grass_block', 'chorus_plant': 'end_stone', 'twisting_vines': 'netherrack'}.get(below, 'dirt')
        water = [([0, 1, 3], 'water')] if item == 'kelp' else [([1, 0, 3], 'water')] if below == 'reeds' else []
        add(f'{item} clicked on the top of {below}', item, [([0, -1, 3], ground), *water, (HERE, below)], HERE, 1)
        add(f'{item} clicked on the side of {below}', item, [([0, -1, 3], ground), *water, (HERE, below)], HERE, 2)
    for item in ('weeping_vines', 'glow_berries', 'pale_hanging_moss', 'vine', 'glow_lichen', 'sculk_vein'):
        block = {'glow_berries': 'cave_vines'}.get(item, item)
        add(f'{item} clicked under itself', item, [([0, 3, 3], 'stone'), ([0, 2, 3], block)], [0, 2, 3], 0, pitch=-30)
        add(f'{item} clicked on the side of itself', item, [([0, 2, 3], 'stone'), ([0, 1, 3], block)], [0, 1, 3], 2)
    # Spikes that meet.
    for item in ('pointed_dripstone', 'sulfur_spike'):
        for sneak in (False, True):
            tag = ', sneaking' if sneak else ''
            hang = [([0, 3, 3], 'stone'), ([0, 2, 3], f'{item} ["hanging"=true]')]
            add(f'{item} up to a hanging tip two above{tag}', item, hang, sneak=sneak)
            add(f'{item} up to a hanging tip right above{tag}', item, [([0, 2, 3], 'stone'), ([0, 1, 3], f'{item} ["hanging"=true]')], sneak=sneak)
            add(f'{item} on a standing tip{tag}', item, [(HERE, f'{item} ["hanging"=false]')], HERE, 1, sneak=sneak)
            add(f'{item} under a hanging tip{tag}', item, hang, [0, 2, 3], 0, pitch=-30, sneak=sneak)
        for pitch in (-60, -1, 0, 1, 60):
            add(f'{item} between floor and ceiling, clicking a wall, pitch {pitch}', item, [(s, 'stone'), ([0, 1, 3], 'stone')], s, 2, pitch=pitch)
            add(f'{item} over the floor, clicking a wall, pitch {pitch}', item, [(s, 'stone')], s, 2, pitch=pitch)
            add(f'{item} under a ceiling, clicking a wall, pitch {pitch}', item, [([0, 2, 3], 'stone'), ([0, 1, 4], 'stone')], [0, 1, 4], 2, pitch=pitch)
    # A torch whose clicked face cannot hold it.
    for item in ('torch', 'redstone_torch', 'soul_torch', 'copper_torch'):
        for name, blocks in (('nothing else', []), ('a wall east', [([1, 1, 3], 'stone')]), ('walls east and west', [([1, 1, 3], 'stone'), ([-1, 1, 3], 'stone')]), ('a floor', [(HERE, 'stone')])):
            add(f'{item} under a block beside {name}', item, [([0, 2, 3], 'stone'), *blocks], [0, 2, 3], 0, pitch=-30)
        add(f'{item} on the side of a fence over a floor', item, [(s, 'oak_fence')], s, 2)
        add(f'{item} on the side of glass over a floor', item, [(s, 'glass')], s, 2)
    # Scaffolding.
    row = [([x, 0, 3], 'scaffolding') for x in range(0, 3)]
    for pitch in (-60, 0, 60):
        for yaw in (0, 90):
            add(f'scaffolding on scaffolding, pitch {pitch}, yaw {yaw}', 'scaffolding', [(HERE, 'scaffolding')], HERE, 2, pitch=pitch, yaw=yaw)
    # What a click on scaffolding and on a cauldron does with a block in the hand.
    for item in ('scaffolding', 'cobblestone', 'torch'):
        for block in ('scaffolding', 'cauldron'):
            for face, side in ((1, 'top'), (2, 'side')):
                for sneak in (False, True):
                    add(f'{item} clicked on the {side} of {block}{", sneaking" if sneak else ", standing"}', item, [(HERE, block)], HERE, face, sneak=sneak)
    add('scaffolding on the top of scaffolding', 'scaffolding', [(HERE, 'scaffolding')], HERE, 1, pitch=60)
    add('scaffolding beside a wall over nothing', 'scaffolding', [([0, 2, 4], 'stone')], [0, 2, 4], 2, pitch=0)
    # Blocks a survival player may not place, pots, beacons of a kind.
    for item in ('command_block', 'chain_command_block', 'repeating_command_block', 'structure_block', 'jigsaw', 'barrier', 'bedrock', 'light_block_7', 'structure_void', 'end_portal_frame', 'mob_spawner', 'allow', 'deny', 'border_block'):
        add(f'{item} by a survival player', item, [])
    for item in ('dandelion', 'oak_sapling', 'cactus', 'bamboo', 'red_mushroom', 'fern', 'short_grass', 'deadbush', 'azalea', 'flowering_azalea', 'crimson_fungus', 'warped_roots', 'mangrove_propagule', 'torchflower', 'wither_rose', 'sweet_berries', 'cobblestone', 'sunflower',
                 'open_eyeblossom', 'closed_eyeblossom', 'cactus_flower', 'golden_dandelion', 'bush', 'firefly_bush'):
        add(f'{item} into a flower pot', item, [(HERE, 'flower_pot')], HERE, 1)
    for item in ('candle', 'red_candle'):
        add(f'{item} on a cake', item, [(HERE, 'cake')], HERE, 1)
        add(f'{item} on a cake with a bite', item, [(HERE, 'cake ["bite_counter"=1]')], HERE, 1)
    # Blocks that open, clicked with a block in the hand.
    for name in ('chest', 'crafting_table', 'furnace', 'trapdoor', 'fence_gate', 'lever', 'stone_button', 'unpowered_repeater', 'noteblock', 'barrel', 'anvil', 'enchanting_table', 'loom', 'bell', 'jukebox', 'lectern', 'hopper', 'dispenser', 'beacon', 'wooden_door', 'iron_trapdoor',
                 'cake', 'daylight_detector', 'dragon_egg', 'respawn_anchor', 'campfire', 'composter', 'cauldron', 'grindstone', 'stonecutter_block', 'cartography_table', 'smithing_table', 'decorated_pot', 'chiseled_bookshelf', 'crafter', 'vault', 'bed'):
        for sneak in (False, True):
            add(f'cobblestone on {name}{", sneaking" if sneak else ""}', 'cobblestone', [(HERE, name)], HERE, 1, sneak=sneak)
    # Where the player stands.
    add('a block into the player', 'cobblestone', [], [0, -1, 0], 1)
    add('a torch into the player', 'torch', [], [0, -1, 0], 1)
    add('a slab into the player', 'smooth_stone_slab', [], [0, -1, 0], 1)
    add('a pressure plate into the player', 'stone_pressure_plate', [], [0, -1, 0], 1)
    add('a carpet into the player', 'white_carpet', [], [0, -1, 0], 1)
    return out


def extras() -> dict:
    kind = os.environ.get('SITUATIONS', 'scenes')
    trials = {'holders': holders, 'hangers': hangers, 'dark': dark, 'facing': facing, 'odd': odd, 'scenes': scenes}[kind]()
    # `NAMES=FILE` plays the trials named there, one a line.
    if names := os.environ.get('NAMES'):
        wanted = set(open(names, encoding='utf-8').read().splitlines())
        trials = [t for t in trials if t['name'] in wanted]
    part, parts = map(int, os.environ.get('PART', '0/1').split('/'))
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))],
            'shared': {'trials': trials[part::parts], **({'dark': True} if kind == 'dark' else {})}}


if __name__ == '__main__':
    for kind in (holders, hangers, dark, facing, odd, scenes):
        names = [t['name'] for t in kind()]
        print(kind.__name__, len(names), len(set(names)))
