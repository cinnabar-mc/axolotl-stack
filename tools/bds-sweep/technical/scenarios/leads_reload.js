// T2, B9: eight arrows fall from high up when the server stops, and land after it started again: in which order do they move then?
import { world } from '@minecraft/server';
import { shared } from './shared.js';

export const options = { settle: 40, areas: [[0, 0, 63, 63]], live: true, stop: 40 };
const hits = [];
world.afterEvents.projectileHitBlock.subscribe(({ projectile }) => hits.push(projectile.id));
const SPOTS = { 'one chunk': [[18, 20], [28, 18], [22, 28], [20, 24], [26, 26], [24, 19], [19, 27], [29, 22]], 'four chunks': [[4, 4], [36, 4], [4, 36], [36, 36], [8, 8], [40, 8], [8, 40], [40, 40]] };
export const scenarios = {
  reload: {
    origin: [0, -60, 0],
    ticks: 400,
    build() {},
    each(c, t) {
      if (shared.session === 1 && t === 20) {
        const made = Object.fromEntries(Object.entries(SPOTS).map(([name, spots]) => [name, spots.map(([x, z]) => {
          const one = c.dimension.spawnEntity('minecraft:arrow', { x: x + 0.5, y: 120, z: z + 0.5 });
          one.clearVelocity();
          return one.id;
        })]));
        world.setDynamicProperty('made', JSON.stringify(made));
      }
      if (!hits.length) return;
      const made = JSON.parse(world.getDynamicProperty('made'));
      const now = hits.splice(0);
      for (const [name, ids] of Object.entries(made)) c.note(name, now.map((id) => ids.indexOf(id)).filter((n) => n >= 0));
    },
  },
};
