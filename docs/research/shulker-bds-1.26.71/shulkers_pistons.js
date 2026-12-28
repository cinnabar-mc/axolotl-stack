// A piston from each of the six sides at a shulker, with the way free and with it taken, by its head and by a block (stone, slime) it moves; sitting on the ground, on a wall and
// under a ceiling. The head comes at tick 12 and goes at tick 40.
import { EYE, RULES, attempt, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -40, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const WAY = { east: [[1, 0, 0], 4], west: [[-1, 0, 0], 5], south: [[0, 0, 1], 2], north: [[0, 0, -1], 3], up: [[0, 1, 0], 1], down: [[0, -1, 0], 0] };
const SEAT = { ground: [0, -1, 0], ceiling: [0, 1, 0], 'east wall': [1, 0, 0], 'south wall': [0, 0, 1] };
const times = (v, n) => v.map((a) => a * n);
const list = [];
for (const seat of Object.keys(SEAT)) for (const way of Object.keys(WAY)) for (const with_ of ['head', 'stone', 'slime', 'head, taken']) list.push([seat, way, with_]);
export const scenarios = {};
list.forEach(([seat, way, how], i) => {
  const [dir, facing] = WAY[way];
  scenarios[`${seat}, pushed ${way} by ${how}`] = {
    origin: [(i % 12) * 7 - 39, -54, Math.floor(i / 12) * 8 - 32], ticks: 70,
    build(c) { if (i === 0) { clean(c); watch(c); } },
    each(c, t) {
      if (i === 0) tick(c, t);
      const back = how.startsWith('head') ? 1 : 2;
      const holder = SEAT[seat];
      const clash = String(times(dir, -1)) === String(holder);
      if (t === 1) {
        // A piston from the side it sits on holds it itself.
        if (!clash) c.set(holder, 'obsidian');
        c.set(times(dir, -back), 'piston', { facing_direction: facing });
        if (back === 2) c.set(times(dir, -1), how);
        if (how.endsWith('taken')) c.set(times(dir, 1), 'obsidian');
      }
      if (t === 4) { c.one = shulker(c, [0, 0, 0]); c.note('is', c.one.id); }
      if (t === 12) c.set(times(dir, -back - 1), 'redstone_block');
      if (t === 40) c.set(times(dir, -back - 1), 'air');
      if (t >= 4) { c.change('at', c.one.isValid ? vec(c.one.location, c.origin) : null); c.change('health', attempt(() => c.one.getComponent('minecraft:health').currentValue) ?? null); }
      if (t === 69 && c.one.isValid) c.one.remove();
    },
  };
});
