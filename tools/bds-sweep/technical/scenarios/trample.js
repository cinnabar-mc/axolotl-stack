// For the raid lane: a ravager among plants and leaves: which go, what they drop, and how far from its box they are. It
// stands still (Slowness), then is pushed along. `GRIEF=off` plays the same without mobGriefing.
import { shared } from './shared.js';

export const options = { spacing: 10, columns: 12, settle: 20, first: [8, 8], time: 'midnight', rules: [`mobgriefing ${shared.grief}`] };
export const scenarios = {};
const GROUND = { wheat: 'farmland', carrots: 'farmland', potatoes: 'farmland', beetroot: 'farmland', melon_stem: 'farmland', pumpkin_stem: 'farmland', torchflower_crop: 'farmland', pitcher_crop: 'farmland',
  cactus: 'sand', reeds: 'grass_block', nether_wart: 'soul_sand', chorus_plant: 'end_stone', chorus_flower: 'end_stone', crimson_fungus: 'crimson_nylium', warped_fungus: 'warped_nylium', crimson_roots: 'crimson_nylium' };
const RING = [];
for (let x = -3; x <= 3; x++) for (let z = -3; z <= 3; z++) if (Math.max(Math.abs(x), Math.abs(z)) > 1) RING.push([x, z]);
const add = (name, block, { offset = [0.5, 0.5], push, high = 0, one = 'ravager' } = {}) => {
  const short = block.split(' ')[0];
  scenarios[name] = {
    ticks: 80,
    build(c) {
      c.fill([-3, -1, -3], [3, -1, 3], GROUND[short] ?? 'grass_block');
    },
    at: {
      2(c) {
        c.one = c.dimension.spawnEntity(`minecraft:${one}`, c.at([offset[0], 0, offset[1]]));
        c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
      },
      10(c) {
        for (const [x, z] of RING) for (let y = 0; y <= high; y++) c.run(`setblock ${c.text([x, y, z])} ${block}`, false);
        c.stood = RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] === short).length;
        c.note('stood', c.stood);
        c.note('box', [c.one.location.x - c.origin.x, c.one.location.z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3));
      },
      40: (c) => push && c.one.applyKnockback({ x: push, z: 0 }, 0),
      78(c) {
        c.note('gone', RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] !== short).map((at) => at.join(' ')));
        c.note('dropped', c.entities([[-6, -1, -6], [6, 4, 6]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort());
        c.note('at', [c.one.location.x - c.origin.x, c.one.location.z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3));
        c.entities([[-6, -1, -6], [6, 4, 6]]).forEach((e) => e.remove());
      },
    },
    each(c, t) {
      if (t < 10 || t > 77) return;
      c.change('left', RING.filter(([x, z]) => c.describe([x, 0, z]).split('[')[0] === short).length);
    },
  };
};
const BLOCKS = ['oak_leaves', 'cherry_leaves', 'azalea_leaves', 'mangrove_leaves', 'pale_oak_leaves', 'wheat ["growth"=7]', 'wheat ["growth"=0]', 'carrots', 'potatoes', 'beetroot', 'melon_stem', 'pumpkin_stem',
  'torchflower_crop', 'poppy', 'dandelion', 'wither_rose', 'torchflower', 'red_mushroom', 'brown_mushroom', 'short_grass', 'fern', 'deadbush', 'tall_grass', 'sunflower', 'oak_sapling', 'azalea', 'sweet_berry_bush',
  'snow_layer', 'pumpkin', 'carved_pumpkin', 'lit_pumpkin', 'melon_block', 'cactus', 'reeds', 'bamboo', 'turtle_egg', 'nether_wart', 'crimson_fungus', 'crimson_roots', 'chorus_plant', 'chorus_flower', 'bush', 'firefly_bush',
  'pink_petals', 'leaf_litter', 'short_dry_grass', 'web', 'white_carpet', 'torch', 'red_mushroom_block', 'big_dripleaf', 'moss_carpet', 'cocoa', 'glass', 'poplar_leaves'];
for (const block of BLOCKS) add(`${block}, standing still`, block, { offset: [0.5, 0.5] });
// Its box is 1.95 wide: with its middle here the side is so far from the leaves in the east.
for (const gap of [0, 0.05, 0.1, 0.15, 0.2, 0.22, 0.25, 0.3, 0.35, 0.4, 0.5]) add(`oak_leaves ${gap} from its side`, 'oak_leaves', { offset: [2 - 0.975 - gap, 0.5] });
for (const block of ['oak_leaves', 'wheat ["growth"=7]', 'poppy', 'short_grass']) add(`${block}, pushed along`, block, { push: 2 });
for (const one of ['cow', 'hoglin', 'iron_golem', 'ender_dragon'].slice(0, 3)) add(`oak_leaves around a ${one}`, 'oak_leaves', { one, offset: [1.4, 0.5] });
