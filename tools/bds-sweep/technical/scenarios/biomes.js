// M5: what comes by itself in each biome: a still creative player over the place `/locate biome` named, on a floor of
// what grows there (`shared.places`), half the time at midnight and half at noon. Everything new is noted with the biome
// it stands in and taken away at once.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], settle: 20, areas: [], rules: ['domobspawning true', 'dofiretick false'] };
const HALF = 56;
const Y = shared.high;
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
const LONG = shared.ticks;
const LOAD = 340;
// The `n`th of a floor's 56 strips: a client leaves when a whole floor comes in one tick.
const STRIPS = 56;
const strip = (c, x, z, y, block, n) => c.run(`fill ${x - HALF} ${y} ${z - HALF + 2 * n} ${x + HALF} ${y} ${z - HALF + 2 * n + 1} ${block}`, false);
export const scenarios = {
  biomes: {
    origin: [0, 0, 0],
    unloaded: true,
    ticks: shared.places.length * (LONG * 2 + LOAD) + 5,
    build: (c) => c.run(`gamemode creative ${P}`, false),
    each(c, t) {
      const [biome, x, z, block] = shared.places[Math.floor(t / (LONG * 2 + LOAD))] ?? [];
      if (!biome) return;
      const k = t % (LONG * 2 + LOAD);
      if (k === 0) {
        c.run(`effect ${P} night_vision infinite 1 true`, false);
        c.run(`tp ${P} ${x + 0.5} ${Y + 1} ${z + 0.5}`, false);
        c.run('time set midnight', false);
      }
      if (k >= 140 && k < 140 + STRIPS) strip(c, x, z, Y - 1, 'glass', k - 140);
      if (k >= 200 && k < 200 + STRIPS) strip(c, x, z, Y, block, k - 200);
      if (k === 260) c.run(`tp ${P} ${x + 0.5} ${Y + 1} ${z + 0.5}`, false);
      if (k < LOAD) return void (spawned.length = 0);
      if (k === LOAD) c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
      if (k === LOAD + LONG) c.run('time set noon', false);
      const batch = {};
      for (const [entity, cause] of spawned.splice(0)) {
        if (!entity.isValid || ['minecraft:item', 'minecraft:xp_orb'].includes(entity.typeId)) continue;
        const { x: ex, y, z: ez } = entity.location;
        // What comes on the land and in the caves below is only taken away.
        if (y < Y) {
          entity.remove();
          continue;
        }
        let here = biome;
        try {
          here = c.dimension.getBiome(entity.location).id.slice(10);
        } catch (error) {
          here = '?';
        }
        const on = (() => {
          try {
            return c.dimension.getBlock({ x: Math.floor(ex), y: Math.round(y) - 1, z: Math.floor(ez) }).typeId.slice(10);
          } catch (error) {
            return '?';
          }
        })();
        const far = Math.hypot(ex - x - 0.5, y - Y - 1, ez - z - 0.5);
        (batch[`${here}, ${k < LOAD + LONG ? 'midnight' : 'noon'}, ${entity.typeId.slice(10)}, ${on}, ${cause}`] ??= []).push(Math.round(far));
        entity.remove();
      }
      for (const [what, away] of Object.entries(batch)) c.note(what, away);
    },
  },
};
