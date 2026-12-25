// M5: what BDS spawns by itself: a still creative player in the middle of a platform of one block, at noon or midnight,
// under the sky or under a roof; everything new is noted (kind, place, light above it, the group it came with) and taken
// away at once, so that no cap ever fills. `KEEP=1` leaves it, and shows where the caps are.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -44, 0.5]], settle: 100, time: shared.time, areas: [], rules: ['domobspawning true'] };
const HALF = 56;
const floor = (c, block, y) => {
  // `/fill` takes 32,768 blocks at a time.
  for (let x = -HALF; x < HALF; x += 28) c.fill([x, y, -HALF], [x + 27, y, HALF], block);
};
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
export const scenarios = {
  [`${shared.block}, ${shared.time}${shared.roof ? ', under a roof' : ''}${shared.keep ? ', kept' : ''}`]: {
    origin: [0, -45, 0],
    unloaded: true,
    ticks: shared.ticks,
    build(c) {
      // Nothing may spawn on the flat world's own grass in the dark below.
      floor(c, 'glass', -16);
      if (shared.roof) floor(c, 'stone', 5);
      floor(c, shared.block, 0);
      c.run(`gamemode creative ${P}`);
    },
    at: { 10: (c) => c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove()), 11: () => (spawned.length = 0) },
    each(c, t) {
      if (t < 12) return;
      for (const [entity, cause] of spawned.splice(0)) {
        if (!entity.isValid || ['minecraft:item', 'minecraft:xp_orb'].includes(entity.typeId)) continue;
        const { x, y, z } = entity.location;
        c.note(entity.typeId.slice(10), [cause, Math.round(x * 10) / 10, y - c.origin.y, Math.round(z * 10) / 10, c.describe([Math.floor(x), Math.round(y) - 1 - c.origin.y, Math.floor(z)]).split('[')[0], ...(entity.getComponent('minecraft:is_baby') ? ['baby'] : [])]);
        if (!shared.keep) entity.remove();
      }
      if (shared.keep && t % 200 === 0) {
        const all = {};
        for (const e of c.dimension.getEntities({ excludeTypes: ['minecraft:player', 'minecraft:item'] })) all[e.typeId.slice(10)] = (all[e.typeId.slice(10)] ?? 0) + 1;
        c.note('there are', all);
      }
    },
  },
};
