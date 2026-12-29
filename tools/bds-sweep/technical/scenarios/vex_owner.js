// Backlog B5: an evoker's vexes over a restart of BDS 1.26.71: what their records say of the evoker (vex_owner.py), and what a client is told of
// them before and after.
import { shared } from './shared.js';

export const options = { players: ['BDSSweep'], stand: [[60.5, -60, 40.5]], settle: 20, areas: [[0, 0, 127, 79]], time: 'midnight', rules: ['naturalregeneration false'], stop: shared.stop, back: true };
export const scenarios = {};
const still = (one, more = {}) => {
  for (const [name, amplifier] of Object.entries({ slowness: 255, weakness: 255, ...more })) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
for (let i = 0; i < 6; i++)
  scenarios[`evoker ${i}`] = {
    origin: [8 + 40 * (i % 3), -60, 8 + 40 * Math.floor(i / 3)],
    ticks: 300,
    at: {
      2(c) {
        still(c.dimension.spawnEntity('minecraft:evocation_illager', c.at([0.5, 0, 0.5])), { resistance: 255 }).addTag(`evoker${i}`);
        for (let j = 0; j < 60; j++) {
          const prey = c.dimension.spawnEntity('minecraft:villager_v2', c.at([9.5, 0, 0.5]));
          if (!prey.hasComponent('minecraft:is_baby')) return void still(prey, { resistance: 255 });
          prey.remove();
        }
      },
    },
    each(c, t) {
      if (t % 20) return;
      const vexes = c.dimension.getEntities({ type: 'minecraft:vex', location: c.at([0, 0, 0]), maxDistance: 19 });
      c.change('vexes', vexes.length);
      vexes.forEach((one) => one.getEffect('slowness') || still(one));
    },
  };
