// M2: whether a fox that comes down from a pounce is hurt: a fox and a chicken that can stand something, in a pen of its own,
// at night; how high the fox went and every damage it took.
import { world } from '@minecraft/server';

export const options = { spacing: 16, columns: 6, settle: 20, first: [8, 8], time: 'midnight' };
export const scenarios = {};
const hurt = new Map();
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurt.get(hurtEntity.id)?.push([damageSource.cause, damage]));
const grown = (c, kind, at) => {
  let one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at));
  while (one.hasComponent('minecraft:is_baby')) {
    one.remove();
    one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at));
  }
  return one;
};
for (let i = 0; i < 24; i++)
  scenarios[`fox ${i}`] = {
    ticks: 1200,
    build: (c) => c.fill([-7, 0, -7], [7, 7, 7], 'glass').fill([-6, 0, -6], [6, 6, 6], 'air'),
    at: {
      2(c) {
        c.fox = grown(c, 'fox', [-4.5, 0, -4.5]);
        c.prey = grown(c, 'chicken', [4.5, 0, 4.5]);
        c.prey.addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
        hurt.set(c.fox.id, []);
        c.high = 0;
        c.leaps = [];
      },
      1198(c) {
        c.note('leaps', c.leaps);
        c.note('hurt', hurt.get(c.fox.id));
        [c.fox, c.prey].forEach((e) => e.isValid && e.remove());
      },
    },
    each(c, t) {
      if (t < 4 || t > 1196 || !c.fox?.isValid) return;
      const y = c.fox.location.y - c.origin.y;
      if (y > 0.01) c.high = Math.max(c.high, y);
      else if (c.high) {
        if (c.high > 1.5) c.leaps.push(Math.round(c.high * 100) / 100);
        c.high = 0;
      }
    },
  };
