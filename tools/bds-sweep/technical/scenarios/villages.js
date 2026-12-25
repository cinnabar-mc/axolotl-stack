// Villagers: how far away one takes a job site and a bed, along the ground and up or down a stair. By day the
// villager is held still beside its bed and shows the job by its profession; by night it is free to walk, and the
// place it ends up at shows the bed. A village needs its player within 128 blocks (`village_player`), and a bed up to
// 64 blocks outside its bounds joins it (`village_bounds`): four cells, each more than that from the next, its far bed too.
import { bed, report, stair, villager, villagers } from './village.js';
import { shared } from './shared.js';

const { what, part } = shared;
const DAY = what === 'job';
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, time: DAY ? '2000' : '14500', areas: [], rules: ['dodaylightcycle false'] };
export const scenarios = {};

const cases = [];
for (const d of [15, 16, 17, 33, 49]) cases.push([`${what} ${d} away`, { far: [d, 0, 0], from: [0, 0, 0], h: 0 }]);
for (const h of [3, 4, 5, 6]) cases.push([`${what} ${h} up`, { far: [h + 3, h, 0], from: [0, 0, 0], h }], [`${what} ${h} down`, { far: [-3, 0, 0], from: [h + 2, h, 0], h }]);
cases.push(DAY ? ['a job, no bed', { far: [3, 0, 0], from: [0, 0, 0], h: 0, alone: true }] : ['a bed, no job', { far: [3, 0, 0], from: [0, 0, 0], h: 0, alone: true }]);
cases.push([DAY ? 'two villagers, one table' : 'two villagers, one bed', { far: [3, 0, 0], from: [0, 0, 0], h: 0, two: true }]);

cases.slice(part * 4, part * 4 + 4).forEach(([name, { far, from, h, two, alone }], i) => {
  const [dx, dz] = [[40, 60], [-110, 60], [40, -60], [-110, -60]][i];
  scenarios[name] = {
    origin: [8 + dx, -60, 8 + dz],
    ticks: DAY ? 700 : Math.max(...far.map(Math.abs)) > 20 ? 1600 : 800,
    build(c) {
      if (h) stair(c, h);
      const beside = [from[0], from[1], from[2] + 2];
      if (DAY) {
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
        c.all = villagers(c, [[-6, 0, -6], [14, 12, 6]]);
        c.note('villagers', c.all.length);
        if (DAY) c.all.forEach((e) => e.addEffect('slowness', 2000, { amplifier: 254, showParticles: false }));
      },
    },
    each: report,
  };
});
