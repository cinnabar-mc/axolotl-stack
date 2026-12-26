// M2: every mob dropped from 4, 8, 23 and 24 blocks onto stone: the damage BDS says the fall did (what else befalls it, a
// fight with the mob beside it or the dry land, does not count).
import { world } from '@minecraft/server';
import { shared } from './shared.js';

export const options = { spacing: 5, columns: 24, settle: 20, first: [8, 8], time: 'midnight' };
export const scenarios = {};
const falls = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    if (damageSource.cause === 'fall' && falls.has(hurtEntity.id)) falls.get(hurtEntity.id).push(Math.round(damage * 1e3) / 1e3);
  });
};
for (const kind of shared.kinds)
  for (const height of [4, 8, 23, 24])
    scenarios[`${kind} from ${height}`] = {
      ticks: 170,
      build: (c) => (listen(), c.fill([-1, -1, -1], [1, -1, 1], 'stone')),
      at: {
        2(c) {
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, height, 0.5]));
          const health = c.one.getComponent('minecraft:health');
          if (!health) return void c.one.remove();
          // Undead burn and big ones last: only the blow of the ground counts.
          c.one.addEffect('fire_resistance', 20000, { showParticles: false });
          c.full = health.currentValue;
          falls.set((c.id = c.one.id), []);
        },
        168(c) {
          if (c.full) c.note('fell', { health: c.full, damage: falls.get(c.id) });
          if (c.one.isValid) c.one.remove();
        },
      },
    };
