// M3: every actor in the way of a piston head: straight on, from below, at its edge, with a slime block on the head,
// and left alone. The head comes at tick 12 and goes back at tick 32.
import { THROWN, follow, make } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 6, columns: 26, settle: 20, first: [8, 8], rules: ['tntexplodes false'] };
export const scenarios = {};
const WAYS = {
  'straight on': { piston: [-1, 0, 0], facing: 5, power: [-2, 0, 0] },
  'at its edge': { piston: [-1, 0, 0], facing: 5, power: [-2, 0, 0], z: 1.2 },
  'from below': { piston: [0, 0, 0], facing: 1, power: [1, 0, 0], y: 1 },
  'by slime': { piston: [-2, 0, 0], facing: 5, power: [-3, 0, 0], more: [[-1, 0, 0], 'slime'] },
  alone: {},
};
for (const kind of shared.kinds)
  for (const [way, { piston, facing, power, more, y = 0, z = 0.5 }] of Object.entries(WAYS)) {
    const start = THROWN.includes(kind) ? 11 : 2;
    scenarios[`${kind}, ${way}`] = {
      ticks: 46,
      build(c) {
        if (!piston) return;
        c.run(`setblock ${c.text(piston)} piston ["facing_direction"=${facing === 5 ? 4 : facing}]`);
        // Slime would hold on to the ground under it.
        if (more) c.set([more[0][0], more[0][1] - 1, more[0][2]], 'air').set(...more);
      },
      at: {
        [start]: (c) => (c.one = make(c, kind, { x: 0.5, y: y + (start === 11 ? 0.3 : 0), z })),
        12: (c) => power && c.set(power, 'redstone_block'),
        32: (c) => power && c.set(power, 'air'),
        45: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t >= 10 && t < 45) follow(c, 'at', c.one);
        if (t >= 10 && piston) c.change('head', c.describe([piston[0] + (facing === 5 ? 1 : 0), piston[1] + (facing === 1 ? 1 : 0), 0]).split('[')[0]);
      },
    };
  }
