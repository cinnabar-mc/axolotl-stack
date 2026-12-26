// Villagers: how far away one takes a job site and a bed, along the ground and up or down a stair. By day the
// villager is held still beside its bed and shows the job by its profession; by night it is free to walk, and the
// place it ends up at shows the bed. A village needs its player within 128 blocks (`village_player`), and a bed up to
// 64 blocks outside its bounds joins it (`village_bounds`): four cells, each more than that from the next, its far bed too.
import { bed, report, stair, villager, villagers } from './village.js';
import { shared } from './shared.js';

const { what, part } = shared;
const DAY = what === 'job';
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, time: DAY || what === 'pool' || (what === 'bell' && part === 3) ? '2000' : what === 'bell' && (part === 4 || part === 5) ? '9000' : '14500', areas: [], rules: ['dodaylightcycle false'] };
export const scenarios = {};

const cases = [];
for (const d of [15, 16, 17, 33, 49]) cases.push([`${what} ${d} away`, { far: [d, 0, 0], from: [0, 0, 0], h: 0 }]);
for (const h of [3, 4, 5, 6]) cases.push([`${what} ${h} up`, { far: [h + 3, h, 0], from: [0, 0, 0], h }], [`${what} ${h} down`, { far: [-3, 0, 0], from: [h + 2, h, 0], h }]);
cases.push(DAY ? ['a job, no bed', { far: [3, 0, 0], from: [0, 0, 0], h: 0, alone: true }] : ['a bed, no job', { far: [3, 0, 0], from: [0, 0, 0], h: 0, alone: true }]);
cases.push([DAY ? 'two villagers, one table' : 'two villagers, one bed', { far: [3, 0, 0], from: [0, 0, 0], h: 0, two: true }]);

// Part 4: the other three sides, whose limit need not be the east one's: 16 and 17 to the west, 16 to the north and to the south.
if (part === 4) {
  cases.length = 16;
  for (const [side, far] of [['16 west', [-16, 0, 0]], ['17 west', [-17, 0, 0]], ['16 north', [0, 0, -16]], ['16 south', [0, 0, 16]]]) cases.push([`${what} ${side}`, { far, from: [0, 0, 0], h: 0 }]);
}
// `claim`: the villager is held still from its first tick, and the village record says whether it has the bed (`villages.py`): at night it walks, and finds a bed from wherever it is then.
// The places are those of the bed's head, which the record names.
if (what === 'claim') {
  cases.length = 0;
  for (const [side, far] of [['15 east', [15, 0, 0]], ['16 east', [16, 0, 0]], ['16 west', [-16, 0, 0]], ['17 west', [-17, 0, 0]], ['15 south', [0, 0, 15]], ['16 south', [0, 0, 16]], ['16 north', [0, 0, -16]], ['17 north', [0, 0, -17]]]) cases.push([`claim ${side}`, { far, from: [0, 0, 0], h: 0 }]);
  for (const h of [3, 4, 5]) cases.push([`claim ${h} up`, { far: [h + 3, h, 0], from: [0, 0, 0], h }]);
  for (const h of [4, 5]) cases.push([`claim ${h} down`, { far: [-3, 0, 0], from: [h + 2, h, 0], h }]);
}
// `bell`: the same for the bell, with a bed beside the villager.
if (what === 'bell') {
  cases.length = 0;
  for (const [side, far] of [['31 east', [31, 0, 0]], ['32 east', [32, 0, 0]], ['32 west', [-32, 0, 0]], ['33 west', [-33, 0, 0]]]) cases.push([`bell ${side}`, { far, from: [0, 0, 0], h: 0 }]);
  for (const h of [11, 12]) cases.push([`bell ${h} up`, { far: [h + 3, h, 0], from: [0, 0, 0], h }]);
  for (const h of [12, 13]) cases.push([`bell ${h} down`, { far: [-3, 0, 0], from: [h + 2, h, 0], h }]);
  // Nearer ones: at night, in the morning and when villagers meet.
  for (const hour of ['at night', 'in the morning', 'when they meet']) for (const d of [3, 8, 15, 16]) cases.push([`bell ${d} east ${hour}`, { far: [d, 0, 0], from: [0, 0, 0], h: 0 }]);
  for (const d of [20, 24, 28, 31]) cases.push([`bell ${d} east when they meet`, { far: [d, 0, 0], from: [0, 0, 0], h: 0 }]);
  for (const [side, far] of [['16 west', [-16, 0, 0]], ['17 west', [-17, 0, 0]], ['16 north', [0, 0, -16]], ['16 south', [0, 0, 16]]]) cases.push([`bell ${side}`, { far, from: [0, 0, 0], h: 0 }]);
  for (const h of [3, 4]) cases.push([`bell ${h} up`, { far: [h + 3, h, 0], from: [0, 0, 0], h }]);
  for (const h of [4, 5]) cases.push([`bell ${h} down`, { far: [-3, 0, 0], from: [h + 2, h, 0], h }]);
}
// `pool`: a villager beside three beds, three tables and a bell, and another one held so far to the east of it: does the village give it what the first one found?
if (what === 'pool') {
  cases.length = 0;
  // The bounds end 33 blocks to the east; the far ones two a session, in the west, so that both villagers stay near the player.
  for (const d of [20, 30, 36, 60, 96, 98, 0, 0, 80, 110]) cases.push([`pool, the other ${d} blocks away`, { far: [d, 0, 0], from: [0, 0, 0], h: 0 }]);
}
const HELD = DAY || what === 'claim' || what === 'bell' || what === 'pool';
cases.slice(part * 4, part * 4 + 4).forEach(([name, { far, from, h, two, alone }], i) => {
  if (what === 'pool' && !far[0]) return;
  const [dx, dz] = what === 'pool' && part ? [[-110, 60], [-110, -60]][i] : [[40, 60], [-110, 60], [40, -60], [-110, -60]][i];
  scenarios[name] = {
    origin: [8 + dx, -60, 8 + dz],
    ticks: what === 'pool' ? 1200 : HELD ? 700 : Math.max(...far.map(Math.abs)) > 20 ? 1600 : 800,
    build(c) {
      if (h) stair(c, h);
      const beside = [from[0], from[1], from[2] + 2];
      if (what === 'claim') bed(c, [far[0] - 1, far[1], far[2]]);
      else if (what === 'bell') (bed(c, beside), c.set(far, 'bell'));
      else if (what === 'pool') {
        for (const z of [2, 4, 6]) (bed(c, [0, 0, z]), c.set([-3, 0, z], ['fletching_table', 'loom', 'barrel'][z / 2 - 1]));
        c.set([-3, 0, 0], 'bell');
        villager(c, far);
      }
      else if (DAY) {
        c.set(far, 'fletching_table');
        if (!alone) bed(c, beside);
      } else {
        bed(c, far);
        if (!alone) c.set(beside, 'fletching_table');
      }
      villager(c, from);
      if (two) villager(c, [from[0], from[1], from[2] + 1]);
    },
    at: {
      0(c) {
        c.all = villagers(c, [[-6, 0, -6], [what === 'pool' ? 112 : 16, 16, 6]]);
        c.note('villagers', c.all.length);
        if (HELD) c.all.forEach((e) => e.addEffect('slowness', 2000, { amplifier: 254, showParticles: false }));
      },
    },
    each: report,
  };
});
