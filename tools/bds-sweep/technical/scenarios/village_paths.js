// Which way a villager takes to its work (M13). Each has its table beside it first; from tick 500 on it is put 22 blocks west of it every 400 ticks, ten times, and
// walks back: over grass beside a path, over a path with a bend, round or over a block, through a gap in a fence, over crops, water, a slab and a trapdoor.
import { bed, villager } from './village.js';

export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, areas: [], time: '3000', rules: ['dodaylightcycle false', 'randomtickspeed 0'] };
export const scenarios = {};
const round = (n) => Math.round(n * 10) / 10;
const GROUNDS = {
  'open grass': () => {},
  'a path two blocks aside': (c) => c.fill([-22, -1, 2], [0, -1, 2], 'grass_path'),
  'a path five blocks aside': (c) => c.fill([-22, -1, 5], [0, -1, 5], 'grass_path').fill([-22, -1, 0], [-22, -1, 5], 'grass_path').fill([0, -1, 0], [0, -1, 5], 'grass_path'),
  'a single block in the way': (c) => c.set([-10, 0, 0], 'stone'),
  'a row of blocks, seven long': (c) => c.fill([-10, 0, -3], [-10, 0, 3], 'stone'),
  'a wall two high, seven long': (c) => c.fill([-10, 0, -3], [-10, 1, 3], 'stone'),
  'a fence with a gap four blocks aside': (c) => (c.fill([-10, 0, -6], [-10, 0, 6], 'oak_fence'), c.set([-10, 0, 4], 'air')),
  'a field of wheat': (c) => c.fill([-14, -1, -3], [-6, -1, 3], 'farmland').fill([-14, 0, -3], [-6, 0, 3], 'wheat'),
  'water three wide': (c) => c.fill([-11, -1, -6], [-9, -1, 6], 'water'),
  'a row of slabs': (c) => c.fill([-10, 0, -3], [-10, 0, 3], 'smooth_stone_slab'),
  'a closed door in a wall': (c) => {
    c.fill([-10, 0, -6], [-10, 2, 6], 'stone').fill([-10, 0, 0], [-10, 1, 0], 'air');
    c.run(`setblock ${c.text([-10, 0, 0])} wooden_door ["minecraft:cardinal_direction"="east","open_bit"=false,"upper_block_bit"=false,"door_hinge_bit"=false]`, false);
    c.run(`setblock ${c.text([-10, 1, 0])} wooden_door ["minecraft:cardinal_direction"="east","open_bit"=false,"upper_block_bit"=true,"door_hinge_bit"=false]`, false);
  },
  'an open trapdoor in the way': (c) => c.run(`setblock ${c.text([-10, 0, 0])} trapdoor ["open_bit"=true,"direction"=0]`, false),
};
Object.entries(GROUNDS).forEach(([name, lay], i) => {
  scenarios[name] = {
    origin: [60 - 70 * (i % 2), -60, -70 + 26 * Math.floor(i / 2)],
    ticks: 4600,
    // One after the other, so that each takes its own table.
    shift: 60 * i,
    at: {
      0(c) {
        c.set([1, 0, 0], 'fletching_table');
        bed(c, [2, 0, 3]);
        villager(c, [0, 0, 0]);
        lay(c);
      },
      5: (c) => (c.one = c.entities([[-2, 0, -2], [3, 2, 3]]).find((e) => e.typeId === 'minecraft:villager_v2')),
    },
    each(c, t) {
      if (!c.one?.isValid) return;
      c.change('job', c.one.getComponent('minecraft:variant')?.value ?? 0);
      if (t >= 500 && (t - 500) % 400 === 0) (c.note('put back', (t - 500) / 400), c.one.teleport({ x: c.origin.x - 21.5, y: c.origin.y, z: c.origin.z + 0.5 }));
      if (t >= 500 && t % 5 === 0) c.change('at', [c.one.location.x - c.origin.x, c.one.location.y - c.origin.y, c.one.location.z - c.origin.z].map(round));
    },
  };
});
