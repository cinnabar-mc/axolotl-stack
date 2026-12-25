// What a structure spawns: still creative players in glass cells, one beside a swamp hut, an ocean monument and a pillager
// outpost of a natural world each, and one at the same height out of its reach. Every mob that comes by itself is noted under
// the player next to it: how, where, how far away, light, the blocks at and under it. Without `keep` it is removed at once,
// so that no cap fills; with it, it stays, and how many live at once and which go again is seen.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { places, keep, ticks } = shared;
export const options = {
  players: places.map(([player]) => player), stand: places.map(([, , [x, y, z]]) => [x + 0.5, y, z + 0.5]), settle: 200, time: shared.time, areas: [],
  rules: ['domobspawning true', 'dodaylightcycle false'],
};
const spawned = [];
const live = new Map();
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
const round = (v) => Math.round(v * 10) / 10;
const spot = (at) => ['x', 'y', 'z'].map((axis) => round(at[axis]));
const away = (at, [x, , z]) => Math.hypot(at.x - x - 0.5, at.z - z - 0.5);
const next = (at) => places.reduce((best, place) => (away(at, place[2]) < away(at, best[2]) ? place : best));
const mobs = (c) => c.dimension.getEntities({ excludeTypes: ['minecraft:player', 'minecraft:item', 'minecraft:xp_orb', 'minecraft:arrow'] });
const START = 100;
export const scenarios = {
  [`${shared.time}, ${keep ? 'kept' : 'taken'}`]: {
    origin: [0, 0, 0],
    unloaded: true,
    ticks: ticks + START,
    build: (c) => places.forEach(([player]) => c.run(`gamemode creative ${player}`)),
    each(c, t) {
      if (t === 0) for (const [player, , [x, y, z]] of places) {
        c.fill([x - 1, y - 1, z - 1], [x + 1, y + 2, z + 1], 'glass').fill([x, y, z], [x, y + 1, z], 'air');
        c.run(`tp ${player} ${x + 0.5} ${y} ${z + 0.5}`);
      }
      if (t === START) {
        spawned.length = 0;
        for (const e of mobs(c)) c.note('at the start', [next(e.location)[1], e.typeId.slice(10), ...spot(e.location)]);
        for (const [player, name, at] of places) c.note('player', [name, ...spot(c.player(player).location), ...at]);
      }
      if (t < START) return;
      // Does the hut's cat come again? It is taken away after a minute.
      if (t === START + 1200) for (const e of c.dimension.getEntities({ type: 'minecraft:cat' })) {
        c.note('taken away', [next(e.location)[1], 'cat', ...spot(e.location)]);
        e.remove();
      }
      for (const [entity, cause] of spawned.splice(0)) {
        if (!entity.isValid || ['minecraft:item', 'minecraft:xp_orb', 'minecraft:arrow', 'minecraft:player'].includes(entity.typeId)) continue;
        const at = entity.location;
        const [, name, cell] = next(at);
        const block = c.dimension.getBlock(at);
        const kind = entity.typeId.slice(10);
        c.note(name, [kind, cause, ...spot(at), round(away(at, cell)), block?.getLightLevel?.() ?? null, block?.getSkyLightLevel?.() ?? null,
          block?.below()?.typeId.slice(10) ?? null, block?.typeId.slice(10) ?? null, entity.getComponent('minecraft:is_baby') ? 'baby' : '']);
        if (keep) live.set(entity.id, [name, kind, t, entity]);
        else entity.remove();
      }
      if (!keep) return;
      for (const [id, [name, kind, since, entity]] of live) if (!entity.isValid) {
        live.delete(id);
        c.note('gone', [name, kind, t - since]);
      }
      if (t % 100 === 0) {
        const all = {};
        for (const e of mobs(c)) {
          const here = (all[next(e.location)[1]] ??= {});
          const kind = e.typeId.slice(10);
          here[kind] = (here[kind] ?? 0) + 1;
        }
        for (const [name, count] of Object.entries(all)) c.change(`there are, ${name}`, count);
      }
    },
  },
};
