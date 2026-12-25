// M5: what BDS spawns by itself: a still creative player in the middle of a platform of one block, at noon or midnight,
// under the sky or under a roof; everything new is noted (kind, place, light above it, the group it came with) and taken
// away at once, so that no cap ever fills. `KEEP=1` leaves it, and shows where the caps are.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -44, 0.5]], settle: 100, time: shared.time, areas: [], rules: ['domobspawning true'] };
const HALF = 56;
// A client leaves when a whole floor comes in one tick: 56 strips, one a tick.
const STRIPS = 56;
const START = 320;
// The chunks at the edge come after the player.
const WAIT = 120;
const strip = (c, block, y, n) => c.fill([-HALF, y, -HALF + 2 * n], [HALF, y, -HALF + 2 * n + 1], block);
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
export const scenarios = {
  [`${shared.block}, ${shared.time}${shared.roof ? ', under a roof' : ''}${shared.keep ? ', kept' : ''}`]: {
    origin: [0, -45, 0],
    unloaded: true,
    ticks: shared.ticks + START,
    build(c) {
      c.run(`gamemode creative ${P}`);
    },
    at: { [START - 2]: (c) => c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove()), [START - 1]: () => (spawned.length = 0) },
    each(c, t) {
      // Nothing may spawn on the flat world's own grass in the dark below.
      const n = t - WAIT;
      if (n < 0) return;
      if (n < STRIPS) strip(c, 'glass', -16, n);
      else if (n < 2 * STRIPS) strip(c, shared.block, 0, n - STRIPS);
      else if (n < 3 * STRIPS && shared.roof) strip(c, 'stone', 5, n - 2 * STRIPS);
      // The player fell to the ground before there was a floor.
      if (t === START - 20) c.run(`tp ${P} 0.5 -44 0.5`, false);
      if (t < START) return;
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
