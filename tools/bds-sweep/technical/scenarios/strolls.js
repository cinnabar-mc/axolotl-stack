// M6: how often a mob on its own sets out, how far, how long and how fast it walks on level ground. (A script does not see
// a head turn: `looks` asks a client.) Each has a chunk of its own with walls, 14 by 14. The probe keeps each walk, not the ticks: `walk` [first tick, ticks, blocks straight, blocks walked, the step most ticks have, the longest step].
// Two of the ten pens have single blocks standing about, which it has to jump
// onto: `jump` [rise in its first tick, in its second, the whole rise].
import { grown } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 16, columns: 28, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing false'] };
export const scenarios = {};
const LONG = 1200;
const HALF = 7;
const n = (v, k = 1e3) => Math.round(v * k) / k;
for (const kind of shared.kinds)
  for (let copy = 0; copy < shared.copies; copy++)
    scenarios[copy < shared.copies - 2 ? `${kind} ${copy}` : `${kind} hills${copy}`] = {
      ticks: LONG + 30,
      build(c) {
        c.fill([-HALF - 1, 0, -HALF - 1], [HALF, 3, HALF], 'glass').fill([-HALF, 0, -HALF], [HALF - 1, 3, HALF - 1], 'air');
        // Stones of three by three with ways of one between them.
        if (copy >= shared.copies - 2) for (const x of [-6, -2, 2]) for (const z of [-6, -2, 2]) c.fill([x, 0, z], [x + 2, 0, z + 2], 'stone');
      },
      at: {
        2: (c) => {
          c.one = grown(c, kind, { x: 0, y: copy < shared.copies - 2 ? 0 : 1, z: 0 });
          c.one.removeEffect('slowness');
        },
        [LONG + 25]: (c) => {
          c.end?.(LONG + 25);
          if (c.one.isValid) c.one.remove();
        },
      },
      each(c, t) {
        // The first second is its landing and its first mind.
        if (t < 22 || t >= LONG + 22) return;
        if (!c.one.isValid || !c.one.typeId.endsWith(kind)) return c.change('gone', true);
        const at = c.one.location;
        const was = c.was;
        c.was = { at };
        if (!was) return;
        const rise = at.y - was.at.y;
        const ground = c.one.isOnGround;
        if (c.jump) {
          if (c.jump.ticks++ === 1) c.jump.second = rise;
          c.jump.top = Math.max(c.jump.top, at.y);
          if (ground || c.jump.ticks > 30) {
            c.note('jump', [n(c.jump.first), n(c.jump.second ?? 0), n(c.jump.top - c.jump.from)]);
            c.jump = undefined;
          }
        } else if (c.ground && !ground && rise > 0.05) c.jump = { first: rise, from: was.at.y, top: at.y, ticks: 1 };
        c.ground = ground;
        const step = Math.hypot(at.x - was.at.x, at.z - was.at.z);
        // A walk ends after three ticks of rest.
        if (step > 0.002) {
          c.walk ??= { t, from: was.at, steps: [] };
          c.walk.steps.push(step);
          c.walk.last = t;
        } else if (c.walk && t - c.walk.last > 3) c.end(t);
      },
    };
for (const scenario of Object.values(scenarios)) {
  const build = scenario.build;
  scenario.build = (c) => {
    build(c);
    c.end = () => {
      if (!c.walk) return;
      const { t, from, steps, last } = c.walk;
      const counts = new Map();
      for (const step of steps) counts.set(n(step), (counts.get(n(step)) ?? 0) + 1);
      const most = [...counts].sort((a, b) => b[1] - a[1])[0][0];
      const far = Math.hypot(c.was.at.x - from.x, c.was.at.z - from.z);
      c.note('walk', [t, last - t + 1, n(far, 100), n(steps.reduce((a, b) => a + b, 0), 100), most, n(Math.max(...steps))]);
      c.walk = undefined;
    };
  };
}
