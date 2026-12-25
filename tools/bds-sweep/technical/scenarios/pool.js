// M7: water mobs in a pool of 16 by 16 and 8 deep with a shore, a minute each: one alone, ten of a kind together (fish),
// and one with a player who swims beside it. Place, pitch, yaw and speed each tick.
import { grown } from './actors.js';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { spacing: 24, columns: 8, settle: 40, first: [24, 24], time: 'noon', ...(shared.player ? { players: [P], stand: [[24.5, -52, 20.5]], areas: [] } : {}) };
export const scenarios = {};
const LONG = shared.player ? 500 : 1200;
const n = (v) => Math.round(v * 1e3) / 1e3;
const pool = (c) => {
  // The floor of the world is its floor; the shore stands in the south.
  c.fill([-9, 0, -9], [9, 9, 9], 'glass').fill([-8, 0, -8], [8, 9, 8], 'air').fill([-8, 0, -8], [8, 7, 8], 'water');
  c.fill([-8, 0, 5], [8, 6, 8], 'sand').fill([-8, 7, 5], [8, 7, 8], 'grass_block');
};
const add = (name, kind, count, start) => {
  scenarios[name] = {
    shift: start,
    ...(shared.player ? { origin: [24, -60, 24] } : {}),
    ticks: LONG + 5,
    at: {
      0: (c) => pool(c),
      4(c) {
        c.all = Array.from({ length: count }, (_, i) => grown(c, kind, { x: 0.5 + (i % 4) - 1.5 * Math.min(count - 1, 1), y: 4, z: 0.5 + Math.floor(i / 4) }));
        c.all.forEach((one) => one.removeEffect('slowness'));
        if (shared.player) (c.run(`gamemode survival ${P}`, false), c.run(`effect ${P} water_breathing infinite 0 true`, false), c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y + 4} ${c.origin.z - 3.5}`, false));
      },
      [LONG + 3]: (c) => c.entities([[-9, 0, -9], [9, 10, 9]]).forEach((e) => e.typeId !== 'minecraft:player' && e.remove()),
    },
    each(c, t) {
      if (t < 5 || t > LONG + 2) return;
      c.all.forEach((one, i) => {
        if (!one.isValid) return c.change(`at ${i}`, 'gone');
        // Ten together: every fourth tick is enough to see how they keep to each other.
        if (count > 1 && t % 4) return;
        const { x, y, z } = one.location;
        const turn = one.getRotation();
        c.change(`at ${i}`, [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z), Math.round(turn.x), Math.round(turn.y)]);
        if (shared.player && i === 0) c.change('target', one.target?.typeId.slice(10) ?? 'none');
      });
    },
  };
};
const KINDS = ['cod', 'salmon', 'tropicalfish', 'pufferfish', 'squid', 'glow_squid', 'dolphin', 'turtle', 'axolotl', 'tadpole', 'frog', 'guardian', 'elder_guardian', 'nautilus', 'zombie_nautilus', 'drowned'];
if (shared.player) KINDS.forEach((kind, i) => add(`${kind} beside a player`, kind, 1, i * (LONG + 8)));
// Four pools each: what they do is chance.
else for (const copy of [1, 2, 3, 4]) for (const kind of KINDS) add(`${kind} alone ${copy}`, kind, 1, 0);
if (!shared.player) for (const kind of ['cod', 'salmon', 'tropicalfish', 'squid']) add(`ten of ${kind}`, kind, 10, 0);
