// M3: every actor walked into: a cow half inside it, and a minecart that comes at 0.4 blocks a tick; both followed for 30
// ticks. And how many cows one block holds.
import { THROWN, follow, make } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 12, columns: 13, settle: 20, first: [8, 8], rules: ['tntexplodes false'] };
export const scenarios = {};
for (const kind of shared.kinds.filter((name) => !THROWN.includes(name))) {
  scenarios[`a cow in ${kind}`] = {
    ticks: 40,
    at: {
      2: (c) => (c.one = make(c, kind, { x: 0.5, y: 0, z: 0.5 })),
      6: (c) => (c.other = make(c, 'cow', { x: 0, y: 0, z: 0.5 })),
      39: (c) => [c.one, c.other].forEach((e) => e?.isValid && e.remove()),
    },
    each: (c, t) => t >= 5 && t < 39 && (follow(c, 'at', c.one), follow(c, 'cow', c.other)),
  };
  scenarios[`a minecart into ${kind}`] = {
    ticks: 60,
    build(c) {
      c.fill([-6, 0, 0], [3, 0, 0], 'rail ["rail_direction"=1]');
      c.fill([-6, 0, 0], [-4, 0, 0], 'golden_rail ["rail_direction"=1]').fill([-6, -1, 0], [-4, -1, 0], 'redstone_block');
      c.set([-7, 0, 0], 'stone');
    },
    at: {
      2: (c) => (c.one = make(c, kind, { x: 1.5, y: kind.includes('minecart') ? 0.1 : 0.07, z: 0.5 })),
      8: (c) => (c.other = make(c, 'minecart', { x: -5.5, y: 0.1, z: 0.5 })),
      59: (c) => [c.one, c.other].forEach((e) => e?.isValid && e.remove()),
    },
    each: (c, t) => t >= 5 && t < 59 && (follow(c, 'at', c.one), follow(c, 'cart', c.other)),
  };
}
