// V1: how far from its own copy BDS lets a boat's reported place be: a boat at rest and one at full speed, the client
// reporting the server's last place and so much more on one axis, input after input.
import { RIDER, row, trials } from './boats.js';

export const options = { players: [RIDER, 'BDSWatch'], stand: [[8.5, -58, 8.5], [28.5, -54, 14.5]], settle: 40 };
const list = [];
const add = (surface, label, order, { rowing = false } = {}) =>
  list.push({
    name: `${surface}${rowing ? ' rowing' : ' at rest'}, ${label}`, surface, ticks: rowing ? 110 : 45,
    acts: rowing ? { 0: (c) => (c.order(RIDER, 'ride server 3000 3000 3000'), row(c, 1, 'both')), 60: (c) => c.order(RIDER, order), 100: (c) => row(c, 0, 'none') }
      : { 5: (c) => c.order(RIDER, order), 35: (c) => c.order(RIDER, 'ride server 0 0 0') },
  });
const thousandths = (axis, n) => [0, 1, 2].map((i) => (i === axis ? n : 0)).join(' ');
for (const surface of ['water', 'stone']) {
  for (const n of [20, 50, 90, 110, 150, 200, 300, 500, 1000, 2000]) add(surface, `${n / 1000} east`, `ride server ${thousandths(0, n)}`);
  for (const n of [50, 100, 500, 2000, -100, -500]) add(surface, `${n / 1000} up`, `ride server ${thousandths(1, n)}`);
}
for (const n of [0, 100, 500, 2000, -100]) add('water', `${n / 1000} north`, `ride server ${thousandths(2, -n)}`, { rowing: true });
export const scenarios = trials(list);
