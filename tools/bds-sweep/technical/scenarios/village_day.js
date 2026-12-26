// A whole day of four villages, dawn to dawn (`village_day.py`): where each villager, child and golem is every 10 ticks, what it carries, and which blocks change.
// farm: a farmer with ripe wheat and carrots, bare farmland and a composter, and two neighbours with nothing; library: two librarians, bookshelves 2, 4 and
// 9 blocks from their lecterns, and one villager without work; children: two children, two grown ones, a bell and a golem; houses: a villager that
// starts outside its house, one that starts in it, both with a door, and one without a bed.
// MODE=rain: the houses and the library alone, by day, rain from tick 1,000 to 3,000. MODE=work: each job site with a villager of its own, near the player.
import { bed, villager } from './village.js';
import { shared } from './shared.js';

const { mode } = shared;
const FAR = [[70, 70], [-70, 70], [70, -70], [-70, -70]];
export const options = {
  players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, areas: [], time: mode === 'day' ? '0' : '3000',
  rules: [`dodaylightcycle ${mode === 'day'}`, `randomtickspeed ${mode === 'day' ? 1 : 0}`],
};
export const scenarios = {};

const round = (n) => Math.round(n * 10) / 10;
const LIVING = ['villager_v2', 'iron_golem'];
const holds = (e) => {
  const box = e.getComponent('minecraft:inventory')?.container;
  const held = {};
  for (let i = 0; box && i < box.size; i++) {
    const item = box.getItem(i);
    if (item) held[item.typeId.slice(10)] = (held[item.typeId.slice(10)] ?? 0) + item.amount;
  }
  return held;
};
const watch = (c, t, every = 10) => {
  if (t % every) return;
  for (const e of c.entities([[-45, -2, -45], [45, 20, 45]])) {
    const kind = e.typeId.slice(10);
    if (kind === 'item') c.change(`item ${c.number(e.id)}`, [c.stackOf(e), round(e.location.x - c.origin.x), round(e.location.z - c.origin.z)]);
    if (!LIVING.includes(kind)) continue;
    const name = `${kind === 'iron_golem' ? 'golem' : e.getComponent('minecraft:is_baby') ? 'child' : 'villager'} ${c.number(e.id)}`;
    const { x, y, z } = e.location;
    c.change(name, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
    c.change(`${name} job`, e.getComponent('minecraft:variant')?.value ?? 0);
    c.change(`${name} carries`, holds(e));
  }
};
const crops = (c) => {
  for (let x = -4; x <= 4; x++) for (const z of [-3, -2, -1, 1, 2, 3]) {
    const block = c.block([x, 0, z]);
    c.change(`crop ${x} ${z}`, block.typeId === 'minecraft:air' ? '' : `${block.typeId.slice(10)} ${block.permutation.getState('growth') ?? ''}`);
  }
  const composter = c.block([7, 0, 0]);
  c.change('composter', composter.permutation.getState('composter_fill_level') ?? composter.typeId);
};
const house = (c, x, z) => {
  c.fill([x, 0, z], [x + 5, 3, z + 5], 'planks').fill([x + 1, 0, z + 1], [x + 4, 2, z + 4], 'air');
  // A door in the south wall, shut.
  c.run(`setblock ${c.text([x + 2, 0, z + 5])} wooden_door ["minecraft:cardinal_direction"="north","open_bit"=false,"upper_block_bit"=false,"door_hinge_bit"=false]`, false);
  c.run(`setblock ${c.text([x + 2, 1, z + 5])} wooden_door ["minecraft:cardinal_direction"="north","open_bit"=false,"upper_block_bit"=true,"door_hinge_bit"=false]`, false);
  bed(c, [x + 1, 0, z + 1]);
};
const doors = (c) => [-9, 3].forEach((x, i) => c.change(`door ${i}`, c.block([x + 2, 0, 5]).permutation.getState('open_bit') ?? 'gone'));

const farm = {
  build(c) {
    c.fill([-4, -1, -3], [4, -1, 3], 'farmland').fill([-4, -1, 0], [4, -1, 0], 'water');
    for (let x = -4; x <= 4; x++) {
      for (const z of [-3, -2]) c.set([x, 0, z], 'wheat', { growth: 7 });
      c.set([x, 0, 1], 'carrots', { growth: 7 });
      c.set([x, 0, 2], 'wheat', { growth: 3 });
    }
    c.set([7, 0, 0], 'composter');
    for (let n = 0; n < 3; n++) bed(c, [-3 + 3 * n, 0, 7]);
    villager(c, [6, 0, 2]);
    villager(c, [-7, 0, 4]);
    villager(c, [-8, 0, 0]);
  },
  each: (c, t) => (watch(c, t), crops(c)),
};
const library = {
  build(c) {
    c.set([-10, 0, 0], 'lectern').set([-8, 0, 0], 'bookshelf');
    c.set([10, 0, 0], 'lectern').set([6, 0, 0], 'bookshelf').set([10, 0, -9], 'bookshelf');
    for (const x of [-10, 0, 10]) bed(c, [x, 0, 5]);
    villager(c, [-10, 0, 2]);
    villager(c, [10, 0, 2]);
    villager(c, [0, 0, 2]);
  },
  each: (c, t) => watch(c, t),
};
const children = {
  build(c) {
    c.set([0, 0, 0], 'bell').set([-12, 0, -6], 'fletching_table').set([12, 0, -6], 'smithing_table');
    for (let n = 0; n < 4; n++) bed(c, [-6 + 4 * n, 0, 10]);
    villager(c, [-10, 0, -5]);
    villager(c, [10, 0, -5]);
    for (const x of [-3, 3]) c.summon('villager', [x, 0, 3], '0 0 minecraft:entity_born');
    c.summon('iron_golem', [0, 0, -4]);
  },
  each: (c, t) => watch(c, t),
};
const houses = {
  build(c) {
    house(c, -9, 0);
    house(c, 3, 0);
    c.set([-4, 0, 12], 'loom').set([4, 0, 12], 'barrel');
    // One in its house, one outside, one without a bed.
    villager(c, [-6, 0, 3]);
    villager(c, [6, 0, 10]);
    villager(c, [0, 0, 16]);
  },
  each: (c, t) => (watch(c, t), doors(c)),
};
const put = (name, scene, i, ticks, more = {}) => (scenarios[name] = { origin: [8 + FAR[i][0], -60, 8 + FAR[i][1]], ticks, ...scene, ...more });
if (mode === 'day') Object.entries({ farm, library, children, houses }).forEach(([name, scene], i) => put(name, scene, i, 24400));
if (mode === 'rain') {
  put('library in the rain', library, 0, 4000, { at: { 1000: (c) => c.run('weather rain'), 3000: (c) => c.run('weather clear') } });
  put('houses in the rain', houses, 1, 4000);
}
if (mode === 'work') {
  // Glass between them, so that each takes its own: bed, villager and job site in a cell of 3 by 5.
  const JOBS = ['barrel', 'blast_furnace', 'brewing_stand', 'cartography_table', 'cauldron', 'composter', 'fletching_table', 'grindstone', 'lectern', 'loom', 'smithing_table', 'smoker', 'stonecutter_block'];
  scenarios.work = {
    origin: [8, -60, 8],
    ticks: 5000,
    build(c) {
      JOBS.forEach((job, n) => {
        const [x, z] = [-14 + 4 * (n % 7), n < 7 ? -8 : 3];
        c.fill([x, 0, z], [x + 4, 3, z + 6], 'glass').fill([x + 1, 0, z + 1], [x + 3, 2, z + 5], 'air');
        c.set([x + 1, 0, z + 1], job);
        bed(c, [x + 1, 0, z + 5]);
        villager(c, [x + 2, 0, z + 3]);
      });
    },
    each: (c, t) => watch(c, t, 5),
  };
}
