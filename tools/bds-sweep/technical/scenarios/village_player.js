// L5, villagers: whether a villager with a bed and a job site beside it takes the job, by how far away the player
// stands. All in chunks that tick (simulation distance 12; from 224 on a ticking area).
import { shared } from './shared.js';
import { bed, report, villager, villagers } from './village.js';

export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 20, time: '2000', rules: ['dodaylightcycle true'], areas: [[224, 0, 351, 31]] };
export const scenarios = {};
// Villages less than about 100 blocks apart take each other's tables: four a session, east (+) and west (-).
for (const d of shared.at) {
  const x = 8 + d;
  scenarios[`player ${Math.abs(d)} away`] = {
    origin: [x, -60, 8],
    ticks: 900,
    build(c) {
      c.set([0, 0, 3], 'fletching_table');
      bed(c, [0, 0, -3]);
      villager(c, [0, 0, 0]);
    },
    at: { 0: (c) => (c.all = villagers(c, [[-3, 0, -5], [3, 3, 5]])) },
    each: report,
  };
}
