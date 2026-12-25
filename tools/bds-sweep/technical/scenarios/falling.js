// M2: every mob dropped from 4, 8, 23 and 24 blocks onto stone: the health it loses.
import { shared } from './shared.js';

export const options = { spacing: 5, columns: 24, settle: 20, first: [8, 8], time: 'midnight' };
export const scenarios = {};
for (const kind of shared.kinds)
  for (const height of [4, 8, 23, 24])
    scenarios[`${kind} from ${height}`] = {
      ticks: 170,
      build: (c) => c.fill([-1, -1, -1], [1, -1, 1], 'stone'),
      at: {
        2(c) {
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, height, 0.5]));
          const health = c.one.getComponent('minecraft:health');
          if (!health) return void c.one.remove();
          // Undead burn and big ones last: only the blow of the ground counts.
          c.one.addEffect('fire_resistance', 20000, { showParticles: false });
          c.full = health.currentValue;
          c.least = c.full;
        },
        168(c) {
          c.note('health', [c.full, c.least, c.one.isValid ? Math.round((c.one.location.y - c.origin.y) * 100) / 100 : 'dead']);
          if (c.one.isValid) c.one.remove();
        },
      },
      each(c, t) {
        if (t < 3 || t > 167 || !c.full) return;
        c.least = Math.min(c.least, c.one.isValid ? c.one.getComponent('minecraft:health').currentValue : 0);
      },
    };
