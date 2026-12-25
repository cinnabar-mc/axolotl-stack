// For #211: frosted ice that ages and melts: single blocks and whole fields over water, at noon, under a stone roof and
// under a roof with a lamp, at the random tick speed asked for (0 shows whether anything but random ticks melts it).
import { shared } from './shared.js';

export const options = { spacing: 32, columns: 4, settle: 40, first: [24, 24], time: shared.time, rules: [`randomtickspeed ${shared.speed}`] };
export const scenarios = {};
const HALF = 5;
const states = (c) => {
  const count = { water: 0, 0: 0, 1: 0, 2: 0, 3: 0 };
  for (const [x, z] of c.spots) {
    const text = c.describe([x, 0, z]);
    count[text.match(/^frosted_ice\[age=(\d)/)?.[1] ?? (text.startsWith('water') ? 'water' : 'other')]++;
  }
  return Object.entries(count).filter(([, n]) => n).map(([what, n]) => `${what}: ${n}`).join(', ');
};
for (const [place, roof] of [['under the sky', undefined], ['under a stone roof', 'stone'], ['under a roof with lamps', 'sea_lantern']])
  for (const how of ['a field', 'single blocks'])
    scenarios[`${how} ${place}`] = {
      ticks: shared.ticks,
      build(c) {
        c.fill([-HALF - 1, -1, -HALF - 1], [HALF + 1, 0, HALF + 1], 'stone').fill([-HALF, 0, -HALF], [HALF, 0, HALF], 'water');
        if (roof) c.fill([-HALF - 1, 1, -HALF - 1], [HALF + 1, 5, HALF + 1], roof).fill([-HALF, 1, -HALF], [HALF, 3, HALF], 'air');
        c.spots = [];
        for (let x = -HALF; x <= HALF; x++) for (let z = -HALF; z <= HALF; z++) if (how === 'a field' || (x % 2 && z % 2)) c.spots.push([x, z]);
      },
      at: { 10: (c) => c.spots.forEach(([x, z]) => c.run(`setblock ${c.text([x, 0, z])} frosted_ice ["age"=0]`)) },
      each: (c, t) => t > 10 && c.change('ice', states(c)),
    };
