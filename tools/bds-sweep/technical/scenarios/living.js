// M6: every mob alone in a pen of 20 by 20 for a minute, with a step, a slab, a carpet, a fence, a closed and an open door,
// a trapdoor, a rail and a pool one deep: its place, yaw and head each tick. living_table.py makes rates of them.
import { shared } from './shared.js';

export const options = { spacing: 24, columns: 14, settle: 20, first: [24, 24], time: shared.time, rules: ['mobgriefing false', 'dofiretick false'] };
export const scenarios = {};
const LONG = 1200;
const HALF = 10;
const n = (v) => Math.round(v * 1e3) / 1e3;
const pen = (c) => {
  c.fill([-HALF - 1, 0, -HALF - 1], [HALF + 1, 2, HALF + 1], 'glass').fill([-HALF, 0, -HALF], [HALF, 2, HALF], 'air');
  c.fill([-6, 0, -6], [-4, 0, -4], 'stone').fill([4, 0, -6], [6, 0, -4], 'smooth_stone_slab').fill([-6, 0, 4], [-4, 0, 6], 'white_carpet');
  c.fill([4, 0, 4], [6, 0, 4], 'oak_fence').fill([0, 0, 7], [2, 0, 7], 'rail').fill([-8, 0, 0], [-8, 0, 2], 'trapdoor');
  c.fill([7, -1, -1], [9, -1, 1], 'water');
};
for (const kind of shared.kinds)
  scenarios[kind] = {
    ticks: LONG + 5,
    build: pen,
    at: {
      1: (c) => (c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]))),
      [LONG + 3]: (c) => c.one.isValid && c.one.remove(),
    },
    each(c, t) {
      if (t < 2 || t > LONG + 2) return;
      if (!c.one.isValid) return c.change('at', 'gone');
      const { x, y, z } = c.one.location;
      c.change('at', [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z)]);
      c.change('yaw', Math.round(c.one.getRotation().y * 10) / 10);
      const look = c.one.getViewDirection();
      c.change('head', [n(look.x), n(look.y), n(look.z)]);
      c.change('ground', c.one.isOnGround);
    },
  };
