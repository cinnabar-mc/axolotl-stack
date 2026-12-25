// T2, C15: does BDS keep the chunks around the world's own spawn loaded, or ticking, as Java once did? The spawn of a fresh world,
// set by nobody: before anybody joins, while the only player is 5,000 blocks away, five minutes after the last one left, and
// again after a restart. An armor stand in every chunk tells whether it is loaded, a chest that a hopper empties whether it ticked.
import { world } from '@minecraft/server';
import { plant, seen, REACH } from './loaded.js';
import { shared } from './shared.js';

const A = 'BDSSweep';
const away = (c) => c.run(`tp ${A} 5000 -60 5000`);
const FIRST = [
  ['nobody has joined yet', () => {}, 1200],
  ['A joins, at the spawn', (c) => c.ask('join', A, 0), 300],
  ['A is 5,000 blocks away', away, 1200],
  ['A is back at the spawn', (c) => c.run(`tp ${A} ${c.site.x + 8} -60 ${c.site.z + 12}`), 200],
  ['A goes 5,000 blocks away', away, 40],
  ['A leaves: nobody is online', (c) => c.order(A, 'quit'), 6400],
];
const SECOND = [
  ['after the restart, nobody online', () => {}, 1200],
  ['A joins, 5,000 blocks away', (c) => c.ask('join', A, 0), 300],
  ['A is at the spawn', (c) => c.run(`tp ${A} ${c.site.x + 8} -60 ${c.site.z + 12}`), 200],
];
const steps = shared.session === 2 ? SECOND : FIRST;
const START = steps.map((_, i) => steps.slice(0, i).reduce((sum, [, , long]) => sum + long, 0));
const END = START.at(-1) + steps.at(-1)[2];
// The planting is through by then.
const READY = 200;
export const options = { settle: 5, areas: [], live: true, stop: READY + 7340 + 2000, columns: 1 };
const CHESTS = [[8, 2, 4], [8, 0, 4]];
const inSite = (c, [x, y, z]) => ({ x: c.site.x + x, y: -60 + y, z: c.site.z + z });
const amount = (c, at) => {
  const box = c.dimension.getBlock(inSite(c, at))?.getComponent('minecraft:inventory')?.container;
  if (!box) return undefined;
  let n = 0;
  for (let i = 0; i < box.size; i++) n += box.getItem(i)?.amount ?? 0;
  return n;
};
const moved = (c) => {
  try {
    return amount(c, CHESTS[1]) ?? 'not reached';
  } catch (error) {
    return 'not reached';
  }
};
const reached = (c) => {
  let n = 0;
  for (let dx = -REACH; dx <= REACH; dx++) for (let dz = -REACH; dz <= REACH; dz++) {
    try {
      if (c.dimension.getBlock({ x: c.site.x + dx * 16 + 8, y: -60, z: c.site.z + dz * 16 + 8 })) n++;
    } catch (error) {
      // Not there.
    }
  }
  return n;
};
let began = shared.session === 2 ? 0 : undefined;
let end;
export const scenarios = {
  'the spawn of the world': {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: 20000,
    build() {},
    each(c, t) {
      if (t === 0) {
        const { x, z } = world.getDefaultSpawnLocation();
        c.site = { name: 'spawn', x: Math.floor(x / 16) * 16, z: Math.floor(z / 16) * 16 };
        c.note('spawn', [x, z]);
        c.note('players', world.getAllPlayers().length);
        c.note('chunks a script reaches before anything is done', reached(c));
        if (shared.session === 2) c.site.stands = new Map(JSON.parse(world.getDynamicProperty('stands')));
      }
      if (began === undefined) {
        const through = plant(c, [c.site], t);
        if (c.planted.done === t) {
          world.setDynamicProperty('stands', JSON.stringify([...c.site.stands]));
          c.run(`setblock ${Object.values(inSite(c, CHESTS[1])).join(' ')} chest`);
          c.run(`setblock ${Object.values(inSite(c, [8, 1, 4])).join(' ')} hopper ["facing_direction"=0]`);
          c.run(`setblock ${Object.values(inSite(c, CHESTS[0])).join(' ')} chest`);
          const box = c.dimension.getBlock(inSite(c, CHESTS[0])).getComponent('minecraft:inventory').container;
          for (let i = 0; i < 27; i++) box.setItem(i, c.item('stone', 64));
        }
        if (through) began = t + 20;
        return;
      }
      const k = t - began;
      if (k >= END) c.through = true;
      if (k < 0 || k >= END) return;
      const n = START.indexOf(k);
      if (n >= 0) {
        c.note('step', steps[n][0]);
        steps[n][1](c);
      }
      c.change('loaded', seen(c, c.site, world));
      c.change('moved', moved(c));
      c.change('online', world.getAllPlayers().length);
      // That the script runs while nobody is there.
      if (k % 1200 === 1199) c.note('still watching', k);
    },
    over: (c) => shared.session === 2 && c.through,
  },
};
