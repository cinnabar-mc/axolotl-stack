// For the raid lane: a ravager among plants and leaves: which go, what they drop, and how far from its box they are. It
// stands still (Slowness), then is pushed along. `GRIEF=off` plays the same without mobGriefing.
import { shared } from './shared.js';

export const options = { spacing: 10, columns: 16, settle: 20, first: [8, 8], time: 'midnight', rules: [`mobgriefing ${shared.grief}`] };
export const scenarios = {};
const GROUND = { wheat: 'farmland', carrots: 'farmland', potatoes: 'farmland', beetroot: 'farmland', melon_stem: 'farmland', pumpkin_stem: 'farmland', torchflower_crop: 'farmland', pitcher_crop: 'farmland',
  cactus: 'sand', waterlily: 'water', bamboo_sapling: 'dirt', cactus_flower: 'cactus', reeds: 'grass_block', nether_wart: 'soul_sand', chorus_plant: 'end_stone', chorus_flower: 'end_stone', crimson_fungus: 'crimson_nylium', warped_fungus: 'warped_nylium', crimson_roots: 'crimson_nylium' };
const RING = [];
for (let x = -3; x <= 3; x++) for (let z = -3; z <= 3; z++) if (Math.max(Math.abs(x), Math.abs(z)) > 1) RING.push([x, z]);
const add = (name, block, { offset = [0.5, 0.5], push, high = 0, one = 'ravager', roof, floor, stage } = {}) => {
  const short = block.split(' ')[0];
  scenarios[name] = {
    ticks: 80,
    build(c) {
      c.fill([-3, -1, -3], [3, -1, 3], floor ?? GROUND[short] ?? 'grass_block');
      if (stage) c.fill([-1, 0, -1], [1, 0, 1], stage);
    },
    at: {
      2(c) {
        c.one = c.dimension.spawnEntity(`minecraft:${one}`, c.at([offset[0], roof ?? 0, offset[1]]));
        c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
      },
      10(c) {
        if (roof) c.fill([-3, 3, -3], [3, 3, 3], block);
        for (const [x, z] of RING) for (let y = 0; y <= high; y++) c.run(`setblock ${c.text([x, y, z])} ${block}`, false);
        c.stood = RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] === short).length;
        c.note('stood', c.stood);
        c.note('box', [c.one.location.x - c.origin.x, c.one.location.z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3));
      },
      40: (c) => push && c.one.applyKnockback({ x: push, z: 0 }, 0),
      78(c) {
        if (roof !== undefined || floor) c.note('gone above and below', [3, -1].map((y) => [-1, 0, 1].flatMap((x) => [-1, 0, 1].filter((z) => c.describe([x, y, z]).split('[')[0] !== short)).length));
        c.note('gone', RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] !== short).map((at) => at.join(' ')));
        c.note('dropped', c.entities([[-4, -1, -4], [4, 4, 4]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort());
        c.note('at', [c.one.location.x - c.origin.x, c.one.location.z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3));
        c.entities([[-4, -1, -4], [4, 4, 4]]).forEach((e) => e.remove());
      },
    },
    each(c, t) {
      if (t < 10 || t > 77) return;
      c.change('left', RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] === short).length);
    },
  };
};
const BLOCKS = ['oak_leaves', 'spruce_leaves', 'birch_leaves', 'jungle_leaves', 'acacia_leaves', 'dark_oak_leaves', 'cherry_leaves', 'azalea_leaves', 'azalea_leaves_flowered', 'mangrove_leaves', 'pale_oak_leaves', 'wheat ["growth"=7]', 'wheat ["growth"=0]', 'carrots',
  'potatoes', 'beetroot', 'melon_stem', 'pumpkin_stem', 'torchflower_crop', 'pitcher_crop', 'poppy', 'dandelion', 'blue_orchid', 'allium', 'azure_bluet', 'red_tulip', 'oxeye_daisy', 'cornflower', 'lily_of_the_valley', 'wither_rose', 'torchflower', 'open_eyeblossom', 'red_mushroom', 'brown_mushroom',
  'short_grass', 'fern', 'deadbush', 'tall_grass', 'large_fern', 'sunflower', 'lilac', 'rose_bush', 'peony', 'pitcher_plant', 'oak_sapling', 'spruce_sapling', 'cherry_sapling', 'mangrove_propagule', 'azalea', 'flowering_azalea', 'sweet_berry_bush', 'cave_vines', 'snow_layer', 'pumpkin', 'carved_pumpkin',
  'lit_pumpkin', 'melon_block', 'cactus', 'reeds', 'bamboo', 'bamboo_sapling', 'turtle_egg', 'nether_wart', 'crimson_fungus', 'warped_fungus', 'crimson_roots', 'warped_roots', 'nether_sprouts', 'chorus_plant', 'chorus_flower', 'bush', 'firefly_bush', 'pink_petals', 'wildflowers', 'leaf_litter', 'short_dry_grass',
  'tall_dry_grass', 'web', 'white_carpet', 'torch', 'red_mushroom_block', 'big_dripleaf', 'small_dripleaf_block', 'moss_carpet', 'vine ["vine_direction_bits"=15]', 'glow_lichen ["multi_face_direction_bits"=1]', 'waterlily', 'hanging_roots', 'glass', 'hay_block', 'white_wool', 'cactus_flower'];
// Its box is 1.95 wide: with its middle here the side is so far from the blocks in the east.
const beside = (gap) => [2 - 0.975 - gap, 0.5];
for (const block of BLOCKS) add(`${block}, touched`, block, { offset: beside(0.02) });
// The same with its box 0.4 inside their cells: a stem or a flower is narrower than its cell.
for (const block of BLOCKS) add(`${block}, stood in`, block, { offset: beside(-0.4) });
for (const block of ['bamboo', 'cherry_sapling', 'tall_grass', 'large_fern', 'rose_bush', 'pitcher_plant', 'nether_wart', 'wither_rose']) add(`${block}, stood deep in`, block, { offset: beside(-0.9) });
for (const gap of [0, 0.05, 0.06, 0.07, 0.08, 0.09, 0.1, 0.11, 0.15, 0.2, 0.3]) add(`oak_leaves ${gap} from its side`, 'oak_leaves', { offset: beside(gap) });
// Above its head (2.2 high) and under its feet.
for (const [gap, stage] of [[0.05, 'enchanting_table'], [0.3, 'smooth_stone_slab'], [-0.075, 'soul_sand']]) add(`oak_leaves ${gap} over its head`, 'oak_leaves', { roof: 1, stage });
add('oak_leaves under its feet', 'oak_leaves', { floor: 'oak_leaves' });
for (const block of ['oak_leaves', 'wheat ["growth"=7]', 'poppy', 'short_grass']) add(`${block}, pushed along`, block, { push: 2 });
for (const one of ['cow', 'hoglin', 'iron_golem', 'ender_dragon'].slice(0, 3)) add(`oak_leaves around a ${one}`, 'oak_leaves', { one, offset: [1.4, 0.5] });
