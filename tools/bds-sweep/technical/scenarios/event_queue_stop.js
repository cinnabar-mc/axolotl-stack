// The queue of event_queue.js over a stop: fields that wait, that are being worked off, blocks told many times, and a
// chunk with far more waits than BDS was ever seen to save. The second session says what was left and in what order.
import { shared } from './shared.js';
import { place, range, spot, watch } from './fields.js';

const STOP = 60;
export const options = { spacing: 32, columns: 8, first: [0, 0], settle: 30, stop: STOP };
export const scenarios = {};
const CORAL = 'tube_coral_block';
const field = (n, set) => {
  const spots = range(0, n).map(spot);
  return {
    ticks: 160,
    at: { [set]: (c) => place(c, CORAL, spots) },
    each: (c, t) => (t > set || shared.session === 2) && watch(c, 'died', CORAL, spots),
  };
};
// Set in tick 5 it is due in tick 50 and takes 30 ticks: the stop falls into them.
scenarios['worked off'] = field(3000, 5);
scenarios.waiting = field(250, 40);
// A floor of sand, told `times` times in the tick before the stop is asked for that the blocks above it changed, and one coral
// that comes after all of that.
for (const times of [3, 80])
  scenarios[`told ${times}`] = {
    ticks: 400,
    build(c) { c.fill([0, 0, 0], [15, 0, 15], 'sand'); },
    at: {
      15: (c) => c.set([4, 6, 4], CORAL),
      58(c) { for (let n = 0; n < times; n++) c.fill([0, 1, 0], [15, 1, 15], n % 2 ? 'air' : 'glass'); },
    },
    blocks: { coral: [4, 6, 4] },
  };
