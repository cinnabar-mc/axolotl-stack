// The queue of event_queue.js in a chunk that is taken away and brought back: its ticking area goes in tick 60, while 1,500 of
// 3,000 corals still wait for their turn, and comes back in tick 260. The other field keeps its area.
import { place, range, spot, watch } from './fields.js';

export const options = { areas: [[0, 0, 15, 15], [96, 0, 111, 15]], settle: 30 };
export const scenarios = {};
const spots = range(0, 3000).map(spot);
[['stays', 0], ['goes', 96]].forEach(([name, x], n) => {
  scenarios[name] = {
    origin: [x, -60, 0],
    ticks: 340,
    at: {
      5: (c) => place(c, 'tube_coral_block', spots),
      ...(n ? { 60: (c) => c.run('tickingarea remove tech1'), 260: (c) => c.run(`tickingarea add ${x} 0 0 ${x + 15} 0 15 tech1 true`) } : {}),
    },
    each: (c, t) => t > 5 && watch(c, 'died', 'tube_coral_block', spots),
    blocks: { corner: [15, 0, 15] },
  };
});
