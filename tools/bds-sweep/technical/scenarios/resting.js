// M3: what stands on what: each of a few bodies dropped onto every actor that says it is stackable or collidable (and on a
// cow, which says neither), and walked into its side: where it comes to rest, and what becomes of the one below.
import { follow, grown, hold, make } from './actors.js';

export const options = { spacing: 9, columns: 16, settle: 20, first: [8, 8], time: 'midnight', rules: ['tntexplodes false', 'mobgriefing false'] };
export const scenarios = {};
const BELOW = ['boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart', 'tnt_minecart', 'command_block_minecart', 'shulker', 'happy_ghast', 'ender_crystal', 'cushion', 'cow'];
const ABOVE = ['cow', 'zombie', 'boat', 'chest_boat', 'minecart', 'chest_minecart', 'item', 'tnt', 'armor_stand', 'shulker'];
const HIGH = { happy_ghast: 4.6 };
for (const below of BELOW) {
  for (const above of ABOVE)
    scenarios[`${above} on ${below}`] = {
      ticks: 80,
      at: {
        2: (c) => (c.one = grown(c, below, { x: 0.5, y: 0, z: 0.5 })),
        10: (c) => (c.other = grown(c, above, { x: 0.5, y: HIGH[below] ?? 2.2, z: 0.5 })),
        79: (c) => [c.one, c.other].forEach((e) => e?.isValid && e.remove()),
      },
      each(c, t) {
        if (t < 9 || t >= 79) return;
        if (below === 'happy_ghast') hold(c, c.one, { x: 0.5, y: 0, z: 0.5 });
        follow(c, 'below', c.one);
        follow(c, 'above', c.other);
      },
    };
  // A cow thrown at its side.
  scenarios[`cow against ${below}`] = {
    ticks: 60,
    at: {
      2: (c) => (c.one = grown(c, below, { x: 0.5, y: 0, z: 0.5 })),
      10: (c) => (c.other = grown(c, 'cow', { x: below === 'happy_ghast' ? -3 : -2, y: 0, z: 0.5 })),
      59: (c) => [c.one, c.other].forEach((e) => e?.isValid && e.remove()),
    },
    each(c, t) {
      if (t < 9 || t >= 59) return;
      if (below === 'happy_ghast') hold(c, c.one, { x: 0.5, y: 0, z: 0.5 });
      if (t >= 12 && t < 32) c.other.applyImpulse({ x: 0.1, y: 0, z: 0 });
      follow(c, 'below', c.one);
      follow(c, 'above', c.other);
    },
  };
}
