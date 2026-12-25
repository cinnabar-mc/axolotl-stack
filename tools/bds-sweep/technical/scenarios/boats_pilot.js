// V1: does BDS row a boat by the keys itself, and what does it do with the position the client reports: at the server's
// place, 3 blocks off on every axis, and moving on by itself.
import { RIDER, row, trials } from './boats.js';

export const options = { players: [RIDER, 'BDSWatch'], stand: [[8.5, -58, 8.5], [28.5, -54, 14.5]], settle: 40 };
const go = (report) => ({ 0: (c) => c.order(RIDER, `ride ${report}`), 5: (c) => row(c, 1, 'both'), 65: (c) => row(c, 0, 'none') });
const list = [];
for (const surface of ['water', 'ice'])
  for (const report of ['server 0 0 0', 'server 3000 3000 3000', 'step 100 0 0', 'step 0 0 100', 'silent'])
    list.push({ name: `${surface}, ${report}`, surface, ticks: 110, acts: { ...go(report), 100: (c) => c.order(RIDER, 'ride names') } });
export const scenarios = trials(list);
