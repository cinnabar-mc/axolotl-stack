// B2: what a survival player places with every block item: a click on top of the floor with four yaws and looking
// steeply down and up, on the four sides a wall turns to the player (one of them also low and high on the side), and
// under a ceiling with four yaws. Stone holds it everywhere. Every changed block around the click is read four ticks
// later, and what the click took from the stack. Eight players share the items.
import { actors, aim, beside, click, give, near, options, shifts, sweep, taken } from './clicks.js';
import { shared } from './shared.js';

export { options };
// name: the clicked block, its face, yaw, pitch, the clicked point (else the middle of the face).
const TRIES = [
  ['floor 0', [0, -1, 2], 1, 0, 45], ['wall south', [0, 1, -3], 3, 180, 0], ['ceiling 0', [2, 3, 2], 0, 0, -45],
  ['floor 90', [0, -1, 2], 1, 90, 45], ['wall west', [3, 1, 0], 4, -90, 0], ['ceiling 90', [2, 3, 2], 0, 90, -45],
  ['floor 180', [0, -1, 2], 1, 180, 45], ['wall north', [0, 1, 4], 2, 0, 0], ['ceiling 180', [2, 3, 2], 0, 180, -45],
  ['floor 270', [0, -1, 2], 1, -90, 45], ['wall east', [-3, 1, 0], 5, 90, 0], ['ceiling 270', [2, 3, 2], 0, -90, -45],
  ['floor down', [0, -1, 2], 1, 0, 85], ['wall south low', [0, 1, -3], 3, 180, 0, [500, 250, 1000]], ['ceiling up', [2, 3, 2], 0, 0, -85],
  ['floor up', [0, -1, 2], 1, 0, -85], ['wall south high', [0, 1, -3], 3, 180, 0, [500, 750, 1000]],
];
const STEP = 5;
const LENGTH = TRIES.length * STEP + 8;
const LOW = [-5, -1, -5];
const HIGH = [5, 5, 6];
const STONE = new Set(TRIES.map(([, at]) => at.join()));
const arena = (c) => {
  c.fill([LOW[0], 0, LOW[2]], HIGH, 'air');
  c.fill([LOW[0], -1, LOW[2]], [HIGH[0], -1, HIGH[2]], 'stone');
  for (const [, at] of TRIES) c.set(at, 'stone');
};
export const scenarios = shifts('placing', shared.items, LENGTH, arena, (c, item, k, player) => {
  if (k === 0) c.found = {};
  const n = Math.floor(k / STEP);
  const now = TRIES[n];
  const past = TRIES[n - 1];
  if (k % STEP === 0) {
    if (past) c.used = taken(c, player);
    if (now) {
      const refused = give(c, player, item);
      if (refused) c.found.error = refused;
      aim(c, player, { yaw: now[3], pitch: now[4] });
    }
  }
  if (now && k % STEP === 2) click(c, player, { on: now[1], face: now[2], point: now[5] });
  // Four ticks after its click a try is read and taken away again.
  if (past && k % STEP === 1) {
    const cell = beside(past[1], past[2]);
    const seen = {};
    for (const at of near(cell)) {
      const text = c.describe(at);
      const was = at[1] === -1 || STONE.has(at.join()) ? 'stone' : 'air';
      if (text !== was && !text.startsWith(`${was}[`)) seen[at.map((v, axis) => v - cell[axis]).join(' ')] = text;
    }
    const others = actors(c).filter((e) => e.typeId !== 'minecraft:item').map((e) => e.typeId);
    if (others.length) seen.actors = others;
    if (c.used !== (Object.keys(seen).length ? 1 : 0)) seen.used = c.used;
    if (Object.keys(seen).length) {
      sweep(c);
      arena(c);
    }
    c.found[past[0]] = seen;
  }
  if (k === LENGTH - 2) {
    c.note(item, c.found);
    sweep(c);
    arena(c);
  }
});
