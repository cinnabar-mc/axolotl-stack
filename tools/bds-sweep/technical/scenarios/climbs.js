// M1: what holds a mob up and lets it climb: it is pushed east against a wall behind ladders or vines for 40 ticks and then let
// go, dropped into a shaft of them, into scaffolding, cobweb and onto powder snow. Its height every tick. Slowness 255 keeps its own mind out of it.
import { grown } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 7, columns: 22, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing false'] };
export const scenarios = {};
const n = (v) => Math.round(v * 1e3) / 1e3;
const wall = (c, block, states) => {
  c.fill([1, 0, -2], [1, 9, 2], 'stone');
  if (block) c.run(`fill ${c.text([0, 0, -2])} ${c.text([0, 9, 2])} ${block} ${states}`, false);
};
const WAYS = {
  'a wall': { build: (c) => wall(c), push: true },
  ladders: { build: (c) => wall(c, 'ladder', '["facing_direction"=4]'), push: true },
  vines: { build: (c) => wall(c, 'vine', '["vine_direction_bits"=8]'), push: true },
  'a fall past ladders': { build: (c) => wall(c, 'ladder', '["facing_direction"=4]'), high: 8 },
  scaffolding: { build: (c) => c.fill([-2, 0, -2], [2, 5, 2], 'scaffolding'), high: 7 },
  cobweb: { build: (c) => c.fill([-2, 0, -2], [2, 3, 2], 'web'), high: 5 },
  'powder snow': { build: (c) => c.fill([-2, 0, -2], [2, 1, 2], 'powder_snow'), high: 2.2 },
  'powder snow from high': { build: (c) => c.fill([-2, 0, -2], [2, 1, 2], 'powder_snow'), high: 7 },
};
for (const kind of shared.kinds.filter((name) => !['wither'].includes(name)))
  for (const [way, { build, push, high = 0 }] of Object.entries(WAYS)) {
    scenarios[`${kind}: ${way}`] = {
      ticks: 90,
      build,
      at: {
        2: (c) => (c.one = grown(c, kind, { x: 0.45, y: high, z: 0.5 })),
        88: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t < 2 || t >= 88) return;
        if (!c.one?.isValid) return c.change('y', 'gone');
        if (t === 3) c.note('box', [n(c.one.getAABB().extent.x * 2), n(c.one.getAABB().extent.y * 2)]);
        if (push && t >= 6 && t < 46) c.one.applyImpulse({ x: 0.1, y: 0, z: 0 });
        c.change('y', n(c.one.location.y - c.origin.y));
        c.change('climbs', c.one.isClimbing);
        c.change('ground', c.one.isOnGround);
      },
    };
  }
