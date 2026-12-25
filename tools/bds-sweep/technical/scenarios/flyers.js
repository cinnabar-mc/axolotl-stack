// R1, R2: a one-way flying machine (machines.js) in every direction, from both phases of the clock.
import { flyer, start, strip } from './machines.js';

export const options = { spacing: 48, columns: 6, y: -20, first: [40, 40], settle: 30 };
export const scenarios = {};
for (const block of ['slime', 'honey_block'])
  for (const direction of ['east', 'west', 'south', 'north', 'up', 'down'])
    for (const phase of block === 'slime' ? [0, 1] : [0]) {
      scenarios[`${block}_${direction}_${phase}`] = {
        ticks: 100,
        build: (c) => flyer(c, direction, [0, 0, 0], block),
        at: { [4 + phase]: (c) => start(c, direction) },
        each: (c) => c.change('strip', strip(c, direction, [0, 0, 0], -1, 16)),
      };
    }
