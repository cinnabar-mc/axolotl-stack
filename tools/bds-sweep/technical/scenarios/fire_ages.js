// L1, the rest: the ticks a fire's age changes in, on grass, stone and netherrack, forty of each, at one random tick speed.
import { shared } from './shared.js';

export const options = { spacing: 3, columns: 30, settle: 30, first: [8, 8], rules: ['dofiretick true', `randomtickspeed ${shared.speed}`] };
export const scenarios = {};
for (const ground of ['grass_block', 'stone', 'netherrack'])
  for (let n = 0; n < 40; n++)
    scenarios[`${ground} ${n}`] = {
      ticks: shared.ticks,
      states: ['age'],
      build: (c) => c.set([0, -1, 0], ground),
      at: { 10: (c) => c.set([0, 0, 0], 'fire') },
      blocks: { fire: [0, 0, 0] },
    };
